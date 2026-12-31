//! The command's errors. Each has a stable code, for `--json`, and an exit code: 2 when the request
//! was wrong or refused, 1 when the program could not be started or the machine failed, 130 when
//! interrupted. The sandbox's and the locations' errors carry their own codes, from their own
//! tables, so every code the command can print is listed by `poet-sandbox schema`.

use std::fmt;
#[cfg(test)]
use std::io;

use poet_proc::{Error, NotStarted};
use poet_sandbox::{Error as SandboxError, ErrorCode};
use poet_sandbox_data::DataError;

include!("../../../shared/error_codes.rs");

impl From<poet_sandbox_vm::VmError> for CliError {
    fn from(error: poet_sandbox_vm::VmError) -> CliError {
        match error {
            poet_sandbox_vm::VmError::Sandbox(error) => CliError::Sandbox(error),
            poet_sandbox_vm::VmError::Data(error) => CliError::Data(error),
            poet_sandbox_vm::VmError::Toolchain(error) => CliError::Toolchain(error),
            poet_sandbox_vm::VmError::Receipt(error) => CliError::Receipt(error),
            poet_sandbox_vm::VmError::Secrets(error) => CliError::Secrets(error),
            poet_sandbox_vm::VmError::PolicyExists(path) => CliError::PolicyExists(path),
        }
    }
}

#[derive(Debug)]
pub enum CliError {
    Usage(String),
    /// The supervisor (`poet-proc`) could not start, wait for or stop a program.
    Supervisor(Error),
    /// A run in the VM or the native sandbox failed or was refused. Its code is the sandbox's.
    Sandbox(SandboxError),
    /// A location could not be found or used. Its code is the locations crate's.
    Data(DataError),
    /// A receipt or its key. Its code is the receipt crate's.
    Receipt(poet_sandbox_receipt::Error),
    /// A toolchain pack. Its code is `poet-sandbox-packs`'s.
    Toolchain(poet_sandbox_packs::PackError),
    /// The secret store. Its code is the store's.
    Secrets(poet_sandbox_secrets::SecretError),
    /// `policy init` found the workspace's policy there already. `policy init` is Unix
    /// only, as the VM sandbox is, but its code is in the schema on every system.
    #[cfg_attr(not(unix), allow(dead_code))]
    PolicyExists(std::path::PathBuf),
    /// Coding-agent runner (`poet-sandbox exec`) failure. Its code is `poet-sandbox-hook`'s.
    Hook(poet_sandbox_hook::Error),
}

#[cfg(test)]
fn not_started(kind: io::ErrorKind) -> CliError {
    CliError::Supervisor(Error::not_started(io::Error::from(kind)))
}

error_codes! {
    CliError wrapping (CliError::Sandbox(_) | CliError::Data(_) | CliError::Receipt(_) | CliError::Toolchain(_) | CliError::Secrets(_) | CliError::Hook(_));
    CliError::Usage(_) | CliError::Supervisor(Error::NoProgram) => "usage", CliError::Usage("x".into());
    CliError::Supervisor(Error::NotStarted { reason: NotStarted::NotFound, .. }) => "program_not_found", not_started(io::ErrorKind::NotFound);
    CliError::Supervisor(Error::NotStarted { reason: NotStarted::NotAllowed, .. }) => "program_not_allowed", not_started(io::ErrorKind::PermissionDenied);
    CliError::Supervisor(Error::NotStarted { reason: NotStarted::Other, .. }) => "program_not_started", not_started(io::ErrorKind::OutOfMemory);
    CliError::Supervisor(Error::Interrupted) => "interrupted", CliError::Supervisor(Error::Interrupted);
    CliError::Supervisor(Error::Machine(_)) => "machine", CliError::Supervisor(Error::Machine(io::Error::other("x")));
    CliError::PolicyExists(_) => "policy_exists", CliError::PolicyExists(std::path::PathBuf::from("/policy.toml"));
}

/// Every code the command can print: its own table's, then the sandbox's and the location's.
pub fn all_codes() -> Vec<&'static str> {
    let mut codes: Vec<&'static str> = CODES.to_vec();
    codes.extend(ErrorCode::ALL.iter().map(|code| code.as_str()));
    codes.extend(["no_workspace", "data"]);
    codes.extend(poet_sandbox_receipt::Error::CODES);
    codes.extend(poet_sandbox_secrets::SecretError::CODES);
    codes.extend(poet_sandbox_packs::PackError::CODES);
    codes.extend(poet_sandbox_hook::Error::CODES);
    // The sandbox's `interrupted` is the same outcome as the command's, so it is listed once.
    let mut unique: Vec<&'static str> = Vec::with_capacity(codes.len());
    for code in codes {
        if !unique.contains(&code) {
            unique.push(code);
        }
    }
    unique
}

impl CliError {
    /// The error's identity, as `--json` reports it. Scripts match it; it does not change.
    pub fn code(&self) -> &'static str {
        match self {
            CliError::Sandbox(error) => error.code().as_str(),
            CliError::Data(error) => error.code(),
            CliError::Receipt(error) => error.code(),
            CliError::Toolchain(error) => error.code(),
            CliError::Secrets(error) => error.code(),
            CliError::Hook(error) => error.code(),
            _ => self.row_code().expect("every table variant has a row"),
        }
    }

    /// The exit code: 0 is never an error's.
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_) | Self::Supervisor(Error::NoProgram) | Self::PolicyExists(_) => 2,
            Self::Supervisor(Error::NotStarted { .. } | Error::Machine(_)) => 1,
            // Interrupted (Ctrl-C or SIGTERM), as every product's command reports it: also while a
            // disk image is being written.
            Self::Supervisor(Error::Interrupted)
            | Self::Sandbox(SandboxError::Interrupted)
            | Self::Toolchain(poet_sandbox_packs::PackError::Interrupted) => 130,
            Self::Sandbox(error) => match error {
                SandboxError::PolicyInvalid(_)
                | SandboxError::SecretMissing { .. }
                | SandboxError::SandboxUnsupported { .. }
                | SandboxError::GrantEntryUnsupported { .. }
                | SandboxError::WorkspaceChanged { .. }
                | SandboxError::ChangeMoved { .. }
                | SandboxError::KeptCopyBusy { .. }
                | SandboxError::KeptCopyUnknown { .. }
                | SandboxError::NotARepository
                | SandboxError::BranchExists { .. }
                | SandboxError::BranchInvalid { .. }
                | SandboxError::TierUnsupported { .. }
                | SandboxError::ForkUnknown { .. }
                | SandboxError::ForkStale { .. }
                | SandboxError::ForkBudgetExceeded { .. }
                | SandboxError::WorkspaceTooLarge { .. }
                | SandboxError::SeedNotFound { .. }
                | SandboxError::SeedPathShown { .. }
                | SandboxError::SeedSourceMissing { .. }
                | SandboxError::CheckpointInvalid { .. }
                | SandboxError::CheckpointUnknown { .. } => 2,
                // A seed's image that no longer has its digest is a store that changed under it.
                _ => 1,
            },
            Self::Data(DataError::NoWorkspace { .. }) => 2,
            Self::Data(_) => 1,
            // A receipt that does not verify is exit 3, poet-sandbox's own code: its signature, or
            // its boundary log.
            Self::Receipt(
                poet_sandbox_receipt::Error::Invalid(_)
                | poet_sandbox_receipt::Error::LogMalformed(_)
                | poet_sandbox_receipt::Error::LogSeal(_)
                | poet_sandbox_receipt::Error::LogBroken { .. }
                | poet_sandbox_receipt::Error::LogHead,
            ) => 3,
            Self::Receipt(poet_sandbox_receipt::Error::Malformed(_)) => 2,
            Self::Receipt(poet_sandbox_receipt::Error::Key(_)) => 1,
            // A system with no store cannot do what was asked; a store that refused failed.
            Self::Receipt(poet_sandbox_receipt::Error::Store(error)) | Self::Secrets(error) => {
                match error {
                    poet_sandbox_secrets::SecretError::Unsupported { .. } => 2,
                    poet_sandbox_secrets::SecretError::Failed { .. } => 1,
                }
            }
            // A pack that cannot be named, a lock that is not valid, and a pack that cannot be built
            // for want of an install world are requests that cannot be met; the others are failures
            // of the install world, the disk or a pack.
            Self::Toolchain(
                poet_sandbox_packs::PackError::Unknown { .. }
                | poet_sandbox_packs::PackError::LockInvalid { .. }
                | poet_sandbox_packs::PackError::NotLocked { .. }
                | poet_sandbox_packs::PackError::NoInstallWorld { .. },
            ) => 2,
            Self::Toolchain(_) => 1,
            Self::Hook(error) => match error {
                poet_sandbox_hook::Error::Usage(_)
                | poet_sandbox_hook::Error::ConfigInvalid { .. }
                | poet_sandbox_hook::Error::HookInputInvalid(_)
                | poet_sandbox_hook::Error::NotARepository { .. }
                | poet_sandbox_hook::Error::NoWorkspace { .. }
                | poet_sandbox_hook::Error::NoPolicy { .. } => 2,
                poet_sandbox_hook::Error::PoetSandboxUnavailable(_)
                | poet_sandbox_hook::Error::SandboxFailed { .. }
                | poet_sandbox_hook::Error::Io { .. } => {
                    poet_sandbox_hook::EXIT_SANDBOX_FAILED as u8
                }
            },
        }
    }
}

impl From<poet_sandbox_receipt::Error> for CliError {
    fn from(error: poet_sandbox_receipt::Error) -> CliError {
        match error {
            poet_sandbox_receipt::Error::Store(error) => CliError::Secrets(error),
            other => CliError::Receipt(other),
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(detail) => write!(f, "{detail}"),
            Self::Supervisor(Error::NoProgram) => write!(f, "no program given; write it after --"),
            Self::Supervisor(
                error @ Error::NotStarted {
                    reason: NotStarted::NotFound,
                    ..
                },
            ) => {
                write!(f, "{error}; check its name, or give its path")
            }
            Self::Supervisor(error) => write!(f, "{error}"),
            Self::Sandbox(error @ SandboxError::PolicyInvalid(_)) => write!(
                f,
                "{error}; check the policy with `poet-sandbox policy path` or inspect the schema with `poet-sandbox schema`"
            ),
            Self::Sandbox(error @ SandboxError::SecretMissing { name }) => write!(
                f,
                "{error}; store it with `poet-sandbox secret set {name}`"
            ),
            Self::Sandbox(error @ SandboxError::SandboxUnavailable { .. }) => write!(
                f,
                "{error}; check local prerequisites with `poet-sandbox ready vm --dir .`"
            ),
            Self::Sandbox(error @ SandboxError::KeptCopyUnknown { .. }) => write!(
                f,
                "{error}; list kept copies with `poet-sandbox kept list`"
            ),
            Self::Sandbox(error @ SandboxError::WorkspaceTooLarge { .. }) => write!(
                f,
                "{error}. List unused paths in `skip` in the policy or set `skip_ignored = true` if ignored inputs are unnecessary"
            ),
            Self::Sandbox(error @ SandboxError::SeedNotFound { .. }) => write!(
                f,
                "{error}; `poet-sandbox seed list` shows the workspace's seeds, and `poet-sandbox seed make` makes one"
            ),
            Self::Sandbox(error @ SandboxError::SeedChanged { .. }) => write!(
                f,
                "{error}; delete it with `poet-sandbox seed delete` and make it again"
            ),
            Self::Sandbox(error @ SandboxError::SeedPathShown { .. }) => write!(
                f,
                "{error}; give the seed at a path the project has nothing at, or list the path in `skip` in the policy"
            ),
            Self::Sandbox(error @ SandboxError::CheckpointUnknown { .. }) => write!(
                f,
                "{error}; `poet-sandbox session checkpoints` lists saved checkpoints"
            ),
            Self::Sandbox(error) => write!(f, "{error}"),
            Self::Data(DataError::NoWorkspace { dir }) => write!(
                f,
                "{} is not inside a workspace; pass --init, or run `poet-workspace init` in the project's directory",
                dir.display()
            ),
            Self::Data(error) => write!(f, "{error}"),
            Self::Receipt(error) => write!(f, "{error}"),
            Self::Secrets(error @ poet_sandbox_secrets::SecretError::Failed { .. }) => write!(
                f,
                "{error}; unlock the keychain, or allow poet-sandbox's access when the system asks"
            ),
            Self::Secrets(error) => write!(f, "{error}"),
            Self::PolicyExists(path) => write!(
                f,
                "the workspace has a policy already, {}; edit it, or remove it first",
                path.display()
            ),
            Self::Toolchain(error @ poet_sandbox_packs::PackError::Unknown { .. }) => write!(
                f,
                "{error}; name it KIND@VERSION, with rust, node, go or python at an exact version, or the userland at its dated version"
            ),
            Self::Toolchain(error @ poet_sandbox_packs::PackError::LockInvalid { .. }) => write!(
                f,
                "{error}; remove the file, and the next run locks each pack again"
            ),
            Self::Toolchain(error @ poet_sandbox_packs::PackError::Mismatch { .. }) => write!(
                f,
                "{error}; remove the folder named, or the pack's row in the lock, to build the pack again"
            ),
            Self::Toolchain(error) => write!(f, "{error}"),
            Self::Hook(error) => write!(f, "{error}"),
        }
    }
}

impl From<Error> for CliError {
    fn from(error: Error) -> Self {
        Self::Supervisor(error)
    }
}

impl From<SandboxError> for CliError {
    fn from(error: SandboxError) -> Self {
        Self::Sandbox(error)
    }
}

impl From<poet_sandbox_packs::PackError> for CliError {
    fn from(error: poet_sandbox_packs::PackError) -> Self {
        Self::Toolchain(error)
    }
}

impl From<DataError> for CliError {
    fn from(error: DataError) -> Self {
        Self::Data(error)
    }
}

impl From<poet_sandbox_hook::Error> for CliError {
    fn from(error: poet_sandbox_hook::Error) -> Self {
        Self::Hook(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_example_returns_its_row_code() {
        for (error, code) in examples() {
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn the_listed_codes_are_unique_lower_snake_case_and_are_the_rows() {
        let codes = all_codes();
        let mut sorted = codes.clone();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), codes.len(), "a code appears twice");
        assert_eq!(examples().len(), CODES.len());
        for code in codes {
            assert!(
                !code.is_empty() && code.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{code}"
            );
        }
    }

    #[test]
    fn each_error_has_the_exit_code_of_its_kind() {
        assert_eq!(CliError::Usage("x".into()).exit_code(), 2);
        assert_eq!(not_started(io::ErrorKind::NotFound).exit_code(), 1);
        assert_eq!(
            CliError::Supervisor(Error::Machine(io::Error::other("x"))).exit_code(),
            1
        );
        assert_eq!(CliError::Supervisor(Error::Interrupted).exit_code(), 130);
        assert_eq!(
            CliError::Sandbox(SandboxError::Interrupted).exit_code(),
            130
        );
        assert_eq!(
            CliError::Toolchain(poet_sandbox_packs::PackError::Interrupted).exit_code(),
            130
        );
        assert_eq!(
            CliError::Sandbox(SandboxError::SecretMissing { name: "T".into() }).exit_code(),
            2
        );
        assert_eq!(
            CliError::Sandbox(SandboxError::GuestLost(io::Error::other("x"))).exit_code(),
            1
        );
    }

    /// A seed that is not there, at a path the guest is shown, or of a folder the copy does not
    /// have is a request that cannot be met; an image that lost its digest is a failure.
    #[test]
    fn each_seed_error_has_the_exit_code_of_its_kind() {
        for (code, exit) in [
            (ErrorCode::SeedNotFound, 2),
            (ErrorCode::SeedPathShown, 2),
            (ErrorCode::SeedSourceMissing, 2),
            (ErrorCode::SeedChanged, 1),
        ] {
            let error = CliError::Sandbox(code.example());
            assert_eq!(error.exit_code(), exit, "{}", code.as_str());
            assert_eq!(error.code(), code.as_str());
        }
    }

    #[test]
    fn a_folder_too_large_is_refused_and_the_command_names_the_policys_skip() {
        let error = CliError::Sandbox(ErrorCode::WorkspaceTooLarge.example());
        assert_eq!(error.exit_code(), 2);
        assert_eq!(error.code(), "workspace_too_large");
        assert!(error.to_string().contains("`skip` in the policy"));
        assert!(error.to_string().contains("skip_ignored = true"));
        // The library's own words name no flag or setting.
        assert!(!ErrorCode::WorkspaceTooLarge
            .example()
            .to_string()
            .contains("skip"));
    }

    #[test]
    fn the_wrapped_errors_carry_the_codes_of_their_own_tables() {
        assert_eq!(
            CliError::Sandbox(SandboxError::SecretMissing { name: "T".into() }).code(),
            "secret_missing"
        );
        assert_eq!(
            CliError::Data(DataError::NoWorkspace { dir: "/x".into() }).code(),
            "no_workspace"
        );
    }

    #[test]
    fn the_command_adds_what_to_do_next() {
        let message = not_started(io::ErrorKind::NotFound).to_string();
        assert!(
            message.ends_with("check its name, or give its path"),
            "{message}"
        );
        let message = CliError::Data(DataError::NoWorkspace { dir: "/x".into() }).to_string();
        assert!(message.contains("poet-workspace init"), "{message}");
        let policy = CliError::Sandbox(SandboxError::PolicyInvalid(
            poet_sandbox::PolicyProblem::Syntax("bad toml".into()),
        ))
        .to_string();
        assert!(policy.contains("poet-sandbox policy path"), "{policy}");
        assert!(policy.contains("poet-sandbox schema"), "{policy}");
        let secret = CliError::Sandbox(SandboxError::SecretMissing {
            name: "GIT_TOKEN".into(),
        })
        .to_string();
        assert!(
            secret.contains("poet-sandbox secret set GIT_TOKEN"),
            "{secret}"
        );
        let unavail = CliError::Sandbox(SandboxError::SandboxUnavailable {
            missing: "runner missing".into(),
            source: io::Error::other("missing"),
        })
        .to_string();
        assert!(
            unavail.contains("poet-sandbox ready vm --dir ."),
            "{unavail}"
        );
    }
}
