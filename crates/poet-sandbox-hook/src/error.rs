//! Stable domain errors and exit code constants for `poet-sandbox-hook`.

use crate::config::CONFIG_FILE;

/// Exit code when the sandbox runner failed around the command (no repository, no policy,
/// poet-sandbox unavailable or sandbox failure).
pub const EXIT_SANDBOX_FAILED: i32 = 125;
/// Exit code when the command could not be started inside the guest.
pub const EXIT_NOT_STARTED: i32 = 126;
/// Exit code when the command reached its time limit or was interrupted.
pub const EXIT_TIMED_OUT: i32 = 124;

/// A stable domain error identified by [`Error::code`], never by its display text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Invalid CLI arguments or request parameters.
    Usage(String),
    /// The hook configuration or settings file could not be read or parsed.
    ConfigInvalid {
        /// Path to the file.
        path: String,
        /// Why it is invalid.
        detail: String,
    },
    /// The PreToolUse hook's stdin JSON is malformed.
    HookInputInvalid(String),
    /// The working directory is not inside a Git repository.
    NotARepository {
        /// The folder checked.
        dir: String,
    },
    /// The repository has no workspace (only returned when zero-config mode is disabled).
    NoWorkspace {
        /// The repository root.
        root: String,
    },
    /// The workspace has no poet-sandbox policy (only returned when zero-config mode is disabled).
    NoPolicy {
        /// Expected policy file path.
        path: String,
    },
    /// The `poet-sandbox` binary was not found or could not be spawned.
    PoetSandboxUnavailable(String),
    /// `poet-sandbox` reported a failure or produced unexpected output.
    SandboxFailed {
        /// Sandbox error code, when present.
        code: Option<String>,
        /// Human-readable detail.
        detail: String,
    },
    /// A local file operation failed.
    Io {
        /// Path involved.
        path: String,
        /// Human-readable detail.
        detail: String,
    },
}

impl Error {
    /// All stable error codes this crate can return.
    pub const CODES: &'static [&'static str] = &[
        "usage",
        "config_invalid",
        "hook_input_invalid",
        "not_a_repository",
        "no_workspace",
        "no_policy",
        "poet_sandbox_unavailable",
        "sandbox_failed",
        "io",
    ];

    /// Constant error code matched by scripts and schemas.
    pub fn code(&self) -> &'static str {
        match self {
            Error::Usage(_) => "usage",
            Error::ConfigInvalid { .. } => "config_invalid",
            Error::HookInputInvalid(_) => "hook_input_invalid",
            Error::NotARepository { .. } => "not_a_repository",
            Error::NoWorkspace { .. } => "no_workspace",
            Error::NoPolicy { .. } => "no_policy",
            Error::PoetSandboxUnavailable(_) => "poet_sandbox_unavailable",
            Error::SandboxFailed { .. } => "sandbox_failed",
            Error::Io { .. } => "io",
        }
    }

    /// One representative value per variant; keeps the schema's error enum exhaustive.
    pub fn examples() -> Vec<Error> {
        let rows = vec![
            Error::Usage("missing --".into()),
            Error::ConfigInvalid {
                path: CONFIG_FILE.into(),
                detail: "unknown key `x`".into(),
            },
            Error::HookInputInvalid("not JSON".into()),
            Error::NotARepository { dir: "/tmp".into() },
            Error::NoWorkspace {
                root: "/tmp/p".into(),
            },
            Error::NoPolicy {
                path: "~/.chrysopoet/workspaces/w/poet-sandbox/policy.toml".into(),
            },
            Error::PoetSandboxUnavailable("not on the PATH".into()),
            Error::SandboxFailed {
                code: Some("runner_refused".into()),
                detail: "the runner refused".into(),
            },
            Error::Io {
                path: "/x".into(),
                detail: "denied".into(),
            },
        ];
        for row in &rows {
            match row {
                Error::Usage(_)
                | Error::ConfigInvalid { .. }
                | Error::HookInputInvalid(_)
                | Error::NotARepository { .. }
                | Error::NoWorkspace { .. }
                | Error::NoPolicy { .. }
                | Error::PoetSandboxUnavailable(_)
                | Error::SandboxFailed { .. }
                | Error::Io { .. } => {}
            }
        }
        rows
    }
}

impl std::fmt::Display for Error {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Error::Usage(m) => write!(f, "{m}"),
            Error::ConfigInvalid { path, detail } => write!(f, "{path}: {detail}"),
            Error::HookInputInvalid(d) => write!(f, "the hook's input is not valid: {d}"),
            Error::NotARepository { dir } => write!(f, "{dir} is not in a git repository"),
            Error::NoWorkspace { root } => write!(f, "{root} is not in a workspace"),
            Error::NoPolicy { path } => {
                write!(f, "the workspace has no poet-sandbox policy at {path}")
            }
            Error::PoetSandboxUnavailable(d) => write!(f, "poet-sandbox cannot be started: {d}"),
            Error::SandboxFailed {
                code: Some(c),
                detail,
            } => write!(f, "the sandbox failed ({c}): {detail}"),
            Error::SandboxFailed { code: None, detail } => {
                write!(f, "the sandbox failed: {detail}")
            }
            Error::Io { path, detail } => write!(f, "{path}: {detail}"),
        }
    }
}

impl std::error::Error for Error {}
