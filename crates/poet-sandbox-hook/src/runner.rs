//! Host boundary trait, sandboxed run orchestration, and automatic multi-language seed
//! preparation.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use crate::error::{Error, EXIT_NOT_STARTED, EXIT_SANDBOX_FAILED, EXIT_TIMED_OUT};
use crate::hook::{
    guest_dir, resolve_command_target, resolve_leading_cd, subdir_detect_dirs, TargetResolution,
};
use crate::seed;

/// Policy state reported by `poet-sandbox policy path`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyState {
    /// A policy file exists at this path.
    Present(PathBuf),
    /// The workspace exists, with no policy file yet.
    Absent(PathBuf),
    /// The directory is not yet registered in a workspace.
    NoWorkspace,
}

/// Output stream of a guest command.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Stream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// How the guest command terminated.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Exit {
    /// Normal exit code.
    Code(i32),
    /// Terminated by a signal.
    Signal(i32),
    /// Timed out or interrupted.
    TimedOut,
    /// Could not be started in the guest.
    NotStarted(String),
}

impl Exit {
    /// POSIX shell exit code corresponding to this termination.
    pub fn code(&self) -> i32 {
        match self {
            Exit::Code(c) => *c,
            Exit::Signal(s) => 128 + s,
            Exit::TimedOut => EXIT_TIMED_OUT,
            Exit::NotStarted(_) => EXIT_NOT_STARTED,
        }
    }
}

/// Counts of added, changed and deleted paths.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Counts {
    /// Added paths.
    pub added: u64,
    /// Changed paths.
    pub changed: u64,
    /// Deleted paths.
    pub deleted: u64,
}

impl Counts {
    /// Sum of added, changed and deleted counts.
    pub fn total(&self) -> u64 {
        self.added + self.changed + self.deleted
    }
}

/// Domain event streamed from a `poet-sandbox vm session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SessionEvent {
    /// Chunk of command output.
    Output(Stream, String),
    /// Command exit.
    Exited(Exit),
    /// Session finished with receipt and changeset.
    Finished(Finished),
}

/// Final summary of a kept sandbox session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Finished {
    /// Kept copy ID.
    pub kept: Option<String>,
    /// Reviewable changeset counts.
    pub changes: Counts,
    /// File and symlink paths to keep in the git patch.
    pub paths: BTreeSet<String>,
    /// Gitignored changes excluded from review.
    pub ignored: Counts,
    /// Suggested policy hosts line when outbound hosts were refused.
    pub policy_line: Option<String>,
    /// Signed receipt JSON document.
    pub receipt: String,
}

/// Request to run a single command inside a kept `poet-sandbox vm session`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionRequest {
    /// Enclosing Git repository root.
    pub root: PathBuf,
    /// Explicit workspace policy file, or `None` for zero-config auto-detected offline mode.
    pub policy: Option<PathBuf>,
    /// Whether to silently initialize the workspace when absent (`--init`).
    pub init: bool,
    /// Additional allowed outbound hosts (`--allow-host`).
    pub allow_hosts: Vec<String>,
    /// Additional host directories scanned for toolchain manifests in zero-config mode
    /// (`--detect-dir`).
    pub detect_dirs: Vec<PathBuf>,
    /// Toolchains ensured in zero-config mode when no manifest declares them (`--toolchain`).
    pub toolchains: Vec<String>,
    /// Command argv passed to the guest (`["sh", "-c", ...]`).
    pub argv: Vec<String>,
    /// Guest working directory, or `None` for `/work`.
    pub dir: Option<String>,
    /// Read-only seeds mounted into `/work/<path>`.
    pub seeds: Vec<SeedMount>,
}

/// One read-only seed mounted into a sandbox session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedMount {
    /// Relative path under `/work`.
    pub path: String,
    /// Seed image SHA-256 digest.
    pub digest: String,
}

/// Metadata for a stored seed in poet-sandbox's seed store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seed {
    /// Content digest (64 hex digits).
    pub digest: String,
    /// Label assigned when created.
    pub label: String,
}

/// Request to create a seed image from a kept session's copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedRequest {
    /// Repository root.
    pub root: PathBuf,
    /// Kept copy ID.
    pub kept: String,
    /// Relative path inside `/work`.
    pub path: String,
    /// Optional subpaths (`--only`) inside `path`.
    pub only: Vec<String>,
    /// Deterministic label for lookup and pruning.
    pub label: String,
}

/// How one language's build seed behaved during a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SeedStatus {
    /// Reused existing read-only seed(s) from an earlier fill.
    Used {
        /// Digests of mounted seeds.
        digests: Vec<String>,
    },
    /// Created new read-only seed(s) in a cold fill session and mounted them.
    Made {
        /// Digests of newly created seeds.
        digests: Vec<String>,
    },
    /// Fill failed (now or earlier for this lock key); command ran without this seed.
    FillFailed {
        /// Reason for the failure.
        reason: String,
    },
}

/// Per-language seed outcome recorded in [`RunReport`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedEntry {
    /// Language seeded (`rust`, `go`, `node`, `python`).
    pub language: seed::Language,
    /// What happened for this language.
    pub status: SeedStatus,
}

/// System boundary port implemented by [`crate::host::System`] and fake hosts in tests.
pub trait Host {
    /// Enclosing Git repository root for `dir`.
    fn git_root(&self, dir: &Path) -> Option<PathBuf>;
    /// Canonicalizes `dir` if it exists as a directory on the host.
    fn canonical_dir(&self, dir: &Path) -> Option<PathBuf> {
        let _ = dir;
        None
    }
    /// Workspace policy state for `root`.
    fn policy(&self, root: &Path) -> Result<PolicyState, Error>;
    /// Runs one kept VM session, streaming events to `event`.
    fn session(
        &self,
        request: &SessionRequest,
        event: &mut dyn FnMut(SessionEvent),
    ) -> Result<(), Error>;
    /// Extracts a filtered git patch of `paths` from `kept` to `out`, returning any missing paths.
    fn patch(
        &self,
        kept: &str,
        out: &Path,
        paths: &BTreeSet<String>,
    ) -> Result<BTreeSet<String>, Error>;
    /// Deletes a kept copy.
    fn delete_kept(&self, kept: &str) -> Result<(), Error>;
    /// Pipes `output` through `poet-filter` when available.
    fn condense(&self, command: &str, output: &str, full: &Path) -> Option<String>;
    /// Writes bytes to `path`, creating parent directories.
    fn write(&self, path: &Path, bytes: &[u8]) -> Result<(), Error>;
    /// Reads `path`, returning `Ok(None)` if not found.
    fn read(&self, path: &Path) -> Result<Option<Vec<u8>>, Error>;
    /// Lists tracked and unignored files of `root` relative to `root`.
    fn repository_files(&self, root: &Path) -> Result<Vec<String>, Error>;
    /// Lists stored seeds for `root`'s workspace.
    fn seeds(&self, root: &Path) -> Result<Vec<Seed>, Error>;
    /// Creates a new seed image from a kept copy.
    fn make_seed(&self, request: &SeedRequest) -> Result<Seed, Error>;
    /// Deletes an obsolete seed by digest.
    fn delete_seed(&self, root: &Path, digest: &str) -> Result<(), Error>;
}

/// Request to execute a shell command inside poet-sandbox's VM sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunRequest {
    /// Working directory inside a Git repository.
    pub dir: PathBuf,
    /// Shell command line (simple or compound) run via `sh -c`.
    pub command: String,
    /// Directory storing patches, receipts and seed failure marks.
    pub data_dir: PathBuf,
    /// Whether to condense command output via `poet-filter` when available.
    pub condense: bool,
    /// Whether to prepare and mount automatic multi-language read-only build seeds.
    pub use_seeds: bool,
    /// Additional outbound hosts allowed for this run.
    pub allow_hosts: Vec<String>,
    /// Allow zero-config offline execution when the repository has no workspace or policy yet.
    pub zero_config: bool,
}

/// Structured result of a sandboxed run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunReport {
    /// How the guest command ended.
    pub exit: Exit,
    /// Path to the filtered git patch when reviewable file changes occurred.
    pub patch: Option<PathBuf>,
    /// Path to the signed receipt JSON.
    pub receipt: PathBuf,
    /// Reviewable change counts.
    pub changes: Counts,
    /// Gitignored change counts left out of the patch.
    pub ignored: Counts,
    /// Suggested policy hosts line when hosts were refused.
    pub policy_line: Option<String>,
    /// Condensed output when `condense` was enabled.
    pub condensed: Option<String>,
    /// Per-language read-only build seed outcomes for this run.
    pub seeds: Vec<SeedEntry>,
}

/// Runs a simple or compound shell command inside poet-sandbox's VM sandbox, automatically mounting
/// read-only build seeds for Rust, Go, Node and Python and returning reviewable writes as a patch.
pub fn run(
    host: &dyn Host,
    request: &RunRequest,
    output: &mut dyn FnMut(Stream, &str),
) -> Result<RunReport, Error> {
    let (effective_dir, effective_command, root, detect_dirs) =
        match resolve_command_target(host, &request.dir, &request.command) {
            TargetResolution::Single {
                dir,
                root: Some(root),
                detect_dirs,
                guest_command,
            } => (dir, guest_command, root, detect_dirs),
            TargetResolution::Single {
                dir, root: None, ..
            } => {
                return Err(Error::NotARepository {
                    dir: dir.display().to_string(),
                });
            }
            TargetResolution::OutsideRepository | TargetResolution::MultipleRepositories => {
                let (dir, cmd) = resolve_leading_cd(host, &request.dir, &request.command);
                let root = host.git_root(&dir).ok_or_else(|| Error::NotARepository {
                    dir: dir.display().to_string(),
                })?;
                let detect_dirs = subdir_detect_dirs(Some(&root), &dir);
                (dir, cmd, root, detect_dirs)
            }
        };
    let policy = match host.policy(&root)? {
        PolicyState::Present(p) => Some(p),
        PolicyState::Absent(p) => {
            if request.zero_config {
                None
            } else {
                return Err(Error::NoPolicy {
                    path: p.display().to_string(),
                });
            }
        }
        PolicyState::NoWorkspace => {
            if request.zero_config {
                None
            } else {
                return Err(Error::NoWorkspace {
                    root: root.display().to_string(),
                });
            }
        }
    };
    let dir = guest_dir(&root, &effective_dir)?;
    let toolchains: Vec<String> = seed::languages_for_command(&effective_command)
        .into_iter()
        .map(|lang| lang.name().to_string())
        .collect();
    let prepared_seeds = if request.use_seeds {
        prepare_seeds(
            host,
            &root,
            policy.as_deref(),
            &detect_dirs,
            request,
            &effective_command,
            output,
        )?
    } else {
        PreparedSeeds::default()
    };
    let guest_script = seed::wrap_command_with_prelude(
        &effective_command,
        &prepared_seeds.env_defaults,
        &prepared_seeds.prepend_paths,
        &prepared_seeds.preludes,
    );
    let session = SessionRequest {
        root: root.clone(),
        policy,
        init: request.zero_config,
        allow_hosts: request.allow_hosts.clone(),
        detect_dirs,
        toolchains,
        argv: vec!["sh".into(), "-c".into(), guest_script],
        dir,
        seeds: prepared_seeds.mounts,
    };
    let mut gathered = String::new();
    let mut exit = None;
    let mut finished = None;
    host.session(&session, &mut |event| match event {
        SessionEvent::Output(stream, text) if request.condense => {
            let _ = stream;
            gathered.push_str(&text);
        }
        SessionEvent::Output(stream, text) => output(stream, &text),
        SessionEvent::Exited(e) => exit = Some(e),
        SessionEvent::Finished(f) => finished = Some(f),
    })?;
    let finished = finished.ok_or_else(|| Error::SandboxFailed {
        code: None,
        detail: "the sandbox session ended without its finished event".into(),
    })?;
    let exit = exit.ok_or_else(|| Error::SandboxFailed {
        code: None,
        detail: "the sandbox session ended without the command's exit".into(),
    })?;
    let kept_id = finished.kept.clone().ok_or_else(|| Error::SandboxFailed {
        code: None,
        detail: "the sandbox session kept no copy".into(),
    })?;
    let run_dir = request.data_dir.join("runs").join(&kept_id);
    let receipt = run_dir.join("receipt.json");
    host.write(&receipt, finished.receipt.as_bytes())?;
    let condensed = if request.condense {
        let full = run_dir.join("output.txt");
        host.write(&full, gathered.as_bytes())?;
        Some(
            host.condense(&effective_command, &gathered, &full)
                .unwrap_or(gathered),
        )
    } else {
        None
    };
    let patch = if finished.paths.is_empty() {
        None
    } else {
        let patch = run_dir.join("changes.patch");
        let missing = host.patch(&kept_id, &patch, &finished.paths)?;
        if !missing.is_empty() {
            return Err(Error::SandboxFailed {
                code: None,
                detail: format!(
                    "the patch of kept copy {kept_id} has no change for {}; the copy is kept",
                    missing.into_iter().collect::<Vec<_>>().join(", ")
                ),
            });
        }
        Some(patch)
    };
    host.delete_kept(&kept_id)?;
    Ok(RunReport {
        exit,
        patch,
        receipt,
        changes: finished.changes,
        ignored: finished.ignored,
        policy_line: finished.policy_line,
        condensed,
        seeds: prepared_seeds.entries,
    })
}

#[derive(Default)]
struct PreparedSeeds {
    mounts: Vec<SeedMount>,
    env_defaults: Vec<(String, String)>,
    prepend_paths: Vec<String>,
    preludes: Vec<String>,
    entries: Vec<SeedEntry>,
}

/// Finds or creates read-only build seeds for every seedable language invoked by `command`.
fn prepare_seeds(
    host: &dyn Host,
    root: &Path,
    policy: Option<&Path>,
    detect_dirs: &[PathBuf],
    request: &RunRequest,
    command: &str,
    output: &mut dyn FnMut(Stream, &str),
) -> Result<PreparedSeeds, Error> {
    let languages = seed::languages_for_command(command);
    if languages.is_empty() {
        return Ok(PreparedSeeds::default());
    }
    let repo_files = host.repository_files(root)?;
    let policy_bytes = match policy {
        Some(p) => host.read(p)?,
        None => None,
    };
    let policy_lock = match policy {
        Some(p) => host.read(&p.with_file_name("policy.lock"))?,
        None => None,
    };
    let mut existing_seeds = host.seeds(root)?;
    let mut prepared = PreparedSeeds::default();
    if languages.contains(&seed::Language::Rust) {
        prepared.preludes.push(seed::RUST_JOBS_GUARD.to_string());
    }

    for language in languages {
        let Some(plan) =
            seed::plan_for_language(language, root, &repo_files, policy_lock.as_deref(), |p| {
                host.read(p)
            })?
        else {
            continue;
        };

        // Check whether every planned artifact already exists in the seed store.
        let mut matched_mounts = Vec::with_capacity(plan.artifacts.len());
        let mut matched_digests = Vec::with_capacity(plan.artifacts.len());
        for artifact in &plan.artifacts {
            if let Some(found) = existing_seeds
                .iter()
                .rev()
                .find(|s| s.label == artifact.label)
            {
                matched_mounts.push(SeedMount {
                    path: artifact.path.clone(),
                    digest: found.digest.clone(),
                });
                matched_digests.push(found.digest.clone());
            }
        }
        if matched_mounts.len() == plan.artifacts.len() {
            prepared.mounts.extend(matched_mounts);
            prepared.env_defaults.extend(plan.env_defaults);
            prepared.prepend_paths.extend(plan.prepend_paths);
            prepared.entries.push(SeedEntry {
                language,
                status: SeedStatus::Used {
                    digests: matched_digests,
                },
            });
            continue;
        }

        // Skip filling if an earlier fill for this exact key + policy state already failed.
        let mark_stem =
            seed::failure_mark_key(&plan, policy_bytes.as_deref(), &request.allow_hosts);
        let mark = request
            .data_dir
            .join("seeds")
            .join(format!("{mark_stem}.failed"));
        if host.read(&mark)?.is_some() {
            prepared.entries.push(SeedEntry {
                language,
                status: SeedStatus::FillFailed {
                    reason: format!(
                        "an earlier {} seed fill with this key failed; {} says why, and deleting it tries again",
                        language.name(),
                        mark.display()
                    ),
                },
            });
            continue;
        }

        output(
            Stream::Stderr,
            &format!(
                "poet-sandbox-hook: preparing read-only {} build seed once for this run and later ones\n",
                language.name()
            ),
        );
        match fill_plan(host, root, policy, detect_dirs, request, &plan) {
            Ok(created) => {
                for artifact in &plan.artifacts {
                    for old in existing_seeds.iter().filter(|s| {
                        s.label.starts_with(&artifact.label_prefix) && s.label != artifact.label
                    }) {
                        let _ = host.delete_seed(root, &old.digest);
                    }
                }
                let mut digests = Vec::with_capacity(created.len());
                for (artifact, made) in plan.artifacts.iter().zip(created) {
                    prepared.mounts.push(SeedMount {
                        path: artifact.path.clone(),
                        digest: made.digest.clone(),
                    });
                    digests.push(made.digest.clone());
                    existing_seeds.push(made);
                }
                prepared.env_defaults.extend(plan.env_defaults);
                prepared.prepend_paths.extend(plan.prepend_paths);
                prepared.entries.push(SeedEntry {
                    language,
                    status: SeedStatus::Made { digests },
                });
            }
            Err(e) => {
                let transient_host_error = matches!(&e, Error::PoetSandboxUnavailable(_))
                    || matches!(
                        &e,
                        Error::SandboxFailed { code: Some(code), .. }
                            if code == "sandbox_unavailable"
                    );
                let reason = e.to_string();
                if !transient_host_error {
                    host.write(&mark, reason.as_bytes())?;
                }
                prepared.entries.push(SeedEntry {
                    language,
                    status: SeedStatus::FillFailed { reason },
                });
            }
        }
    }

    Ok(prepared)
}

fn fill_plan(
    host: &dyn Host,
    root: &Path,
    policy: Option<&Path>,
    detect_dirs: &[PathBuf],
    request: &RunRequest,
    plan: &seed::SeedPlan,
) -> Result<Vec<Seed>, Error> {
    let mut allow_hosts = request.allow_hosts.clone();
    if policy.is_none() {
        for host in &plan.fill_hosts {
            if !allow_hosts.iter().any(|h| h == host) {
                allow_hosts.push(host.clone());
            }
        }
    }
    let session = SessionRequest {
        root: root.to_path_buf(),
        policy: policy.map(Path::to_path_buf),
        init: request.zero_config,
        allow_hosts,
        detect_dirs: detect_dirs.to_vec(),
        toolchains: vec![plan.language.name().to_string()],
        argv: vec!["sh".into(), "-c".into(), plan.fill_script.clone()],
        dir: None,
        seeds: Vec::new(),
    };
    let mut gathered = String::new();
    let mut exit = None;
    let mut finished = None;
    host.session(&session, &mut |event| match event {
        SessionEvent::Output(_, text) => gathered.push_str(&text),
        SessionEvent::Exited(e) => exit = Some(e),
        SessionEvent::Finished(f) => finished = Some(f),
    })?;
    let kept = finished
        .as_ref()
        .and_then(|f| f.kept.clone())
        .ok_or_else(|| Error::SandboxFailed {
            code: None,
            detail: "the fill session kept no copy".into(),
        })?;
    let run_dir = request.data_dir.join("runs").join(&kept);
    let full = run_dir.join("output.txt");
    let policy_line = finished.as_ref().and_then(|f| f.policy_line.clone());
    let made = host
        .write(
            &run_dir.join("receipt.json"),
            finished.map(|f| f.receipt).unwrap_or_default().as_bytes(),
        )
        .and_then(|()| host.write(&full, gathered.as_bytes()))
        .and_then(|()| match exit {
            Some(Exit::Code(0)) => {
                let mut created = Vec::with_capacity(plan.artifacts.len());
                for artifact in &plan.artifacts {
                    created.push(host.make_seed(&SeedRequest {
                        root: root.to_path_buf(),
                        kept: kept.clone(),
                        path: artifact.path.clone(),
                        only: artifact.only.clone(),
                        label: artifact.label.clone(),
                    })?);
                }
                Ok(created)
            }
            other => {
                let policy_hint = match policy_line {
                    Some(line) => format!(
                        "; the policy refused hosts, and would allow them with: {line}"
                    ),
                    None => String::new(),
                };
                let lock_hint = if plan.language == seed::Language::Rust
                    && gathered.contains("cannot update the lock file")
                {
                    "; Cargo.lock is out of sync with Cargo.toml (update Cargo.lock before seeding)"
                } else {
                    ""
                };
                Err(Error::SandboxFailed {
                    code: None,
                    detail: format!(
                        "the {} fill script ended with exit code {}{policy_hint}{lock_hint}; its output is in {}",
                        plan.language.name(),
                        other.map_or(EXIT_SANDBOX_FAILED, |e| e.code()),
                        full.display()
                    ),
                })
            }
        });
    let deleted = host.delete_kept(&kept);
    let made = made?;
    deleted?;
    Ok(made)
}
