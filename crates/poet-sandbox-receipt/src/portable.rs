//! Portable failure-replay manifests and bundle verification (`chrysopoet/portable-replay`).
//!
//! Exports a reviewed failure bundle from a signed sandbox receipt and workspace inputs, verifies
//! receipt signatures, boundary logs, and content-addressed asset digests on a clean workspace,
//! resolves fresh local authority without carrying secret values, and refuses incomplete bundles
//! explicitly with [`PortableError::Incomplete`].

use std::fmt;
use std::fs;
use std::path::{Path, PathBuf};

use poet_sandbox::{is_seed_path, is_sha256, EgressRules, GuestExit, RootImage};
use serde_json::{json, Value as Json};
use sha2::{Digest, Sha256};

use crate::{exit_json, verify, Error as ReceiptError, Verified};

/// Manifest schema version for portable failure-replay bundles.
pub const MANIFEST_VERSION: u32 = 1;

/// Category of an input asset recorded in a [`PortableManifest`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssetKind {
    /// Regular file materialized inside the clean replay workspace.
    File,
    /// Reviewed policy document carried alongside the manifest.
    Policy,
    /// Optional read-only seed archive referenced by digest.
    Seed,
}

impl AssetKind {
    /// Stable wire name of the asset kind.
    pub fn as_str(self) -> &'static str {
        match self {
            AssetKind::File => "file",
            AssetKind::Policy => "policy",
            AssetKind::Seed => "seed",
        }
    }

    fn parse(text: &str) -> Option<Self> {
        match text {
            "file" => Some(AssetKind::File),
            "policy" => Some(AssetKind::Policy),
            "seed" => Some(AssetKind::Seed),
            _ => None,
        }
    }
}

/// One content-addressed input asset required to reconstruct a run.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InputAsset {
    /// Relative workspace path (validated by [`poet_sandbox::is_seed_path`]).
    pub path: String,
    /// 64 lowercase hex digits SHA-256 of the asset bytes.
    pub sha256: String,
    /// Exact byte length of the asset.
    pub bytes: u64,
    /// Asset category.
    pub kind: AssetKind,
}

/// Authority requirements carried in a manifest. Contains only host rules and secret names, never
/// secret values or host-local credentials, so the target machine must resolve fresh authority.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AuthoritySpec {
    /// Requested guest RAM in MiB.
    pub memory_mib: u32,
    /// Requested guest vCPU count.
    pub cpus: u32,
    /// Allowed egress host expressions (empty means offline).
    pub hosts: Vec<String>,
    /// Secret names required by the run (values are resolved locally, never exported).
    pub secret_names: Vec<String>,
}

/// Fresh authority granted on the receiving machine before replay executes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedAuthority {
    /// Effective egress rules granted locally.
    pub rules: EgressRules,
    /// Local memory ceiling in MiB.
    pub memory_mib: u32,
    /// Local vCPU ceiling.
    pub cpus: u32,
    /// Audit label identifying the local authority grant (for example, policy revision or user).
    pub grant_id: String,
}

/// Explicit port for resolving fresh local authority on the receiving machine.
pub trait AuthorityResolver {
    /// Evaluates `spec` against the receiving machine's live policy and returns fresh authority or
    /// a refusal reason.
    fn resolve(&self, spec: &AuthoritySpec) -> Result<ResolvedAuthority, String>;
}

/// Explicit port for locating a pinned read-only root image on the receiving machine by SHA-256.
pub trait RootImageResolver {
    /// Returns the local path to the root image matching `digest`, or `None` if unavailable.
    fn resolve(&self, digest: &str) -> Result<Option<PathBuf>, String>;
}

/// Reviewed portable manifest describing a failing run to reconstruct on a clean workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PortableManifest {
    /// Schema version (must equal [`MANIFEST_VERSION`]).
    pub version: u32,
    /// Original signed receipt document (`{"receipt": ..., "signature": ...}`).
    pub source_receipt: Json,
    /// Pinned SHA-256 of the guest root image recorded in the receipt.
    pub root_image_digest: String,
    /// Command argv executed in the guest to reproduce the failure.
    pub command: Vec<String>,
    /// Expected exit JSON (produced by [`crate::exit_json`]).
    pub expected_exit: Json,
    /// Expected canonical failing event marker (e.g. stderr diagnostic or exit token).
    pub failing_event: String,
    /// Content-addressed inputs required to materialize the clean workspace.
    pub inputs: Vec<InputAsset>,
    /// Authority requirements to be resolved freshly on the receiving machine.
    pub authority: AuthoritySpec,
}

impl PortableManifest {
    /// Serializes the manifest to canonical JSON.
    pub fn to_json(&self) -> Json {
        json!({
            "version": self.version,
            "source_receipt": self.source_receipt,
            "root_image_digest": self.root_image_digest,
            "command": self.command,
            "expected_exit": self.expected_exit,
            "failing_event": self.failing_event,
            "inputs": self.inputs.iter().map(|a| json!({
                "path": a.path,
                "sha256": a.sha256,
                "bytes": a.bytes,
                "kind": a.kind.as_str(),
            })).collect::<Vec<_>>(),
            "authority": {
                "memory_mib": self.authority.memory_mib,
                "cpus": self.authority.cpus,
                "hosts": self.authority.hosts,
                "secret_names": self.authority.secret_names,
            },
        })
    }

    /// Parses a manifest from JSON, validating schema fields and digest syntax.
    pub fn from_json(value: &Json) -> Result<Self, PortableError> {
        let obj = value
            .as_object()
            .ok_or_else(|| PortableError::Malformed("manifest must be a JSON object".into()))?;
        let version = obj
            .get("version")
            .and_then(Json::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| PortableError::Malformed("manifest missing numeric version".into()))?;
        if version != MANIFEST_VERSION {
            return Err(PortableError::Malformed(format!(
                "unsupported manifest version {version} (expected {MANIFEST_VERSION})"
            )));
        }
        let source_receipt = obj
            .get("source_receipt")
            .filter(|v| v.is_object())
            .cloned()
            .ok_or_else(|| PortableError::Malformed("manifest missing source_receipt".into()))?;
        let root_image_digest = obj
            .get("root_image_digest")
            .and_then(Json::as_str)
            .filter(|d| is_sha256(d))
            .map(str::to_string)
            .ok_or_else(|| {
                PortableError::Malformed("manifest missing valid root_image_digest".into())
            })?;
        let command = obj
            .get("command")
            .and_then(Json::as_array)
            .and_then(|arr| {
                arr.iter()
                    .map(|item| item.as_str().map(str::to_string))
                    .collect::<Option<Vec<_>>>()
            })
            .filter(|cmd| !cmd.is_empty())
            .ok_or_else(|| PortableError::Malformed("manifest missing non-empty command".into()))?;
        let expected_exit = obj
            .get("expected_exit")
            .filter(|v| v.is_object())
            .cloned()
            .ok_or_else(|| PortableError::Malformed("manifest missing expected_exit".into()))?;
        let failing_event = obj
            .get("failing_event")
            .and_then(Json::as_str)
            .map(str::to_string)
            .ok_or_else(|| PortableError::Malformed("manifest missing failing_event".into()))?;

        let raw_inputs = obj
            .get("inputs")
            .and_then(Json::as_array)
            .ok_or_else(|| PortableError::Malformed("manifest missing inputs array".into()))?;
        let mut inputs = Vec::with_capacity(raw_inputs.len());
        for entry in raw_inputs {
            let path = entry
                .get("path")
                .and_then(Json::as_str)
                .filter(|p| is_seed_path(p))
                .map(str::to_string)
                .ok_or_else(|| {
                    PortableError::Malformed("manifest input has invalid relative path".into())
                })?;
            let sha256 = entry
                .get("sha256")
                .and_then(Json::as_str)
                .filter(|d| is_sha256(d))
                .map(str::to_string)
                .ok_or_else(|| {
                    PortableError::Malformed(format!("manifest input {path} has invalid sha256"))
                })?;
            let bytes = entry.get("bytes").and_then(Json::as_u64).ok_or_else(|| {
                PortableError::Malformed(format!("manifest input {path} missing bytes"))
            })?;
            let kind = entry
                .get("kind")
                .and_then(Json::as_str)
                .and_then(AssetKind::parse)
                .ok_or_else(|| {
                    PortableError::Malformed(format!("manifest input {path} has invalid kind"))
                })?;
            inputs.push(InputAsset {
                path,
                sha256,
                bytes,
                kind,
            });
        }

        let auth = obj
            .get("authority")
            .and_then(Json::as_object)
            .ok_or_else(|| PortableError::Malformed("manifest missing authority".into()))?;
        if auth.contains_key("secret_values") || auth.contains_key("secrets") {
            return Err(PortableError::Malformed(
                "manifest must never carry secret values".into(),
            ));
        }
        let memory_mib = auth
            .get("memory_mib")
            .and_then(Json::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| PortableError::Malformed("authority missing memory_mib".into()))?;
        let cpus = auth
            .get("cpus")
            .and_then(Json::as_u64)
            .and_then(|v| u32::try_from(v).ok())
            .ok_or_else(|| PortableError::Malformed("authority missing cpus".into()))?;
        let hosts = parse_string_array(auth.get("hosts"), "authority.hosts")?;
        let secret_names = parse_string_array(auth.get("secret_names"), "authority.secret_names")?;

        Ok(Self {
            version,
            source_receipt,
            root_image_digest,
            command,
            expected_exit,
            failing_event,
            inputs,
            authority: AuthoritySpec {
                memory_mib,
                cpus,
                hosts,
                secret_names,
            },
        })
    }
}

fn parse_string_array(value: Option<&Json>, field: &str) -> Result<Vec<String>, PortableError> {
    value
        .and_then(Json::as_array)
        .and_then(|arr| {
            arr.iter()
                .map(|v| v.as_str().map(str::to_string))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| PortableError::Malformed(format!("{field} must be a string array")))
}

/// Summary of an exported portable replay bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportedBundle {
    /// Serialized manifest byte count (`manifest.json`).
    pub manifest_bytes: u64,
    /// Total byte count of content-addressed asset files under `assets/`.
    pub asset_bytes: u64,
    /// Total bundle transfer size (`manifest_bytes + asset_bytes`).
    pub transfer_bytes: u64,
    /// The exported manifest.
    pub manifest: PortableManifest,
}

/// Verified and materialized replay ready to execute in a clean workspace.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PreparedReplay {
    /// Verified manifest.
    pub manifest: PortableManifest,
    /// Verified receipt signer identity (Ed25519 + ML-DSA-65 public key).
    pub verified_signer: Verified,
    /// Local root image ready to mount for the replay world.
    pub root_image: RootImage,
    /// Fresh authority resolved on the receiving machine.
    pub authority: ResolvedAuthority,
    /// Count of workspace input files materialized into the clean directory.
    pub materialized_files: usize,
    /// Total verified bundle transfer bytes read during preparation.
    pub transfer_bytes: u64,
}

/// Comparison result between the original failing run and its portable replay.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReplayVerdict {
    /// Replayed exit and failing event matched the reviewed manifest.
    Matched,
    /// Replayed run diverged from the manifest's expected failure.
    Diverged {
        /// Expected exit JSON from the manifest.
        expected_exit: Json,
        /// Observed exit JSON on replay.
        observed_exit: Json,
        /// Expected failing event marker.
        expected_event: String,
        /// Observed event text.
        observed_event: String,
    },
}

/// Explicit failure categories for portable bundle export, verification, and reconstruction.
#[derive(Debug)]
pub enum PortableError {
    /// One or more required assets (input blobs or pinned root image) are missing.
    Incomplete {
        /// Missing asset identifiers (`path` or `root_image:<digest>`).
        missing_assets: Vec<String>,
    },
    /// The source receipt signature or boundary log failed verification.
    ReceiptInvalid(ReceiptError),
    /// An asset's actual SHA-256 digest did not match the manifest.
    DigestMismatch {
        /// Asset path.
        path: String,
        /// Digest declared in the manifest.
        expected: String,
        /// Digest computed from the file on disk.
        actual: String,
    },
    /// Fresh local authority was refused on the receiving machine.
    AuthorityDenied(String),
    /// Manifest or bundle structure is invalid.
    Malformed(String),
    /// Underlying filesystem error.
    Io(std::io::Error),
}

impl PortableError {
    /// Stable machine-readable error code.
    pub fn code(&self) -> &'static str {
        match self {
            PortableError::Incomplete { .. } => "portable_incomplete",
            PortableError::ReceiptInvalid(_) => "portable_receipt_invalid",
            PortableError::DigestMismatch { .. } => "portable_digest_mismatch",
            PortableError::AuthorityDenied(_) => "portable_authority_denied",
            PortableError::Malformed(_) => "portable_malformed",
            PortableError::Io(_) => "portable_io",
        }
    }
}

impl fmt::Display for PortableError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            PortableError::Incomplete { missing_assets } => write!(
                f,
                "portable replay bundle is incomplete; missing assets: {}",
                missing_assets.join(", ")
            ),
            PortableError::ReceiptInvalid(err) => {
                write!(
                    f,
                    "portable replay source receipt failed verification: {err}"
                )
            }
            PortableError::DigestMismatch {
                path,
                expected,
                actual,
            } => write!(
                f,
                "portable asset '{path}' digest mismatch: expected {expected}, got {actual}"
            ),
            PortableError::AuthorityDenied(reason) => {
                write!(f, "fresh replay authority denied: {reason}")
            }
            PortableError::Malformed(reason) => write!(f, "malformed portable manifest: {reason}"),
            PortableError::Io(err) => write!(f, "portable replay I/O error: {err}"),
        }
    }
}

impl std::error::Error for PortableError {}

impl From<std::io::Error> for PortableError {
    fn from(err: std::io::Error) -> Self {
        PortableError::Io(err)
    }
}

/// Computes lowercase hex SHA-256 of `bytes`.
pub fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut out, "{byte:02x}");
    }
    out
}

/// Parameters for [`export_bundle`].
pub struct ExportSpec<'a> {
    /// Verified signed source receipt JSON document.
    pub source_receipt: Json,
    /// Host workspace root containing the declared relative inputs.
    pub workspace_root: &'a Path,
    /// Relative input paths and asset kinds to capture into `assets/<sha256>`.
    pub relative_inputs: &'a [(&'a str, AssetKind)],
    /// Guest command argv to replay.
    pub command: Vec<String>,
    /// Expected failing exit status.
    pub expected_exit: &'a GuestExit,
    /// Expected failing event substring in captured guest output.
    pub failing_event: String,
    /// Declared authority requirements (re-evaluated freshly on the target machine).
    pub authority: AuthoritySpec,
}

/// Exports a verified failing run and its declared relative input paths into a portable bundle
/// directory containing `manifest.json` and content-addressed `assets/<sha256>` blobs.
pub fn export_bundle(
    spec: ExportSpec<'_>,
    bundle_dir: &Path,
) -> Result<ExportedBundle, PortableError> {
    let ExportSpec {
        source_receipt,
        workspace_root,
        relative_inputs,
        command,
        expected_exit,
        failing_event,
        authority,
    } = spec;
    verify(&source_receipt).map_err(PortableError::ReceiptInvalid)?;
    let root_image_digest = source_receipt
        .get("receipt")
        .and_then(|r| r.get("image_digest"))
        .and_then(Json::as_str)
        .filter(|d| is_sha256(d))
        .map(str::to_string)
        .ok_or_else(|| {
            PortableError::Malformed("source receipt missing valid image_digest".into())
        })?;

    let assets_dir = bundle_dir.join("assets");
    fs::create_dir_all(&assets_dir)?;

    let mut inputs = Vec::with_capacity(relative_inputs.len());
    let mut asset_bytes = 0u64;
    let mut written_digests = std::collections::BTreeSet::new();

    for &(rel, kind) in relative_inputs {
        if !is_seed_path(rel) {
            return Err(PortableError::Malformed(format!(
                "invalid relative input path: {rel}"
            )));
        }
        let full = workspace_root.join(rel);
        let data = fs::read(&full)?;
        let digest = sha256_hex(&data);
        let len = u64::try_from(data.len()).unwrap_or(u64::MAX);
        if written_digests.insert(digest.clone()) {
            fs::write(assets_dir.join(&digest), &data)?;
            asset_bytes = asset_bytes.saturating_add(len);
        }
        inputs.push(InputAsset {
            path: rel.to_string(),
            sha256: digest,
            bytes: len,
            kind,
        });
    }

    let manifest = PortableManifest {
        version: MANIFEST_VERSION,
        source_receipt,
        root_image_digest,
        command,
        expected_exit: exit_json(expected_exit),
        failing_event,
        inputs,
        authority,
    };

    let manifest_text = serde_json::to_vec_pretty(&manifest.to_json())
        .map_err(|e| PortableError::Malformed(e.to_string()))?;
    fs::write(bundle_dir.join("manifest.json"), &manifest_text)?;
    let manifest_bytes = u64::try_from(manifest_text.len()).unwrap_or(u64::MAX);
    let transfer_bytes = manifest_bytes.saturating_add(asset_bytes);

    Ok(ExportedBundle {
        manifest_bytes,
        asset_bytes,
        transfer_bytes,
        manifest,
    })
}

/// Verifies a portable bundle (`manifest.json` + `assets/<sha256>`), checks the signed receipt and
/// boundary log, verifies every asset and root image digest (failing with
/// [`PortableError::Incomplete`] if any asset is absent), resolves fresh local authority, and
/// materializes the verified files into `clean_workspace`.
pub fn prepare_replay(
    bundle_dir: &Path,
    clean_workspace: &Path,
    root_resolver: &dyn RootImageResolver,
    authority_resolver: &dyn AuthorityResolver,
) -> Result<PreparedReplay, PortableError> {
    let manifest_path = bundle_dir.join("manifest.json");
    if !manifest_path.is_file() {
        return Err(PortableError::Incomplete {
            missing_assets: vec!["manifest.json".to_string()],
        });
    }
    let manifest_raw = fs::read(&manifest_path)?;
    let manifest_bytes = u64::try_from(manifest_raw.len()).unwrap_or(u64::MAX);
    let manifest_json: Json = serde_json::from_slice(&manifest_raw)
        .map_err(|e| PortableError::Malformed(e.to_string()))?;
    let manifest = PortableManifest::from_json(&manifest_json)?;

    // 1. Verify receipt signature (Ed25519 + ML-DSA-65) and poet-seal boundary log.
    let verified_signer =
        verify(&manifest.source_receipt).map_err(PortableError::ReceiptInvalid)?;
    let receipt_image_digest = manifest
        .source_receipt
        .get("receipt")
        .and_then(|r| r.get("image_digest"))
        .and_then(Json::as_str)
        .unwrap_or_default();
    if receipt_image_digest != manifest.root_image_digest {
        return Err(PortableError::DigestMismatch {
            path: "root_image".into(),
            expected: receipt_image_digest.into(),
            actual: manifest.root_image_digest.clone(),
        });
    }

    // 2. Check all required assets are present before materializing anything.
    let assets_dir = bundle_dir.join("assets");
    let mut missing_assets = Vec::new();
    for asset in &manifest.inputs {
        let blob = assets_dir.join(&asset.sha256);
        if !blob.is_file() {
            missing_assets.push(asset.path.clone());
        }
    }
    let resolved_root = root_resolver
        .resolve(&manifest.root_image_digest)
        .map_err(PortableError::Malformed)?;
    if resolved_root.is_none() {
        missing_assets.push(format!("root_image:{}", manifest.root_image_digest));
    }
    if !missing_assets.is_empty() {
        return Err(PortableError::Incomplete { missing_assets });
    }

    // 3. Verify every asset digest against the manifest.
    let mut verified_blobs = Vec::with_capacity(manifest.inputs.len());
    let mut asset_bytes = 0u64;
    let mut counted_digests = std::collections::BTreeSet::new();
    for asset in &manifest.inputs {
        let blob = assets_dir.join(&asset.sha256);
        let data = fs::read(&blob)?;
        let actual = sha256_hex(&data);
        if actual != asset.sha256 {
            return Err(PortableError::DigestMismatch {
                path: asset.path.clone(),
                expected: asset.sha256.clone(),
                actual,
            });
        }
        if counted_digests.insert(asset.sha256.clone()) {
            asset_bytes = asset_bytes.saturating_add(u64::try_from(data.len()).unwrap_or(u64::MAX));
        }
        verified_blobs.push((asset, data));
    }

    // 4. Resolve fresh local authority on the receiving machine.
    let authority = authority_resolver
        .resolve(&manifest.authority)
        .map_err(PortableError::AuthorityDenied)?;

    // 5. Materialize verified workspace files into the clean workspace.
    fs::create_dir_all(clean_workspace)?;
    let mut materialized_files = 0usize;
    for (asset, data) in verified_blobs {
        if asset.kind == AssetKind::File {
            let dest = clean_workspace.join(&asset.path);
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent)?;
            }
            fs::write(dest, data)?;
            materialized_files += 1;
        }
    }

    Ok(PreparedReplay {
        root_image: RootImage {
            image: resolved_root.expect("checked present above"),
            image_digest: manifest.root_image_digest.clone(),
        },
        manifest,
        verified_signer,
        authority,
        materialized_files,
        transfer_bytes: manifest_bytes.saturating_add(asset_bytes),
    })
}

/// Checks whether a replayed execution reproduced the manifest's expected failure exit and event.
pub fn check_replay_match(
    manifest: &PortableManifest,
    observed_exit: &GuestExit,
    observed_output: &str,
) -> ReplayVerdict {
    let observed_exit_json = exit_json(observed_exit);
    let exit_matches = observed_exit_json == manifest.expected_exit;
    let event_matches = observed_output.contains(&manifest.failing_event);
    if exit_matches && event_matches {
        ReplayVerdict::Matched
    } else {
        ReplayVerdict::Diverged {
            expected_exit: manifest.expected_exit.clone(),
            observed_exit: observed_exit_json,
            expected_event: manifest.failing_event.clone(),
            observed_event: observed_output.to_string(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{receipt_json, ReceiptKey};
    use poet_sandbox::{Changeset, ChecksRecord, CommandRecord, IgnoredCount, Receipt};
    use poet_sandbox_secrets::SecretStore;
    use std::collections::HashMap;
    use std::sync::Mutex;

    #[derive(Default)]
    struct MemoryStore(Mutex<HashMap<String, Vec<u8>>>);

    impl SecretStore for MemoryStore {
        fn read(
            &self,
            account: &str,
        ) -> Result<Option<Vec<u8>>, poet_sandbox_secrets::SecretError> {
            Ok(self.0.lock().unwrap().get(account).cloned())
        }

        fn add(
            &self,
            account: &str,
            value: &[u8],
        ) -> Result<bool, poet_sandbox_secrets::SecretError> {
            let mut map = self.0.lock().unwrap();
            if map.contains_key(account) {
                return Ok(false);
            }
            map.insert(account.to_string(), value.to_vec());
            Ok(true)
        }

        fn write(
            &self,
            account: &str,
            value: &[u8],
        ) -> Result<bool, poet_sandbox_secrets::SecretError> {
            let replaced = self
                .0
                .lock()
                .unwrap()
                .insert(account.to_string(), value.to_vec())
                .is_some();
            Ok(replaced)
        }

        fn delete(&self, account: &str) -> Result<bool, poet_sandbox_secrets::SecretError> {
            Ok(self.0.lock().unwrap().remove(account).is_some())
        }
    }

    struct LocalRoot(Option<PathBuf>);

    impl RootImageResolver for LocalRoot {
        fn resolve(&self, _digest: &str) -> Result<Option<PathBuf>, String> {
            Ok(self.0.clone())
        }
    }

    struct AllowOffline;

    impl AuthorityResolver for AllowOffline {
        fn resolve(&self, spec: &AuthoritySpec) -> Result<ResolvedAuthority, String> {
            if !spec.hosts.is_empty() {
                return Err("offline replay policy denies external hosts".into());
            }
            Ok(ResolvedAuthority {
                rules: EgressRules::default(),
                memory_mib: spec.memory_mib,
                cpus: spec.cpus,
                grant_id: "local-fresh-grant-1".into(),
            })
        }
    }

    fn signed_failing_receipt(image_digest: &str) -> Json {
        let store = MemoryStore::default();
        let key = ReceiptKey::load_or_create(&store, "portable-test").unwrap();
        let receipt = Receipt {
            image_digest: image_digest.to_string(),
            grants: vec![],
            hosts: vec![],
            bindings: vec![],
            decisions: vec![],
            changeset: Changeset::default(),
            checks: ChecksRecord {
                build: "test-build".into(),
                interfaces: vec![],
                mounts: vec![],
            },
            ignored: IgnoredCount::default(),
            ports: vec![],
            sockets: vec![],
            toolchains: vec![],
            seeds: vec![],
            commands: vec![CommandRecord {
                argv: vec!["sh".into(), "-c".into(), "exit 42".into()],
                exit: GuestExit::Code(42),
            }],
            policy: Some("offline".into()),
            applied: vec![],
            discarded: vec![],
            clone_of: None,
        };
        let body = receipt_json(&receipt, &key).unwrap();
        let sig = key.sign(&body).unwrap();
        json!({ "receipt": body, "signature": sig })
    }

    #[test]
    fn exports_verifies_materializes_and_matches_failing_event() {
        let dir = tempfile::tempdir().unwrap();
        let src_ws = dir.path().join("src_ws");
        fs::create_dir_all(src_ws.join("src")).unwrap();
        fs::write(src_ws.join("src/fail.sh"), "echo BOOM_EVENT >&2; exit 42\n").unwrap();

        let digest = "ab".repeat(32);
        let doc = signed_failing_receipt(&digest);
        let bundle = dir.path().join("bundle");

        let exported = export_bundle(
            ExportSpec {
                source_receipt: doc,
                workspace_root: &src_ws,
                relative_inputs: &[("src/fail.sh", AssetKind::File)],
                command: vec!["sh".into(), "/work/src/fail.sh".into()],
                expected_exit: &GuestExit::Code(42),
                failing_event: "BOOM_EVENT".into(),
                authority: AuthoritySpec {
                    memory_mib: 256,
                    cpus: 1,
                    hosts: vec![],
                    secret_names: vec![],
                },
            },
            &bundle,
        )
        .unwrap();
        assert!(exported.transfer_bytes > exported.asset_bytes);

        let clean_ws = dir.path().join("clean_ws");
        let root_img = dir.path().join("local-root.img");
        fs::write(&root_img, b"img").unwrap();
        let prepared = prepare_replay(
            &bundle,
            &clean_ws,
            &LocalRoot(Some(root_img.clone())),
            &AllowOffline,
        )
        .unwrap();
        assert_eq!(prepared.materialized_files, 1);
        assert_eq!(prepared.authority.grant_id, "local-fresh-grant-1");
        assert_eq!(
            fs::read_to_string(clean_ws.join("src/fail.sh")).unwrap(),
            "echo BOOM_EVENT >&2; exit 42\n"
        );
        assert_eq!(
            check_replay_match(&prepared.manifest, &GuestExit::Code(42), "BOOM_EVENT\n"),
            ReplayVerdict::Matched
        );
    }

    #[test]
    fn dropped_asset_or_missing_root_returns_explicit_incomplete() {
        let dir = tempfile::tempdir().unwrap();
        let src_ws = dir.path().join("src_ws");
        fs::create_dir_all(src_ws.join("src")).unwrap();
        fs::write(src_ws.join("src/a.txt"), "alpha").unwrap();

        let digest = "cd".repeat(32);
        let doc = signed_failing_receipt(&digest);
        let bundle = dir.path().join("bundle");
        let exported = export_bundle(
            ExportSpec {
                source_receipt: doc,
                workspace_root: &src_ws,
                relative_inputs: &[("src/a.txt", AssetKind::File)],
                command: vec!["sh".into(), "-c".into(), "exit 1".into()],
                expected_exit: &GuestExit::Code(1),
                failing_event: "ERR".into(),
                authority: AuthoritySpec {
                    memory_mib: 256,
                    cpus: 1,
                    hosts: vec![],
                    secret_names: vec![],
                },
            },
            &bundle,
        )
        .unwrap();

        // Drop the content-addressed blob.
        let blob = bundle
            .join("assets")
            .join(&exported.manifest.inputs[0].sha256);
        fs::remove_file(&blob).unwrap();

        let clean_ws = dir.path().join("clean_ws");
        let err = prepare_replay(
            &bundle,
            &clean_ws,
            &LocalRoot(Some(dir.path().join("root.img"))),
            &AllowOffline,
        )
        .unwrap_err();
        assert_eq!(err.code(), "portable_incomplete");
        assert!(matches!(
            err,
            PortableError::Incomplete { ref missing_assets } if missing_assets == &vec!["src/a.txt".to_string()]
        ));
        assert!(
            !clean_ws.exists(),
            "clean workspace must not be partially populated"
        );

        // Missing root image also fails with Incomplete.
        let bundle2 = dir.path().join("bundle2");
        export_bundle(
            ExportSpec {
                source_receipt: signed_failing_receipt(&digest),
                workspace_root: &src_ws,
                relative_inputs: &[("src/a.txt", AssetKind::File)],
                command: vec!["sh".into(), "-c".into(), "exit 1".into()],
                expected_exit: &GuestExit::Code(1),
                failing_event: "ERR".into(),
                authority: AuthoritySpec {
                    memory_mib: 256,
                    cpus: 1,
                    hosts: vec![],
                    secret_names: vec![],
                },
            },
            &bundle2,
        )
        .unwrap();
        let err2 =
            prepare_replay(&bundle2, &clean_ws, &LocalRoot(None), &AllowOffline).unwrap_err();
        assert_eq!(err2.code(), "portable_incomplete");
    }

    #[test]
    fn tampered_receipt_and_denied_authority_are_refused() {
        let dir = tempfile::tempdir().unwrap();
        let src_ws = dir.path().join("src_ws");
        fs::create_dir_all(&src_ws).unwrap();
        fs::write(src_ws.join("input.txt"), "data").unwrap();
        let digest = "ef".repeat(32);

        // Tamper receipt after export.
        let bundle = dir.path().join("bundle_tamper");
        export_bundle(
            ExportSpec {
                source_receipt: signed_failing_receipt(&digest),
                workspace_root: &src_ws,
                relative_inputs: &[("input.txt", AssetKind::File)],
                command: vec!["sh".into(), "-c".into(), "exit 1".into()],
                expected_exit: &GuestExit::Code(1),
                failing_event: "ERR".into(),
                authority: AuthoritySpec {
                    memory_mib: 256,
                    cpus: 1,
                    hosts: vec![],
                    secret_names: vec![],
                },
            },
            &bundle,
        )
        .unwrap();
        let manifest_path = bundle.join("manifest.json");
        let mut parsed: Json = serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
        parsed["source_receipt"]["receipt"]["policy"] = Json::String("tampered".into());
        fs::write(&manifest_path, serde_json::to_vec(&parsed).unwrap()).unwrap();

        let err = prepare_replay(
            &bundle,
            &dir.path().join("clean1"),
            &LocalRoot(Some(dir.path().join("root.img"))),
            &AllowOffline,
        )
        .unwrap_err();
        assert_eq!(err.code(), "portable_receipt_invalid");

        // Fresh authority denied when manifest requests disallowed external host.
        let bundle_net = dir.path().join("bundle_net");
        export_bundle(
            ExportSpec {
                source_receipt: signed_failing_receipt(&digest),
                workspace_root: &src_ws,
                relative_inputs: &[("input.txt", AssetKind::File)],
                command: vec!["sh".into(), "-c".into(), "exit 1".into()],
                expected_exit: &GuestExit::Code(1),
                failing_event: "ERR".into(),
                authority: AuthoritySpec {
                    memory_mib: 256,
                    cpus: 1,
                    hosts: vec!["example.com".into()],
                    secret_names: vec![],
                },
            },
            &bundle_net,
        )
        .unwrap();
        let err_auth = prepare_replay(
            &bundle_net,
            &dir.path().join("clean2"),
            &LocalRoot(Some(dir.path().join("root.img"))),
            &AllowOffline,
        )
        .unwrap_err();
        assert_eq!(err_auth.code(), "portable_authority_denied");
    }
}
