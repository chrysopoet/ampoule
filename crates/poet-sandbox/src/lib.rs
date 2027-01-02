//! The core of `poet-sandbox`. It holds the types and ports of a command's
//! world and the rules that decide, so that every adapter gives the same answer: what a run changed
//! ([`Changeset::between`]) and whether a changeset may still be applied
//! ([`Changeset::split_applicable`]).
//!
//! The workspace: a [`Cloner`] makes a [`Workspace`], a copy of a caller's folder that a command
//! writes to. The machine: a [`Machine`] boots a [`Guest`] in a [`World`] over its root image
//! ([`RootImage`]), and [`boot_checked`] lets no command run in a guest that failed a start check.
//! The crate depends on the cores of `poet-proc` and `poet-proxy` only, and knows no system.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

mod changeset;
pub mod completion;
mod disk;
mod egress;
mod error;
mod fork;
mod guest;
mod ignore;
mod links;
mod native;
pub mod prediction;
mod receipt;
mod run;
#[cfg(feature = "start-profile")]
pub use run::take_boot_interval;
mod view;
mod workspace;

pub use changeset::{relative_text, Change, Changeset, Entry, Kind, Snapshot, Stamp};
pub use disk::{sidecar_path, DiskImage, DiskWriter};
pub use egress::{
    egress_failed, guest_network_env, is_public, placeholder_for, trust_in, Decision, Egress,
    EgressRules, Host, HostRule, HostSocket, NetworkSection, PortLink, Relay, Secret,
    SecretBinding, Tunnel, DEFAULT_PROXY_PORT, PLACEHOLDER_PREFIX, PLAIN_PORT, TRUST_BUNDLE,
    TUNNEL_PORT,
};
pub use error::{Error, ErrorCode, ForkResource, PolicyProblem, StartCheckFailure, TierFeature};
pub use fork::{
    Admission, Adoption, ForkBudget, ForkId, ForkRequest, Miss, SwarmAdmission, SwarmWave,
    WavePacer,
};
pub use guest::{
    boot_checked, host_port_allowed, is_guest_path, verify_start, Access, CloneCommand,
    ClonePriority, CloneRun, CloneSource, CommandWatch, Disk, Grant, Guest, GuestCommand,
    GuestExit, GuestOutcome, GuestReport, KeepOutcome, Machine, Mount, OutputSink, Overlay,
    OverlaySeed, Stream, TerminalEvent, Usage, World, GUEST_PATH_PATTERN, OUTPUT_LIMIT,
};
pub use ignore::{IgnoreFile, IgnoreRules};
pub use links::{is_absolute_text, make_symlink};
pub use native::{
    check_in_place, check_socket_path, in_place_problem, private_dir, Confiner, GpuGrant,
    NativeFile, NativeRequest, NativeRun, SocketGrant, SocketLink, FILES_PLACEHOLDER,
    MAX_SOCKET_NAME_BYTES, MAX_SOCKET_PATH_BYTES, SOCKET_PLACEHOLDER,
};
pub use view::{Heavy, Hide, Unseen};
pub use workspace::{
    is_checkpoint_name, Applied, Changes, ChangesLog, CheckpointInfo, Cloner, Conflicts, Discarded,
    KeptCopies, KeptId, KeptInfo, Layer, Pending, Refusal, Workspace, CHECKPOINT_NAME_PATTERN,
    LAYER_UPPER, LAYER_WORK,
};

pub use receipt::{
    ChecksRecord, CommandRecord, GrantRecord, IgnoredCount, Receipt, SeedRecord, ToolchainRecord,
};
pub use run::{
    check_seeds, is_seed_path, is_sha256, CloneEnd, PackMount, Request, RootImage, Run, Sandbox,
    Seed, Session, DEFAULT_PATH, NON_INTERACTIVE, RESERVED_GUEST_PATH, WORKSPACE_GUEST_PATH,
};
