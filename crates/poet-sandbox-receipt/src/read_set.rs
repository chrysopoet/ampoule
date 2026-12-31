//! Read-set observation checks for conservative tool-result reuse.
//!
//! A recorded tool result may be reused only when every observed input, absent-path probe, and
//! environment variable still holds **and** the recorded step had no non-deterministic or
//! untracked effects (clock, entropy, network, or unknown effects).
//!
//! In accordance with Belljar `774354d`, a matching boundary transcript (such as recorded
//! single-threaded socket calls) does **not** establish equality of time, entropy, or outputs and
//! therefore never waives fresh execution.
//!
//! When replaying a multi-step trace, cached results may only be reused up to the first step whose
//! observations or effect invariants fail; from the first divergence onward, every remaining step
//! runs fresh against the original world.

use std::collections::BTreeMap;
use std::fmt;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use sha2::{Digest, Sha256};

/// One concrete observation recorded while a tool executed.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Observation {
    /// The tool read an existing workspace file and observed this exact SHA-256 digest and size.
    FilePresent {
        /// Workspace-relative POSIX path.
        path: String,
        /// Lowercase hex SHA-256 of the file contents.
        sha256: String,
        /// Exact byte length of the file.
        bytes: u64,
    },
    /// The tool probed a workspace path and observed that it did not exist (`ENOENT`).
    PathAbsent {
        /// Workspace-relative POSIX path that was absent.
        path: String,
    },
    /// The tool read an environment variable (either set to a value or explicitly unset).
    EnvVar {
        /// Variable name.
        name: String,
        /// Observed value, or `None` when unset.
        value: Option<String>,
    },
}

/// Non-filesystem effects observed or suspected during a tool step.
///
/// Any `true` effect flag forces fresh execution even when `boundary_transcript_matched` is `true`.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct EffectFlags {
    /// The tool read wall-clock or monotonic time.
    pub clock_read: bool,
    /// The tool consumed randomness/entropy.
    pub entropy_read: bool,
    /// The tool performed network or socket I/O.
    pub network_touched: bool,
    /// The tool performed an untracked effect or its observation set is incomplete.
    pub unknown_effect: bool,
    /// Whether a recorded boundary transcript matched the prior run. Kept for auditability;
    /// a matching boundary transcript alone never waives fresh execution.
    pub boundary_transcript_matched: bool,
}

/// Captured output of a tool invocation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ToolOutput {
    /// Guest exit code.
    pub exit_code: i32,
    /// Captured standard output.
    pub stdout: String,
    /// Captured standard error.
    pub stderr: String,
}

/// One recorded tool step in a trace, with its read-set observations, effect flags, and output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecordedToolStep {
    /// Caller-chosen identifier for the step.
    pub step_id: String,
    /// Command argv executed in the sandbox.
    pub command: Vec<String>,
    /// All filesystem and environment observations the tool depended on.
    pub observations: Vec<Observation>,
    /// Non-filesystem effects observed or suspected during execution.
    pub effects: EffectFlags,
    /// Recorded output from the original run.
    pub output: ToolOutput,
}

/// Reason a recorded tool step cannot be reused and must execute fresh.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReuseBlocker {
    /// An observed input file now has different contents or size.
    InputChanged {
        /// Workspace-relative path.
        path: String,
        /// Expected hex SHA-256 digest from the recorded observation.
        expected_sha256: String,
        /// Current hex SHA-256 digest in the workspace.
        actual_sha256: String,
    },
    /// An observed input file no longer exists (or is no longer a regular file).
    InputMissing {
        /// Workspace-relative path.
        path: String,
    },
    /// A path observed as absent now exists in the workspace.
    AbsentPathCreated {
        /// Workspace-relative path that appeared.
        path: String,
    },
    /// An observed environment variable changed or was added/removed.
    EnvChanged {
        /// Environment variable name.
        name: String,
    },
    /// The tool depended on wall or monotonic time; a matching boundary transcript does not waive
    /// fresh execution.
    ClockEffect {
        /// Whether a boundary transcript happened to match.
        boundary_transcript_matched: bool,
    },
    /// The tool depended on entropy/randomness; a matching boundary transcript does not waive
    /// fresh execution.
    EntropyEffect {
        /// Whether a boundary transcript happened to match.
        boundary_transcript_matched: bool,
    },
    /// The tool touched the network/socket boundary; a matching boundary transcript does not waive
    /// fresh execution.
    NetworkEffect {
        /// Whether a boundary transcript happened to match.
        boundary_transcript_matched: bool,
    },
    /// The tool's observations are incomplete or an untracked effect occurred.
    UncertainObservations {
        /// Whether a boundary transcript happened to match.
        boundary_transcript_matched: bool,
    },
    /// An earlier step in the trace diverged, so every subsequent step must replay fresh from the
    /// original world.
    PriorStepDiverged {
        /// Zero-based index of the first diverged step.
        first_diverged_index: usize,
    },
}

impl ReuseBlocker {
    /// Stable error/reason code matched by callers and measurements.
    pub fn code(&self) -> &'static str {
        match self {
            ReuseBlocker::InputChanged { .. } => "read_set_input_changed",
            ReuseBlocker::InputMissing { .. } => "read_set_input_missing",
            ReuseBlocker::AbsentPathCreated { .. } => "read_set_absent_path_created",
            ReuseBlocker::EnvChanged { .. } => "read_set_env_changed",
            ReuseBlocker::ClockEffect { .. } => "read_set_clock_effect",
            ReuseBlocker::EntropyEffect { .. } => "read_set_entropy_effect",
            ReuseBlocker::NetworkEffect { .. } => "read_set_network_effect",
            ReuseBlocker::UncertainObservations { .. } => "read_set_uncertain",
            ReuseBlocker::PriorStepDiverged { .. } => "read_set_prior_diverged",
        }
    }
}

impl fmt::Display for ReuseBlocker {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ReuseBlocker::InputChanged {
                path,
                expected_sha256,
                actual_sha256,
            } => write!(
                f,
                "observed input {path} changed (expected {expected_sha256}, got {actual_sha256})"
            ),
            ReuseBlocker::InputMissing { path } => {
                write!(f, "observed input {path} is missing")
            }
            ReuseBlocker::AbsentPathCreated { path } => {
                write!(f, "observed absent path {path} now exists")
            }
            ReuseBlocker::EnvChanged { name } => {
                write!(f, "observed environment variable {name} changed")
            }
            ReuseBlocker::ClockEffect {
                boundary_transcript_matched,
            } => write!(
                f,
                "tool read clock (boundary_transcript_matched={boundary_transcript_matched}); fresh execution required"
            ),
            ReuseBlocker::EntropyEffect {
                boundary_transcript_matched,
            } => write!(
                f,
                "tool read entropy (boundary_transcript_matched={boundary_transcript_matched}); fresh execution required"
            ),
            ReuseBlocker::NetworkEffect {
                boundary_transcript_matched,
            } => write!(
                f,
                "tool touched network (boundary_transcript_matched={boundary_transcript_matched}); fresh execution required"
            ),
            ReuseBlocker::UncertainObservations {
                boundary_transcript_matched,
            } => write!(
                f,
                "observations uncertain or untracked effect present (boundary_transcript_matched={boundary_transcript_matched}); fresh execution required"
            ),
            ReuseBlocker::PriorStepDiverged {
                first_diverged_index,
            } => write!(
                f,
                "prior step {first_diverged_index} diverged; fresh replay required"
            ),
        }
    }
}

/// Decision for a single recorded tool step.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReuseDecision {
    /// Every recorded observation still holds and no non-deterministic or unknown effect occurred.
    ReuseCached,
    /// Cached result cannot be reused; fresh execution is required for the stated reason.
    RequireFresh(ReuseBlocker),
}

/// Result of replaying one step in a multi-step trace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StepExecution {
    /// Identifier of the step.
    pub step_id: String,
    /// Zero-based index in the recorded trace.
    pub index: usize,
    /// `true` when the recorded output was reused without re-running the tool.
    pub reused: bool,
    /// Reason fresh execution was required, or `None` when reused.
    pub blocker: Option<ReuseBlocker>,
    /// Output produced (either cached or from fresh execution).
    pub output: ToolOutput,
}

/// Aggregate result of replaying a recorded trace from the first divergence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReplayTraceResult {
    /// Zero-based index of the first step that could not be reused, if any.
    pub first_divergence: Option<usize>,
    /// Number of steps satisfied from the cached trace.
    pub reused_count: usize,
    /// Number of steps executed fresh against the world.
    pub fresh_count: usize,
    /// Per-step execution outcomes in trace order.
    pub steps: Vec<StepExecution>,
}

/// Records the current filesystem observation for `rel_path` inside `workspace_root`.
///
/// Returns [`Observation::FilePresent`] when `rel_path` is a regular file, or
/// [`Observation::PathAbsent`] when it does not exist. Rejects paths that escape `workspace_root`.
pub fn observe_path(workspace_root: &Path, rel_path: &str) -> io::Result<Observation> {
    let full = resolve_safe_path(workspace_root, rel_path)?;
    match fs::symlink_metadata(&full) {
        Ok(meta) if meta.is_file() => {
            let bytes = fs::read(&full)?;
            Ok(Observation::FilePresent {
                path: rel_path.to_string(),
                sha256: sha256_hex(&bytes),
                bytes: bytes.len() as u64,
            })
        }
        Ok(_) => Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("path {rel_path} is not a regular file"),
        )),
        Err(err) if err.kind() == io::ErrorKind::NotFound => Ok(Observation::PathAbsent {
            path: rel_path.to_string(),
        }),
        Err(err) => Err(err),
    }
}

/// Decides whether `step` may reuse its cached output against `workspace_root` and `env`.
///
/// Effect flags are checked before filesystem probes and fail closed: `clock_read`, `entropy_read`,
/// `network_touched`, and `unknown_effect` always produce [`ReuseDecision::RequireFresh`] even when
/// `effects.boundary_transcript_matched` is `true`.
pub fn evaluate_reuse(
    step: &RecordedToolStep,
    workspace_root: &Path,
    env: &BTreeMap<String, String>,
) -> io::Result<ReuseDecision> {
    let matched = step.effects.boundary_transcript_matched;
    if step.effects.unknown_effect {
        return Ok(ReuseDecision::RequireFresh(
            ReuseBlocker::UncertainObservations {
                boundary_transcript_matched: matched,
            },
        ));
    }
    if step.effects.clock_read {
        return Ok(ReuseDecision::RequireFresh(ReuseBlocker::ClockEffect {
            boundary_transcript_matched: matched,
        }));
    }
    if step.effects.entropy_read {
        return Ok(ReuseDecision::RequireFresh(ReuseBlocker::EntropyEffect {
            boundary_transcript_matched: matched,
        }));
    }
    if step.effects.network_touched {
        return Ok(ReuseDecision::RequireFresh(ReuseBlocker::NetworkEffect {
            boundary_transcript_matched: matched,
        }));
    }

    for observation in &step.observations {
        match observation {
            Observation::FilePresent {
                path,
                sha256,
                bytes,
            } => {
                let full = match resolve_safe_path(workspace_root, path) {
                    Ok(p) => p,
                    Err(_) => {
                        return Ok(ReuseDecision::RequireFresh(
                            ReuseBlocker::UncertainObservations {
                                boundary_transcript_matched: matched,
                            },
                        ));
                    }
                };
                match fs::symlink_metadata(&full) {
                    Ok(meta) if meta.is_file() => {
                        let data = fs::read(&full)?;
                        let actual_sha256 = sha256_hex(&data);
                        if data.len() as u64 != *bytes || actual_sha256 != *sha256 {
                            return Ok(ReuseDecision::RequireFresh(ReuseBlocker::InputChanged {
                                path: path.clone(),
                                expected_sha256: sha256.clone(),
                                actual_sha256,
                            }));
                        }
                    }
                    Ok(_) => {
                        return Ok(ReuseDecision::RequireFresh(ReuseBlocker::InputMissing {
                            path: path.clone(),
                        }));
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {
                        return Ok(ReuseDecision::RequireFresh(ReuseBlocker::InputMissing {
                            path: path.clone(),
                        }));
                    }
                    Err(err) => return Err(err),
                }
            }
            Observation::PathAbsent { path } => {
                let full = match resolve_safe_path(workspace_root, path) {
                    Ok(p) => p,
                    Err(_) => {
                        return Ok(ReuseDecision::RequireFresh(
                            ReuseBlocker::UncertainObservations {
                                boundary_transcript_matched: matched,
                            },
                        ));
                    }
                };
                match fs::symlink_metadata(&full) {
                    Ok(_) => {
                        return Ok(ReuseDecision::RequireFresh(
                            ReuseBlocker::AbsentPathCreated { path: path.clone() },
                        ));
                    }
                    Err(err) if err.kind() == io::ErrorKind::NotFound => {}
                    Err(err) => return Err(err),
                }
            }
            Observation::EnvVar { name, value } => {
                if env.get(name).map(String::as_str) != value.as_deref() {
                    return Ok(ReuseDecision::RequireFresh(ReuseBlocker::EnvChanged {
                        name: name.clone(),
                    }));
                }
            }
        }
    }

    Ok(ReuseDecision::ReuseCached)
}

/// Replays `recorded` against `workspace_root` and `env`, reusing cached outputs only for the
/// unbroken prefix where [`evaluate_reuse`] returns [`ReuseDecision::ReuseCached`].
///
/// Starting at the first step where reuse is blocked (`first_divergence`), every remaining step is
/// executed fresh via `run_fresh(index, step, &blocker)` against the live/original world so side
/// effects from the diverged step propagate faithfully.
pub fn replay_from_first_divergence<F, E>(
    recorded: &[RecordedToolStep],
    workspace_root: &Path,
    env: &BTreeMap<String, String>,
    mut run_fresh: F,
) -> Result<ReplayTraceResult, E>
where
    F: FnMut(usize, &RecordedToolStep, &ReuseBlocker) -> Result<ToolOutput, E>,
    E: From<io::Error>,
{
    let mut first_divergence: Option<usize> = None;
    let mut reused_count = 0usize;
    let mut fresh_count = 0usize;
    let mut steps = Vec::with_capacity(recorded.len());

    for (index, step) in recorded.iter().enumerate() {
        let blocker = if let Some(first) = first_divergence {
            Some(ReuseBlocker::PriorStepDiverged {
                first_diverged_index: first,
            })
        } else {
            match evaluate_reuse(step, workspace_root, env)? {
                ReuseDecision::ReuseCached => None,
                ReuseDecision::RequireFresh(reason) => {
                    first_divergence = Some(index);
                    Some(reason)
                }
            }
        };

        if let Some(reason) = blocker {
            let output = run_fresh(index, step, &reason)?;
            fresh_count += 1;
            steps.push(StepExecution {
                step_id: step.step_id.clone(),
                index,
                reused: false,
                blocker: Some(reason),
                output,
            });
        } else {
            reused_count += 1;
            steps.push(StepExecution {
                step_id: step.step_id.clone(),
                index,
                reused: true,
                blocker: None,
                output: step.output.clone(),
            });
        }
    }

    Ok(ReplayTraceResult {
        first_divergence,
        reused_count,
        fresh_count,
        steps,
    })
}

fn resolve_safe_path(root: &Path, rel_path: &str) -> io::Result<PathBuf> {
    if rel_path.is_empty() || rel_path.starts_with('/') || rel_path.contains('\\') {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("invalid relative observation path {rel_path:?}"),
        ));
    }
    let rel = Path::new(rel_path);
    for component in rel.components() {
        if !matches!(component, Component::Normal(_)) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("unsafe relative observation path {rel_path:?}"),
            ));
        }
    }
    Ok(root.join(rel))
}

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use fmt::Write as _;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_output(tag: &str) -> ToolOutput {
        ToolOutput {
            exit_code: 0,
            stdout: tag.to_string(),
            stderr: String::new(),
        }
    }

    fn base_step(
        step_id: &str,
        observations: Vec<Observation>,
        effects: EffectFlags,
    ) -> RecordedToolStep {
        RecordedToolStep {
            step_id: step_id.to_string(),
            command: vec!["tool".to_string(), step_id.to_string()],
            observations,
            effects,
            output: sample_output(&format!("cached:{step_id}")),
        }
    }

    #[test]
    fn reuses_cached_result_when_all_observations_hold() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("input.txt"), b"alpha\n").unwrap();
        let obs = vec![
            observe_path(dir.path(), "input.txt").unwrap(),
            observe_path(dir.path(), "override.cfg").unwrap(),
            Observation::EnvVar {
                name: "MODE".to_string(),
                value: Some("strict".to_string()),
            },
        ];
        assert!(matches!(obs[1], Observation::PathAbsent { .. }));

        let step = base_step("s0", obs, EffectFlags::default());
        let env = BTreeMap::from([("MODE".to_string(), "strict".to_string())]);
        let decision = evaluate_reuse(&step, dir.path(), &env).unwrap();
        assert_eq!(decision, ReuseDecision::ReuseCached);
    }

    #[test]
    fn invalidates_on_changed_input_missing_input_absent_path_created_and_env() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), b"v1").unwrap();
        let obs_a = observe_path(dir.path(), "a.txt").unwrap();
        let obs_missing = observe_path(dir.path(), "override.cfg").unwrap();
        let env = BTreeMap::from([("MODE".to_string(), "strict".to_string())]);

        // 1. Input changed.
        fs::write(dir.path().join("a.txt"), b"v2").unwrap();
        let step_a = base_step("a", vec![obs_a.clone()], EffectFlags::default());
        assert!(matches!(
            evaluate_reuse(&step_a, dir.path(), &env).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::InputChanged { ref path, .. }) if path == "a.txt"
        ));

        // 2. Input missing.
        fs::remove_file(dir.path().join("a.txt")).unwrap();
        assert!(matches!(
            evaluate_reuse(&step_a, dir.path(), &env).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::InputMissing { ref path }) if path == "a.txt"
        ));

        // 3. Previously absent path created.
        fs::write(dir.path().join("override.cfg"), b"enable=1").unwrap();
        let step_absent = base_step("absent", vec![obs_missing], EffectFlags::default());
        assert!(matches!(
            evaluate_reuse(&step_absent, dir.path(), &env).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::AbsentPathCreated { ref path }) if path == "override.cfg"
        ));

        // 4. Environment variable changed.
        let step_env = base_step(
            "env",
            vec![Observation::EnvVar {
                name: "MODE".to_string(),
                value: Some("strict".to_string()),
            }],
            EffectFlags::default(),
        );
        let env_changed = BTreeMap::from([("MODE".to_string(), "relaxed".to_string())]);
        assert!(matches!(
            evaluate_reuse(&step_env, dir.path(), &env_changed).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::EnvChanged { ref name }) if name == "MODE"
        ));
    }

    #[test]
    fn matching_boundary_transcript_never_waives_fresh_execution_for_effects_or_uncertainty() {
        let dir = tempfile::tempdir().unwrap();
        let env = BTreeMap::new();

        let clock_step = base_step(
            "clock",
            vec![],
            EffectFlags {
                clock_read: true,
                boundary_transcript_matched: true,
                ..EffectFlags::default()
            },
        );
        assert_eq!(
            evaluate_reuse(&clock_step, dir.path(), &env).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::ClockEffect {
                boundary_transcript_matched: true
            })
        );

        let entropy_step = base_step(
            "entropy",
            vec![],
            EffectFlags {
                entropy_read: true,
                boundary_transcript_matched: true,
                ..EffectFlags::default()
            },
        );
        assert_eq!(
            evaluate_reuse(&entropy_step, dir.path(), &env).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::EntropyEffect {
                boundary_transcript_matched: true
            })
        );

        let network_step = base_step(
            "network",
            vec![],
            EffectFlags {
                network_touched: true,
                boundary_transcript_matched: true,
                ..EffectFlags::default()
            },
        );
        assert_eq!(
            evaluate_reuse(&network_step, dir.path(), &env).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::NetworkEffect {
                boundary_transcript_matched: true
            })
        );

        let uncertain_step = base_step(
            "uncertain",
            vec![],
            EffectFlags {
                unknown_effect: true,
                boundary_transcript_matched: true,
                ..EffectFlags::default()
            },
        );
        assert_eq!(
            evaluate_reuse(&uncertain_step, dir.path(), &env).unwrap(),
            ReuseDecision::RequireFresh(ReuseBlocker::UncertainObservations {
                boundary_transcript_matched: true
            })
        );
    }

    #[test]
    fn replays_from_first_divergence_and_forces_fresh_execution_for_tail() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("s0.txt"), b"fixed").unwrap();
        fs::write(dir.path().join("s1.txt"), b"old").unwrap();
        fs::write(dir.path().join("s2.txt"), b"fixed").unwrap();

        let trace = vec![
            base_step(
                "step-0",
                vec![observe_path(dir.path(), "s0.txt").unwrap()],
                EffectFlags::default(),
            ),
            base_step(
                "step-1",
                vec![observe_path(dir.path(), "s1.txt").unwrap()],
                EffectFlags::default(),
            ),
            base_step(
                "step-2",
                vec![observe_path(dir.path(), "s2.txt").unwrap()],
                EffectFlags::default(),
            ),
        ];

        // Mutate s1.txt only: step-0 should reuse, step-1 diverges, step-2 must also run fresh
        // even though s2.txt itself did not change.
        fs::write(dir.path().join("s1.txt"), b"new").unwrap();
        let env = BTreeMap::new();
        let mut executed = Vec::new();
        let replay: ReplayTraceResult =
            replay_from_first_divergence(&trace, dir.path(), &env, |idx, step, blocker| {
                executed.push((idx, step.step_id.clone(), blocker.code().to_string()));
                Ok::<ToolOutput, io::Error>(sample_output(&format!("fresh:{}", step.step_id)))
            })
            .unwrap();

        assert_eq!(replay.first_divergence, Some(1));
        assert_eq!(replay.reused_count, 1);
        assert_eq!(replay.fresh_count, 2);
        assert!(replay.steps[0].reused);
        assert_eq!(replay.steps[0].output.stdout, "cached:step-0");
        assert!(!replay.steps[1].reused);
        assert_eq!(replay.steps[1].output.stdout, "fresh:step-1");
        assert!(!replay.steps[2].reused);
        assert_eq!(
            replay.steps[2].blocker,
            Some(ReuseBlocker::PriorStepDiverged {
                first_diverged_index: 1
            })
        );
        assert_eq!(
            executed,
            vec![
                (
                    1,
                    "step-1".to_string(),
                    "read_set_input_changed".to_string()
                ),
                (
                    2,
                    "step-2".to_string(),
                    "read_set_prior_diverged".to_string()
                ),
            ]
        );
    }
}
