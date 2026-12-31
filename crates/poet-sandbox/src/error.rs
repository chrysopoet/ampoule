//! The errors of the sandbox. Each outcome a caller acts on has its own case and its own code.

use std::fmt;
use std::io;
use std::path::PathBuf;

/// Declares every error code once: its case in [`ErrorCode`], the text a caller matches, and an
/// example error. The list, the text and the examples all come from these rows, and
/// [`Error::code`] matches every case, so an error without a row does not compile.
macro_rules! codes {
    ($($case:ident => $text:literal, $example:expr;)+) => {
        /// What kind of error it is, as a caller matches it. The text of [`ErrorCode::as_str`] is
        /// stable and is what `poet-sandbox schema` lists; the wording of a message is not.
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        pub enum ErrorCode { $(#[doc = $text] $case,)+ }

        impl ErrorCode {
            /// Every code, in the order of the table.
            pub const ALL: &'static [ErrorCode] = &[$(ErrorCode::$case,)+];

            /// The stable text of the code.
            pub fn as_str(self) -> &'static str {
                match self { $(ErrorCode::$case => $text,)+ }
            }

            /// An error that carries this code, for tests and for documents.
            pub fn example(self) -> Error {
                match self { $(ErrorCode::$case => $example,)+ }
            }
        }
    };
}

codes! {
    WorkspaceCloneFailed => "workspace_clone_failed", Error::WorkspaceCloneFailed(io::Error::other("example"));
    WorkspaceChanged => "workspace_changed", Error::WorkspaceChanged { path: PathBuf::from("src/main.rs") };
    WorkspaceFailed => "workspace_failed", Error::WorkspaceFailed(io::Error::other("example"));
    PolicyInvalid => "policy_invalid", Error::PolicyInvalid(PolicyProblem::GuestPath("rel".to_string()));
    SandboxUnsupported => "sandbox_unsupported", Error::SandboxUnsupported { reason: "no sandbox on this system yet" };
    SandboxUnavailable => "sandbox_unavailable", Error::SandboxUnavailable { missing: "the runner".to_string(), source: io::Error::other("example") };
    StartCheckFailed => "start_check_failed", Error::StartCheckFailed(StartCheckFailure::NetworkInterface("eth0".to_string()));
    GuestLost => "guest_lost", Error::GuestLost(io::Error::other("example"));
    RunnerRefused => "runner_refused", Error::RunnerRefused { code: 2, output: "unknown argument --overlay".to_string() };
    RunnerMismatch => "runner_mismatch", Error::RunnerMismatch { sent: 2, found: 1 };
    EgressFailed => "egress_failed", Error::EgressFailed(io::Error::other("example"));
    SecretMissing => "secret_missing", Error::SecretMissing { name: "TOKEN".into() };
    GrantImageFailed => "grant_image_failed", Error::GrantImageFailed(io::Error::other("example"));
    Interrupted => "interrupted", Error::Interrupted;
    GrantEntryUnsupported => "grant_entry_unsupported", Error::GrantEntryUnsupported { grant: "/vendor".to_string(), entry: PathBuf::from("a\u{fffd}b") };
    SocketPathTooLong => "socket_path_too_long", Error::SocketPathTooLong { path: PathBuf::from("/a/long/path/server.sock"), limit: 103 };
    ChangeMoved => "change_moved", Error::ChangeMoved { path: PathBuf::from("src/main.rs") };
    KeptCopyBusy => "kept_copy_busy", Error::KeptCopyBusy { id: "0123456789abcdef0123456789abcdef".to_string() };
    KeptCopyUnknown => "kept_copy_unknown", Error::KeptCopyUnknown { id: "0123456789abcdef0123456789abcdef".to_string() };
    NotARepository => "not_a_repository", Error::NotARepository;
    GitUnavailable => "git_unavailable", Error::GitUnavailable(io::Error::other("example"));
    BranchExists => "branch_exists", Error::BranchExists { name: "feature".to_string() };
    BranchInvalid => "branch_invalid", Error::BranchInvalid { name: "a..b".to_string() };
    TierUnsupported => "tier_unsupported", Error::TierUnsupported { tier: "belljar", feature: TierFeature::Clones };
    ForkUnknown => "fork_unknown", Error::ForkUnknown { fork: 3 };
    ForkStale => "fork_stale", Error::ForkStale { digest: "c".repeat(64) };
    ForkBudgetExceeded => "fork_budget_exceeded", Error::ForkBudgetExceeded { resource: ForkResource::Memory, limit: 1 << 30, wanted: (1 << 30) + (20 << 20) };
    WorkspaceTooLarge => "workspace_too_large", Error::WorkspaceTooLarge { shown: 17 << 30, limit: 16 << 30, largest: vec![(PathBuf::from("repos"), 12 << 30)] };
    SeedNotFound => "seed_not_found", Error::SeedNotFound { digest: "a".repeat(64) };
    SeedChanged => "seed_changed", Error::SeedChanged { digest: "a".repeat(64), found: "b".repeat(64) };
    SeedPathShown => "seed_path_shown", Error::SeedPathShown { path: "src".to_string() };
    SeedSourceMissing => "seed_source_missing", Error::SeedSourceMissing { path: "target".to_string() };
    CheckpointInvalid => "checkpoint_invalid", Error::CheckpointInvalid { name: "../bad".to_string() };
    CheckpointUnknown => "checkpoint_unknown", Error::CheckpointUnknown { name: "before-edit".to_string() };
}

/// What a sandbox session's fork budget bounds ([`crate::ForkBudget`], ADR t5dg).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ForkResource {
    /// The count of forks.
    Forks,
    /// The bytes of memory the forks hold.
    Memory,
    /// The processors the forks run on.
    Processors,
}

impl ForkResource {
    /// The resource's stable name, as a caller or a log reads it.
    pub fn as_str(self) -> &'static str {
        match self {
            ForkResource::Forks => "forks",
            ForkResource::Memory => "memory",
            ForkResource::Processors => "processors",
        }
    }
}

/// What a machine's tier cannot give a world or a command (ADR nbn5). A caller decides on it as
/// data: another tier gives it, or the world goes without it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TierFeature {
    /// A system call the tier does not answer, by its Linux number.
    SystemCall(u64),
    /// Keeping a world for clones requires siblings to park in guest waits or sleeps.
    Clones,
}

impl TierFeature {
    /// The feature's stable name, as a caller or a log reads it; a system call is `system_call`.
    pub fn as_str(self) -> &'static str {
        match self {
            TierFeature::SystemCall(_) => "system_call",
            TierFeature::Clones => "clones",
        }
    }
}

/// What is wrong with a policy, or with a world made from it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PolicyProblem {
    /// A guest path that is not an absolute path of letters, digits, `/`, `.`, `_` and `-`, or is
    /// the root.
    GuestPath(String),
    /// Two grants for one guest path.
    DuplicateGuestPath(String),
    /// A folder that does not exist.
    FolderMissing(PathBuf),
    /// A disk image that is not a file.
    FileMissing(PathBuf),
    /// An image digest that is not 64 lowercase hex digits.
    BadImageDigest(String),
    /// A host name the rules cannot hold.
    BadHost(String),
    /// The policy file is not valid TOML of the expected shape: the message says where.
    Syntax(String),
    /// A grant's folder is not absolute and not under `~/`.
    BadGrantPath(String),
    /// A `review` pattern that is empty or more than one line.
    BadReviewPattern(String),
    /// A `skip` pattern that is empty or more than one line.
    BadSkipPattern(String),
    /// A `toolchains` entry that is not `TOOL@VERSION`, or a second one for a tool.
    BadToolchain(String),
    /// A `ports` entry that is not `127.0.0.1:PORT`, is port 0 or the guest's proxy port, or is named
    /// twice.
    BadPort(String),
    /// A `sockets` entry whose path is not absolute.
    BadSocketPath(String),
    /// A `proxy_port` that is 0.
    BadProxyPort(u16),
    /// The guest has no memory.
    NoMemory,
    /// The guest has no processor.
    NoCpus,
    /// A secret's value cannot be read, with what the system said.
    SecretUnreadable {
        /// The secret.
        name: String,
        /// The reason, for people.
        detail: String,
    },
    /// A secret name that is not letters, digits and `_`.
    BadSecretName(String),
    /// A secret with an empty value.
    SecretEmpty(String),
    /// A native sandbox's program that is not a relative path inside its folder.
    NativeProgram(PathBuf),
    /// A native sandbox's file name that is not letters, digits, `.`, `_` and `-`, or is used twice.
    NativeFileName(String),
    /// A native sandbox's socket name that is not letters, digits, `.`, `_` and `-`, is longer than
    /// [`crate::MAX_SOCKET_NAME_BYTES`], or `{socket}` in an argument of a request without a socket
    ///.
    NativeSocketName(String),
    /// A native sandbox's program that runs in place, or a folder on the way to it, that another
    /// user could change: not owned by the user or by root, or writable by group or others, and
    /// not sticky.
    NativeNotPrivate(PathBuf),
    /// A request to open a sandbox session on a kept copy names another source than the copy's
    ///.
    KeptSourceDiffers(PathBuf),
    /// A seed's path that is not relative names of letters, digits, `.`, `_` and `-` joined by
    /// `/`, none of them `.` or `..`, or that is at or under another seed's path ([`crate::Seed`]).
    BadSeedPath(String),
    /// A seed for a session on a kept copy, which opens as it was left: a kept copy holds nothing
    /// at a seed's path.
    SeedWithKeptCopy,
    /// A seed for a copy that is not a layer, which has no upper folder to put it under.
    SeedWithoutLayer,
    /// A secret bound to a host that the rules do not allow.
    BindingOutsideHosts {
        /// The secret.
        secret: String,
        /// The host it is bound to.
        host: String,
    },
}

/// Which start check a guest failed (ADR cz6e).
/// Nothing ran in a guest that failed one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StartCheckFailure {
    /// The guest has a network interface other than the loopback one.
    NetworkInterface(String),
    /// A host folder is mounted that no grant allows.
    UnexpectedMount(String),
    /// A grant's folder is not mounted.
    MissingMount(String),
    /// A folder is mounted with other access than its grant gives (read-only or not).
    WrongAccess(String),
    /// The agent is not the build that was expected.
    AgentBuild {
        /// The build the guest reports.
        found: String,
    },
}

/// What went wrong with a workspace. A library says what happened and carries no flag or command.
#[derive(Debug)]
pub enum Error {
    /// The folder could not be cloned or copied. Nothing was left behind.
    WorkspaceCloneFailed(io::Error),
    /// A path the changeset touches was changed in the caller's folder while the run went on. Nothing
    /// was written. The path is relative to the folder.
    WorkspaceChanged {
        /// The first such path.
        path: PathBuf,
    },
    /// The machine failed while a workspace was read, applied or deleted. A failed apply may have
    /// written part of the changes.
    WorkspaceFailed(io::Error),
    /// The policy, or the world made from it, is not valid. Nothing was started.
    PolicyInvalid(PolicyProblem),
    /// This system or architecture has no sandbox yet. The command never ran unconfined.
    SandboxUnsupported {
        /// What is missing, for people and logs.
        reason: &'static str,
    },
    /// The system has a sandbox, but it cannot be used now: a hypervisor that is off, a library or
    /// program that is not found.
    SandboxUnavailable {
        /// What is missing, for people and logs.
        missing: String,
        /// The system's error.
        source: io::Error,
    },
    /// The guest failed a start check, and nothing ran in it.
    StartCheckFailed(StartCheckFailure),
    /// The guest ended or stopped answering before the command ended.
    GuestLost(io::Error),
    /// The runner ended with its usage exit code before the guest started, so it did not accept the
    /// command line. It is most likely not the runner this library was built with.
    RunnerRefused {
        /// The runner's exit code.
        code: i32,
        /// What the runner last said, for people and logs.
        output: String,
    },
    /// The runner speaks another protocol than this library. Nothing was booted.
    RunnerMismatch {
        /// The protocol number the library sent.
        sent: u32,
        /// The protocol number the runner has.
        found: u32,
    },
    /// The relay could not listen for the guest's requests.
    EgressFailed(io::Error),
    /// A policy names a secret that has no value.
    SecretMissing {
        /// The secret's name.
        name: String,
    },
    /// The disk image of a read-only grant could not be written, for instance because the disk is
    /// full. Nothing was started, and no image was left behind.
    GrantImageFailed(io::Error),
    /// The caller was interrupted (Ctrl-C or SIGTERM) while the sandbox was preparing a run: a disk
    /// image was being written. Nothing was started, and no image was left behind.
    Interrupted,
    /// A read-only grant's folder holds an entry that a disk image cannot hold: a name that is not
    /// UTF-8. Nothing was started.
    GrantEntryUnsupported {
        /// The grant's guest path.
        grant: String,
        /// The entry, relative to the grant's folder.
        entry: PathBuf,
    },
    /// The path a caller would connect to for a native program's socket is longer than the system
    /// allows for a Unix socket. Nothing was started.
    SocketPathTooLong {
        /// The path.
        path: PathBuf,
        /// The most bytes the system allows.
        limit: usize,
    },
    /// A path of the copy changed after it was listed, so what would be applied is not what was
    /// reviewed. Nothing was written; the caller lists again.
    ChangeMoved {
        /// The first such path, relative to the copy.
        path: PathBuf,
    },
    /// A kept copy is in use: a sandbox session runs on it, so it cannot be opened for a second
    /// session, deleted, or discarded while the session runs.
    KeptCopyBusy {
        /// The kept copy's id.
        id: String,
    },
    /// No kept copy has this id.
    KeptCopyUnknown {
        /// The id asked for.
        id: String,
    },
    /// The project is not a git repository with a commit, so a patch or a branch has no base.
    /// Nothing was written.
    NotARepository,
    /// `git`, which a patch or a branch runs, is not on the `PATH`, or it failed in a way that is not
    /// a refusal. Nothing was written to the project.
    GitUnavailable(io::Error),
    /// The branch already exists in the project's repository. Nothing was written.
    BranchExists {
        /// The branch's name.
        name: String,
    },
    /// The branch name is not one git allows. Nothing was written.
    BranchInvalid {
        /// The name asked for.
        name: String,
    },
    /// The machine's tier cannot give what the world or the command asks for. Nothing ran.
    TierUnsupported {
        /// The tier, such as `belljar`.
        tier: &'static str,
        /// What it cannot give.
        feature: TierFeature,
    },
    /// The sandbox session holds no such fork: it was adopted or discarded, or is another
    /// session's. Nothing was stopped.
    ForkUnknown {
        /// The fork's number in the session.
        fork: u64,
    },
    /// The source was not kept by this sandbox session at its current command: a command ran
    /// since, or another session kept it. A fork of it would answer from a world that is gone, so
    /// nothing was started; keep the command again.
    ForkStale {
        /// The digest of the source's kept state.
        digest: String,
    },
    /// The fork would take the session's forks past the budget the caller set. Nothing was
    /// started, and the forks held are untouched.
    ForkBudgetExceeded {
        /// The resource the fork would take past its limit.
        resource: ForkResource,
        /// The budget's limit: a count of forks or processors, or bytes of memory.
        limit: u64,
        /// What the forks would hold with this one, in the same unit.
        wanted: u64,
    },
    /// What the world would be shown of the caller's folder is more than a world holds. Nothing
    /// was started.
    WorkspaceTooLarge {
        /// The bytes of the files and links the world would be shown.
        shown: u64,
        /// The most a world holds.
        limit: u64,
        /// The folder's biggest entries and the bytes shown under each, biggest first.
        largest: Vec<(PathBuf, u64)>,
    },
    /// The workspace's store holds no seed image of this digest (ADR zkbg). Nothing was started.
    SeedNotFound {
        /// The digest asked for.
        digest: String,
    },
    /// A seed's image is not the one its digest names: its SHA-256 differs (ADR zkbg). Nothing
    /// was started.
    SeedChanged {
        /// The digest asked for.
        digest: String,
        /// The SHA-256 of the image as it is now.
        found: String,
    },
    /// A seed's path is one where the caller's folder has something the guest is shown, which the
    /// seed would hide (ADR zkbg). Only an absent or hidden path takes a seed. Nothing was started.
    SeedPathShown {
        /// The seed's path, relative to the caller's folder.
        path: String,
    },
    /// A seed is made of what a guest wrote at a path of a kept copy, and the copy holds no
    /// folder of its own there: nothing, a file, or a link (ADR zkbg). Nothing was written.
    SeedSourceMissing {
        /// The path, relative to the copy.
        path: String,
    },
    /// A checkpoint name that is not 1 to 64 ASCII letters, digits, `.`, `_` and `-`, or is `.`
    /// or `..`. Nothing was written.
    CheckpointInvalid {
        /// The name asked for.
        name: String,
    },
    /// No checkpoint with this name exists on the copy. Nothing was changed.
    CheckpointUnknown {
        /// The name asked for.
        name: String,
    },
}

impl Error {
    /// The code of this error. Callers decide on it, never on the message.
    pub fn code(&self) -> ErrorCode {
        match self {
            Error::WorkspaceCloneFailed(_) => ErrorCode::WorkspaceCloneFailed,
            Error::WorkspaceChanged { .. } => ErrorCode::WorkspaceChanged,
            Error::WorkspaceFailed(_) => ErrorCode::WorkspaceFailed,
            Error::PolicyInvalid(_) => ErrorCode::PolicyInvalid,
            Error::SandboxUnsupported { .. } => ErrorCode::SandboxUnsupported,
            Error::SandboxUnavailable { .. } => ErrorCode::SandboxUnavailable,
            Error::StartCheckFailed(_) => ErrorCode::StartCheckFailed,
            Error::GuestLost(_) => ErrorCode::GuestLost,
            Error::RunnerRefused { .. } => ErrorCode::RunnerRefused,
            Error::RunnerMismatch { .. } => ErrorCode::RunnerMismatch,
            Error::EgressFailed(_) => ErrorCode::EgressFailed,
            Error::SecretMissing { .. } => ErrorCode::SecretMissing,
            Error::GrantImageFailed(_) => ErrorCode::GrantImageFailed,
            Error::Interrupted => ErrorCode::Interrupted,
            Error::GrantEntryUnsupported { .. } => ErrorCode::GrantEntryUnsupported,
            Error::SocketPathTooLong { .. } => ErrorCode::SocketPathTooLong,
            Error::ChangeMoved { .. } => ErrorCode::ChangeMoved,
            Error::KeptCopyBusy { .. } => ErrorCode::KeptCopyBusy,
            Error::KeptCopyUnknown { .. } => ErrorCode::KeptCopyUnknown,
            Error::NotARepository => ErrorCode::NotARepository,
            Error::GitUnavailable(_) => ErrorCode::GitUnavailable,
            Error::BranchExists { .. } => ErrorCode::BranchExists,
            Error::BranchInvalid { .. } => ErrorCode::BranchInvalid,
            Error::TierUnsupported { .. } => ErrorCode::TierUnsupported,
            Error::ForkUnknown { .. } => ErrorCode::ForkUnknown,
            Error::ForkStale { .. } => ErrorCode::ForkStale,
            Error::ForkBudgetExceeded { .. } => ErrorCode::ForkBudgetExceeded,
            Error::WorkspaceTooLarge { .. } => ErrorCode::WorkspaceTooLarge,
            Error::SeedNotFound { .. } => ErrorCode::SeedNotFound,
            Error::SeedChanged { .. } => ErrorCode::SeedChanged,
            Error::SeedPathShown { .. } => ErrorCode::SeedPathShown,
            Error::SeedSourceMissing { .. } => ErrorCode::SeedSourceMissing,
            Error::CheckpointInvalid { .. } => ErrorCode::CheckpointInvalid,
            Error::CheckpointUnknown { .. } => ErrorCode::CheckpointUnknown,
        }
    }
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::WorkspaceCloneFailed(source) => {
                write!(f, "the workspace could not be cloned ({source})")
            }
            Error::WorkspaceChanged { path } => write!(
                f,
                "{} changed in the workspace while the run went on; nothing was applied",
                path.display()
            ),
            Error::WorkspaceFailed(source) => {
                write!(
                    f,
                    "the machine failed while it worked on the workspace ({source})"
                )
            }
            Error::PolicyInvalid(problem) => write!(f, "the policy is not valid: {problem:?}"),
            Error::SandboxUnsupported { reason } => {
                write!(f, "the sandbox is not available on this system ({reason})")
            }
            Error::SandboxUnavailable { missing, source } => {
                write!(f, "the sandbox cannot be used: {missing} ({source})")
            }
            Error::StartCheckFailed(failure) => {
                write!(f, "the guest failed a start check: {failure:?}")
            }
            Error::GuestLost(source) => write!(f, "the guest was lost ({source})"),
            Error::RunnerRefused { code, output } => {
                write!(f, "the runner refused its command line (exit {code}){output}")
            }
            Error::RunnerMismatch { sent, found } => write!(
                f,
                "the runner is not the one this library was built with: it has protocol {found}, the library sends {sent}"
            ),
            Error::EgressFailed(source) => write!(f, "the relay could not listen ({source})"),
            Error::SecretMissing { name } => write!(f, "the secret {name} has no value"),
            Error::GrantImageFailed(source) => {
                write!(
                    f,
                    "the disk image of a read-only grant could not be written ({source})"
                )
            }
            Error::Interrupted => write!(f, "the command was interrupted while its disk images were being written; nothing was started"),
            Error::GrantEntryUnsupported { grant, entry } => write!(
                f,
                "the read-only grant {grant} holds {}, which a disk image cannot hold",
                entry.display()
            ),
            Error::SocketPathTooLong { path, limit } => write!(
                f,
                "the socket's path {} is {} bytes, more than the {limit} this system allows",
                path.display(),
                path.as_os_str().len()
            ),
            Error::ChangeMoved { path } => write!(
                f,
                "{} changed in the copy after it was listed; nothing was applied",
                path.display()
            ),
            Error::KeptCopyBusy { id } => write!(
                f,
                "the kept copy {id} is in use by a sandbox session"
            ),
            Error::KeptCopyUnknown { id } => write!(f, "there is no kept copy {id}"),
            Error::NotARepository => write!(
                f,
                "the project is not a git repository with a commit, so there is no base for a patch or a branch"
            ),
            Error::GitUnavailable(error) => write!(f, "git could not be run, or it failed: {error}"),
            Error::BranchExists { name } => write!(f, "the branch {name} already exists"),
            Error::BranchInvalid { name } => write!(f, "{name} is not a valid branch name"),
            Error::TierUnsupported {
                tier,
                feature: TierFeature::SystemCall(nr),
            } => write!(
                f,
                "the {tier} tier does not answer system call {nr}, which the program made"
            ),
            Error::TierUnsupported { tier, feature } => {
                write!(f, "the {tier} tier cannot give {}", feature.as_str())
            }
            Error::ForkUnknown { fork } => {
                write!(f, "the sandbox session holds no fork {fork}")
            }
            Error::ForkStale { digest } => write!(
                f,
                "the kept state {digest} is not this sandbox session's at its current command"
            ),
            Error::ForkBudgetExceeded {
                resource,
                limit,
                wanted,
            } => write!(
                f,
                "a fork would take the sandbox session's {} to {wanted}, past its budget of {limit}",
                resource.as_str()
            ),
            Error::WorkspaceTooLarge {
                shown,
                limit,
                largest,
            } => {
                write!(
                    f,
                    "the folder shows a world {shown} bytes, more than the {limit} a world holds"
                )?;
                for (n, (path, bytes)) in largest.iter().enumerate() {
                    let lead = if n == 0 { "; the biggest are " } else { ", " };
                    write!(f, "{lead}{} ({bytes} bytes)", path.display())?;
                }
                Ok(())
            }
            Error::SeedNotFound { digest } => {
                write!(f, "the workspace keeps no seed {digest}")
            }
            Error::SeedChanged { digest, found } => write!(
                f,
                "the seed {digest} changed on disk: its image's SHA-256 is now {found}"
            ),
            Error::SeedPathShown { path } => write!(
                f,
                "a seed cannot go at {path}: the folder has something there that the guest is shown"
            ),
            Error::SeedSourceMissing { path } => write!(
                f,
                "the kept copy has no folder of its own at {path} to make a seed of"
            ),
            Error::CheckpointInvalid { name } => write!(
                f,
                "'{name}' is not a valid checkpoint name: use 1 to 64 ASCII letters, digits, '.', '_' or '-' (not '.' or '..')"
            ),
            Error::CheckpointUnknown { name } => write!(
                f,
                "there is no checkpoint '{name}' on this copy"
            ),
        }
    }
}

impl std::error::Error for Error {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Error::WorkspaceCloneFailed(source)
            | Error::WorkspaceFailed(source)
            | Error::GuestLost(source)
            | Error::EgressFailed(source)
            | Error::GrantImageFailed(source)
            | Error::GitUnavailable(source)
            | Error::SandboxUnavailable { source, .. } => Some(source),
            Error::WorkspaceChanged { .. }
            | Error::PolicyInvalid(_)
            | Error::SandboxUnsupported { .. }
            | Error::StartCheckFailed(_)
            | Error::RunnerRefused { .. }
            | Error::RunnerMismatch { .. }
            | Error::SecretMissing { .. }
            | Error::Interrupted
            | Error::GrantEntryUnsupported { .. }
            | Error::SocketPathTooLong { .. }
            | Error::ChangeMoved { .. }
            | Error::KeptCopyBusy { .. }
            | Error::KeptCopyUnknown { .. }
            | Error::NotARepository
            | Error::BranchExists { .. }
            | Error::BranchInvalid { .. }
            | Error::TierUnsupported { .. }
            | Error::ForkUnknown { .. }
            | Error::ForkStale { .. }
            | Error::ForkBudgetExceeded { .. }
            | Error::WorkspaceTooLarge { .. }
            | Error::SeedNotFound { .. }
            | Error::SeedChanged { .. }
            | Error::SeedPathShown { .. }
            | Error::SeedSourceMissing { .. }
            | Error::CheckpointInvalid { .. }
            | Error::CheckpointUnknown { .. } => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_code_has_its_own_text_and_an_example_that_carries_it() {
        let mut seen = std::collections::BTreeSet::new();
        for code in ErrorCode::ALL {
            assert_eq!(code.example().code(), *code);
            assert!(seen.insert(code.as_str()), "{} twice", code.as_str());
        }
    }

    #[test]
    fn codes_are_lowercase_with_underscores() {
        for code in ErrorCode::ALL {
            assert!(code
                .as_str()
                .chars()
                .all(|c| c.is_ascii_lowercase() || c == '_'));
        }
    }

    #[test]
    fn the_system_error_is_the_source() {
        let error = Error::WorkspaceFailed(io::Error::other("detail"));
        let source = std::error::Error::source(&error).expect("a source");
        assert_eq!(source.to_string(), "detail");
    }
}
