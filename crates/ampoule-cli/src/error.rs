//! The command's errors. Each has a stable code, for `--json`, and an exit code: 2 when the request
//! was wrong or refused, 1 when the program could not be started or the machine failed, 130 when
//! interrupted. The sandbox's and the locations' errors carry their own codes, from their own
//! tables, so every code the command can print is listed by `ampoule schema`.

use std::fmt;
#[cfg(test)]
use std::io;

use ampoule_data::DataError;
use ampoule_sandbox::{Error as SandboxError, ErrorCode};
use sequester::{Error, NotStarted};

/// The table of error codes of the command's own variants: one row per outcome a caller can match.
/// It generates `row_code()`, the list `CODES`, and the examples the tests use. Its match lists every
/// variant that is not wrapped, so a new one without a row does not compile.
macro_rules! error_codes {
    ($( $($pat:pat_param)|+ => $code:literal, $example:expr; )*) => {
        impl From<ampoule_vm::VmError> for CliError {
    fn from(error: ampoule_vm::VmError) -> CliError {
        match error {
            ampoule_vm::VmError::Sandbox(error) => CliError::Sandbox(error),
            ampoule_vm::VmError::Data(error) => CliError::Data(error),
            ampoule_vm::VmError::Toolchain(error) => CliError::Toolchain(error),
            ampoule_vm::VmError::Receipt(error) => CliError::Receipt(error),
            ampoule_vm::VmError::Secrets(error) => CliError::Secrets(error),
            ampoule_vm::VmError::PolicyExists(path) => CliError::PolicyExists(path),
        }
    }
}

impl CliError {
            /// The code of a variant of this command's own table.
            fn row_code(&self) -> Option<&'static str> {
                match self {
                    $( $($pat)|+ => Some($code), )*
                    CliError::Sandbox(_) | CliError::Data(_) | CliError::Receipt(_) | CliError::Toolchain(_) | CliError::Secrets(_) => None,
                }
            }
        }

        /// The codes of this command's own table. `ampoule schema` lists them with the sandbox's.
        pub const CODES: &[&str] = &[$($code),*];

        #[cfg(test)]
        fn examples() -> Vec<(CliError, &'static str)> {
            vec![$( ($example, $code) ),*]
        }
    };
}

#[derive(Debug)]
pub enum CliError {
    Usage(String),
    /// The supervisor (sequester) could not start, wait for or stop a program.
    Supervisor(Error),
    /// A run in the VM or the native sandbox failed or was refused. Its code is the sandbox's.
    Sandbox(SandboxError),
    /// A location could not be found or used. Its code is the locations crate's.
    Data(DataError),
    /// A receipt or its key. Its code is the receipt crate's.
    Receipt(ampoule_receipt::Error),
    /// A toolchain pack. Its code is `ampoule-potion`'s.
    Toolchain(ampoule_potion::PackError),
    /// The secret store. Its code is the store's.
    Secrets(ampoule_secrets::SecretError),
    /// `policy init` found the workspace's policy there already. `policy init` is Unix
    /// only, as the VM sandbox is, but its code is in the schema on every system.
    #[cfg_attr(not(unix), allow(dead_code))]
    PolicyExists(std::path::PathBuf),
}

#[cfg(test)]
fn not_started(kind: io::ErrorKind) -> CliError {
    CliError::Supervisor(Error::not_started(io::Error::from(kind)))
}

error_codes! {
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
    codes.extend(ampoule_receipt::Error::CODES);
    codes.extend(ampoule_secrets::SecretError::CODES);
    codes.extend(ampoule_potion::PackError::CODES);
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
            | Self::Toolchain(ampoule_potion::PackError::Interrupted) => 130,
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
                | SandboxError::SeedSourceMissing { .. } => 2,
                // A seed's image that no longer has its digest is a store that changed under it.
                _ => 1,
            },
            Self::Data(DataError::NoWorkspace { .. }) => 2,
            Self::Data(_) => 1,
            // A receipt that does not verify is exit 3, ampoule's own code: its signature, or its
            // boundary log.
            Self::Receipt(
                ampoule_receipt::Error::Invalid(_)
                | ampoule_receipt::Error::LogMalformed(_)
                | ampoule_receipt::Error::LogSeal(_)
                | ampoule_receipt::Error::LogBroken { .. }
                | ampoule_receipt::Error::LogHead,
            ) => 3,
            Self::Receipt(ampoule_receipt::Error::Malformed(_)) => 2,
            Self::Receipt(ampoule_receipt::Error::Key(_)) => 1,
            // A system with no store cannot do what was asked; a store that refused failed.
            Self::Receipt(ampoule_receipt::Error::Store(error)) | Self::Secrets(error) => {
                match error {
                    ampoule_secrets::SecretError::Unsupported { .. } => 2,
                    ampoule_secrets::SecretError::Failed { .. } => 1,
                }
            }
            // A pack that cannot be named, a lock that is not valid, and a pack that cannot be built
            // for want of an install world are requests that cannot be met; the others are failures
            // of the install world, the disk or a pack.
            Self::Toolchain(
                ampoule_potion::PackError::Unknown { .. }
                | ampoule_potion::PackError::LockInvalid { .. }
                | ampoule_potion::PackError::NoInstallWorld { .. },
            ) => 2,
            Self::Toolchain(_) => 1,
        }
    }
}

impl From<ampoule_receipt::Error> for CliError {
    fn from(error: ampoule_receipt::Error) -> CliError {
        match error {
            ampoule_receipt::Error::Store(error) => CliError::Secrets(error),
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
            Self::Sandbox(error @ SandboxError::WorkspaceTooLarge { .. }) => write!(
                f,
                "{error}; list what the commands do not need in `skip` in the policy"
            ),
            Self::Sandbox(error @ SandboxError::SeedNotFound { .. }) => write!(
                f,
                "{error}; `ampoule seed list` shows the workspace's seeds, and `ampoule seed make` makes one"
            ),
            Self::Sandbox(error @ SandboxError::SeedChanged { .. }) => write!(
                f,
                "{error}; delete it with `ampoule seed delete` and make it again"
            ),
            Self::Sandbox(error @ SandboxError::SeedPathShown { .. }) => write!(
                f,
                "{error}; give the seed at a path the project has nothing at, or list the path in `skip` in the policy"
            ),
            Self::Sandbox(error) => write!(f, "{error}"),
            Self::Data(DataError::NoWorkspace { dir }) => write!(
                f,
                "{} is not inside a workspace; pass --init, or run `workroom init` in the project's directory",
                dir.display()
            ),
            Self::Data(error) => write!(f, "{error}"),
            Self::Receipt(error) => write!(f, "{error}"),
            Self::Secrets(error @ ampoule_secrets::SecretError::Failed { .. }) => write!(
                f,
                "{error}; unlock the keychain, or allow ampoule's access when the system asks"
            ),
            Self::Secrets(error) => write!(f, "{error}"),
            Self::PolicyExists(path) => write!(
                f,
                "the workspace has a policy already, {}; edit it, or remove it first",
                path.display()
            ),
            Self::Toolchain(error @ ampoule_potion::PackError::Unknown { .. }) => write!(
                f,
                "{error}; name it KIND@VERSION, with rust, node, go or python at an exact version, or the userland at its dated version"
            ),
            Self::Toolchain(error @ ampoule_potion::PackError::LockInvalid { .. }) => write!(
                f,
                "{error}; remove the file, and the next run locks each pack again"
            ),
            Self::Toolchain(error @ ampoule_potion::PackError::Mismatch { .. }) => write!(
                f,
                "{error}; remove the folder named, or the pack's row in the lock, to build the pack again"
            ),
            Self::Toolchain(error) => write!(f, "{error}"),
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

impl From<ampoule_potion::PackError> for CliError {
    fn from(error: ampoule_potion::PackError) -> Self {
        Self::Toolchain(error)
    }
}

impl From<DataError> for CliError {
    fn from(error: DataError) -> Self {
        Self::Data(error)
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
            CliError::Toolchain(ampoule_potion::PackError::Interrupted).exit_code(),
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
        assert!(message.contains("workroom init"), "{message}");
    }
}
