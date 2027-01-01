//! The `poet-sandbox` command: runs a program in one of two sandboxes and reports what it was
//! allowed and did. It parses arguments, calls the `poet-sandbox` libraries and prints the answer,
//! following the command-line rules of the principles: `--json` for scripts, errors with stable
//! codes, and the exit codes they name.

mod error;
mod exec;
#[cfg(unix)]
mod kept;
mod native;
mod output;
mod readiness;
mod receipt;
mod schema;
#[cfg(unix)]
mod secret;
#[cfg(unix)]
mod seed;
mod session;
#[cfg(unix)]
mod toolchain;
#[cfg(unix)]
mod vm;

use std::ffi::OsString;
use std::io::{self, Write};
use std::path::PathBuf;
use std::process::ExitCode;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use clap::{Parser, Subcommand};

use error::CliError;

/// The exit code when standard output is closed before everything was written.
const EXIT_OUTPUT_CLOSED: u8 = 141;

/// The root help ends with this: what the product is for, and how to start. A test checks that each
/// command in it parses, so it cannot go stale unseen.
const START_HERE: &str = "Start here:
  the VM sandbox (copy-on-write, offline by default, no GPU):
    poet-sandbox run -- sh -c ls      Run a command over a copy of the project
    poet-sandbox diff                 Review what the sandbox wrote as a Git patch
    poet-sandbox apply                Apply reviewed changes back to your repo
    poet-sandbox discard              Discard pending sandbox changes
    poet-sandbox ready vm --dir .     Check local VM prerequisites

  the native sandbox (real files, the GPU, no network out):
    poet-sandbox native run --folder tools --gpu -- convert

Advanced:
  poet-sandbox exec -- 'cargo test'   Compound shell commands with auto build seeds
  poet-sandbox session checkpoints    Save & rewind bash filesystem checkpoints
  More subcommands: swarm, fork, policy, secret, seed, kept, receipt, toolchain, vm.

`poet-sandbox schema` prints the JSON of every --json output, and every error code.";

#[derive(Parser)]
#[command(
    name = "poet-sandbox",
    version,
    about = "Runs a program confined: in a Linux process VM over a copy of the project, or under the system's own sandbox",
    after_help = START_HERE
)]
struct Cli {
    /// Print the result, or the error, as JSON.
    #[arg(long, global = true)]
    json: bool,
    #[command(subcommand)]
    command: Command,
}

#[derive(Subcommand)]
enum Command {
    /// Run a command in a copy-on-write VM world with zero configuration: detects the Git root,
    /// initializes workspace storage silently, auto-detects Rust, Go, Node and Python toolchains
    /// when no policy file exists, and keeps pending writes for `ampoule diff`, `ampoule apply`
    /// and `ampoule discard` unless `--apply` is given.
    Run {
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Policy file, in TOML. Without it, the workspace policy if present, else an offline
        /// zero-config policy with auto-detected toolchains.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Allow outbound HTTP/HTTPS requests to this host or wildcard (for example `crates.io` or
        /// `*.github.com`). Repeat for several.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
        /// Bind a workspace secret from the system keychain to one or more exact hosts, as
        /// `NAME=HOST[,HOST...]`. The secret's value is never passed on the command line.
        #[arg(long = "secret", value_name = "NAME=HOST[,...]")]
        secrets: Vec<String>,
        /// Skip automatic Rust, Go, Node and Python toolchain detection when no policy file is
        /// used.
        #[arg(long)]
        no_detect: bool,
        /// Stop the command, and everything in the guest, after this long: a number with ms, s, m
        /// or h. Without it, there is no limit.
        #[arg(long, value_parser = parse_duration)]
        timeout: Option<Duration>,
        /// Apply the copy's changes to the project immediately instead of keeping them for review.
        #[arg(long)]
        apply: bool,
        /// Keep the copy even when the command produced no reviewable changes.
        #[arg(long)]
        keep: bool,
        /// Show the workspace's seed DIGEST at PATH, relative to the project, read only. Repeat
        /// for several.
        #[arg(long = "seed", value_name = "PATH=DIGEST")]
        seeds: Vec<String>,
        /// The command, then its arguments, after --. It runs with no shell.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// Run a simple or compound shell command for a coding agent inside ampoule's VM sandbox, with
    /// automatic read-only build seeds (Rust, Go, Node, Python), optional output condensation and a
    /// reviewable git patch.
    Exec {
        /// Working directory inside a Git repository. Defaults to the current directory.
        #[arg(long, value_name = "DIR")]
        dir: Option<PathBuf>,
        /// Allow outbound HTTP/HTTPS requests to this host or wildcard. Repeat for several.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
        /// Disable automatic read-only build seeds.
        #[arg(long)]
        no_seed: bool,
        /// Disable optional `condenser` output condensation.
        #[arg(long)]
        no_condense: bool,
        /// Require an existing workspace policy instead of zero-config offline mode.
        #[arg(long)]
        require_policy: bool,
        /// Directory for patches, receipts and seed failure markers.
        #[arg(long, value_name = "DIR")]
        data_dir: Option<PathBuf>,
        /// Shell command (simple or compound) after --, executed via `sh -c`.
        #[arg(required = true, last = true, value_name = "COMMAND")]
        command: Vec<String>,
    },
    /// Show pending changes from the latest kept copy of the current project (or a named kept
    /// copy) as a unified Git patch, or as a `+ / ~ / -` summary outside Git or with `--stat`.
    Diff {
        /// Kept copy ID. Without it, uses the latest kept copy for the current project.
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Show only the `+ / ~ / -` path summary instead of a unified patch.
        #[arg(long)]
        stat: bool,
        /// Optional kept copy ID (when `--id` is omitted) and/or relative paths to filter.
        paths: Vec<PathBuf>,
    },
    /// Write pending changes from the latest kept copy of the current project (or a named kept
    /// copy) to the project, refusing paths changed on the host meanwhile (exit 2). Removes the
    /// kept copy automatically when no pending changes remain.
    Apply {
        #[command(flatten)]
        review: Review,
        /// Kept copy ID. Without it, uses the latest kept copy for the current project.
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Apply without asking (accepted for compatibility with `kept apply`).
        #[arg(long)]
        yes: bool,
        /// Optional kept copy ID (when `--id` is omitted) and/or relative paths to apply.
        paths: Vec<PathBuf>,
    },
    /// Discard pending changes from the latest kept copy of the current project (or a named kept
    /// copy). Removes the kept copy automatically when no pending changes remain.
    Discard {
        #[command(flatten)]
        review: Review,
        /// Kept copy ID. Without it, uses the latest kept copy for the current project.
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Discard without asking (accepted for compatibility with `kept discard`).
        #[arg(long)]
        yes: bool,
        /// Optional kept copy ID (when `--id` is omitted) and/or relative paths to discard.
        paths: Vec<PathBuf>,
    },
    /// Checkpoint, rewind, and continue copy-on-write VM sessions: save named filesystem
    /// checkpoints, undo bash writes back to any checkpoint, or run another command in the kept
    /// session layer.
    Session {
        #[command(subcommand)]
        command: SessionCommand,
    },
    /// Fan out parallel clones from a single warm VM world: runs PROGRAM until it waits on
    /// standard input, keeps its memory and filesystem state, and clones it concurrently across
    /// every `--input` / `--inputs-file` value with signed per-clone receipts.
    Swarm {
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Policy file, in TOML. Without it, the workspace policy if present, else an offline
        /// zero-config policy with auto-detected toolchains.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Allow outbound HTTP/HTTPS requests to this host or wildcard. Repeat for several.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
        /// Bind a workspace secret from the system keychain to exact hosts (`NAME=HOST[,...]`).
        #[arg(long = "secret", value_name = "NAME=HOST[,...]")]
        secrets: Vec<String>,
        /// Skip automatic toolchain detection when no policy file is used.
        #[arg(long)]
        no_detect: bool,
        /// Give each clone a private writable overlay layer and record its changeset in its
        /// receipt (read-only by default).
        #[arg(long)]
        writable: bool,
        /// Time limit for the warm setup and each clone: a number with ms, s, m or h.
        #[arg(long, value_parser = parse_duration)]
        timeout: Option<Duration>,
        /// Input passed to one clone's standard input. Repeat for parallel clones.
        #[arg(long = "input", value_name = "TEXT")]
        inputs: Vec<String>,
        /// Read one clone input per non-empty line from FILE.
        #[arg(long, value_name = "FILE")]
        inputs_file: Option<PathBuf>,
        /// Pace the swarm in waves of at most N concurrent clones (at least 1).
        #[arg(long, value_name = "N")]
        max_in_flight: Option<usize>,
        /// Minimum quiet interval after a clone completes before admitting the next (requires
        /// --max-in-flight): a number with ms, s, m or h.
        #[arg(long, value_parser = parse_duration)]
        cooldown: Option<Duration>,
        /// The command to warm up and clone, then its arguments, after --. Runs with no shell.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// Speculatively fork a warm VM world on a predicted `--call` and adopt it against `--actual`
    /// (defaults to `--call`), returning the clone's signed receipt on a match or the miss reason.
    Fork {
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Policy file, in TOML. Without it, the workspace policy if present, else an offline
        /// zero-config policy with auto-detected toolchains.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Allow outbound HTTP/HTTPS requests to this host or wildcard. Repeat for several.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
        /// Bind a workspace secret from the system keychain to exact hosts (`NAME=HOST[,...]`).
        #[arg(long = "secret", value_name = "NAME=HOST[,...]")]
        secrets: Vec<String>,
        /// Skip automatic toolchain detection when no policy file is used.
        #[arg(long)]
        no_detect: bool,
        /// Give the fork a private writable overlay layer and record its changeset in its receipt.
        #[arg(long)]
        writable: bool,
        /// Time limit for the warm setup and fork: a number with ms, s, m or h.
        #[arg(long, value_parser = parse_duration)]
        timeout: Option<Duration>,
        /// Scheduling priority of the speculative fork: `background` (default) or `utility`.
        #[arg(long, default_value = "background", value_parser = ["background", "utility"])]
        priority: String,
        /// Predicted call passed to the speculative fork's standard input.
        #[arg(long, value_name = "TEXT")]
        call: String,
        /// Actual call passed to adopt the fork; defaults to `--call` for a matched adoption.
        #[arg(long, value_name = "TEXT")]
        actual: Option<String>,
        /// The command to warm up and fork, then its arguments, after --. Runs with no shell.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// Inspect local run prerequisites without starting a program, installing packs or creating a workspace.
    Ready {
        /// Check native or vm.
        #[arg(value_parser=["native","vm"])]
        backend: String,
        /// Project directory for VM lookup or native program folder.
        #[arg(long, default_value = ".")]
        dir: PathBuf,
        /// Check the packs required by this VM policy instead of the workspace default.
        #[arg(long)]
        policy: Option<PathBuf>,
    },
    /// The VM sandbox: a Linux process VM over a copy of the project: the strongest isolation, the
    /// changes as a diff, the network only to named hosts; no GPU. A run has only what its policy
    /// file grants: its folders, its hosts and its secrets. The copy's changes are deleted unless
    /// --apply is given, and the report says what the run did. The policy is TOML; `ampoule schema`
    /// describes it. Unix only for now.
    Vm {
        #[command(subcommand)]
        command: VmCommand,
    },
    /// The native sandbox: the system's own sandbox (the App Sandbox on macOS, Landlock on Linux):
    /// the machine's own programs and the GPU, files read in place, no network out. A program reads
    /// only its own folder, the files given with --file and the folders given with --read-only,
    /// writes only a folder of its own, may listen with --listen, and is granted the GPU with --gpu.
    Native {
        #[command(subcommand)]
        command: NativeCommand,
    },
    /// Verify the signed receipt of a run in the VM sandbox, or show this user's receipt key.
    Receipt {
        #[command(subcommand)]
        command: ReceiptCommand,
    },
    /// Kept copies of the VM sandbox: a copy kept after a sandbox session with `vm
    /// session --keep`, whose changes are listed, applied and discarded, as often as wanted, and which
    /// a later session opens with --kept.
    Kept {
        #[command(subcommand)]
        command: KeptCommand,
    },
    /// Seeds of the VM sandbox: a folder a guest made once, such as dependencies or a build's
    /// output, kept as a read-only image per workspace and named by its SHA-256. A later `vm run`
    /// or `vm session` shows it at a path with --seed PATH=DIGEST, where the project has nothing,
    /// so the guest does not make it again. What the guest writes there stays in its copy and is
    /// never applied.
    Seed {
        #[command(subcommand)]
        command: SeedCommand,
    },
    /// The workspace's policy: the file the VM sandbox reads when no --policy is given.
    Policy {
        #[command(subcommand)]
        command: PolicyCommand,
    },
    /// A workspace's secrets: the values a policy's [[secrets]] name, kept in the
    /// system's keychain (the macOS Keychain; other systems have none yet), never in a file. A run
    /// gives each only to the hosts its policy binds it to.
    Secret {
        #[command(subcommand)]
        command: SecretCommand,
    },
    /// Toolchain packs: build and pin, on this machine, the versions a policy names.
    Toolchain {
        #[command(subcommand)]
        command: ToolchainCommand,
    },
    /// Print the JSON Schema of every --json output, with every error code. Always JSON, so a script
    /// or a model can read the interface from the program itself.
    Schema,
}

#[derive(clap::Args)]
struct Review {
    /// Show the exact selection and effects without changing anything.
    #[arg(long, conflicts_with = "expect")]
    dry_run: bool,
    /// Require the same operation and selection as a saved --json --dry-run result.
    #[arg(long, value_name = "FILE")]
    expect: Option<PathBuf>,
}

#[derive(Subcommand)]
enum SessionCommand {
    /// Save a named copy-on-write checkpoint of the latest kept copy (or `--id`) so subsequent
    /// bash filesystem writes can be undone with `ampoule session rewind`.
    Checkpoint {
        /// Checkpoint name: 1 to 64 ASCII letters, digits, `.`, `_` or `-` (not `.` or `..`).
        name: String,
        /// Kept copy ID. Without it, uses the latest kept copy for the current project.
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
    /// List checkpoints saved on the latest kept copy (or `--id`).
    Checkpoints {
        /// Kept copy ID. Without it, uses the latest kept copy for the current project.
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
    /// Rewind the latest kept copy (or `--id`) to a saved checkpoint, undoing all filesystem
    /// writes made after it. The checkpoint itself stays saved for repeated rewinds.
    Rewind {
        /// Name of the saved checkpoint to restore.
        name: String,
        /// Kept copy ID. Without it, uses the latest kept copy for the current project.
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
    /// Run a command inside the current project's latest kept copy (or `--id`, or a fresh kept
    /// copy if none exists), keeping the copy for subsequent checkpoints, rewinds, and review.
    Run {
        /// Kept copy ID to continue. Without it, continues the latest kept copy for the project.
        #[arg(long, value_name = "ID")]
        id: Option<String>,
        /// The project folder. Without it, the current directory (or its enclosing Git root).
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Policy file, in TOML. Without it, the workspace policy if present, else an offline
        /// zero-config policy with auto-detected toolchains.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Allow outbound HTTP/HTTPS requests to this host or wildcard. Repeat for several.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
        /// Bind a workspace secret from the system keychain to exact hosts (`NAME=HOST[,...]`).
        #[arg(long = "secret", value_name = "NAME=HOST[,...]")]
        secrets: Vec<String>,
        /// Skip automatic toolchain detection when no policy file is used.
        #[arg(long)]
        no_detect: bool,
        /// Stop the command after this long: a number with ms, s, m or h.
        #[arg(long, value_parser = parse_duration)]
        timeout: Option<Duration>,
        /// The command, then its arguments, after --. It runs with no shell.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
}

#[derive(Subcommand)]
enum KeptCommand {
    /// List the kept copies: each id, its source, and how many changes it holds.
    List,
    /// Show a kept copy's changes: + added, ~ changed, - deleted, a directory with a /.
    Show {
        /// The kept copy's id.
        id: String,
    },
    /// Write a kept copy's changes to the project. With PATHs, only the changes at or below them; without, all of them, after a confirmation (or
    /// --yes). Each path is written on its own: a path changed in the copy since it was listed
    /// (change_moved), or in the source meanwhile (workspace_changed), is left out and named, and exit
    /// code 2 says so; the others are written.
    Apply {
        #[command(flatten)]
        review: Review,
        /// The kept copy's id.
        id: String,
        /// Paths of the copy, relative to it.
        paths: Vec<PathBuf>,
        /// Apply every change without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Put the source's present version back in the copy for its changes at or below each PATH;
    /// without PATHs, for all of them, after a confirmation (or --yes).
    Discard {
        #[command(flatten)]
        review: Review,
        /// The kept copy's id.
        id: String,
        /// Paths of the copy, relative to it.
        paths: Vec<PathBuf>,
        /// Discard every change without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Remove a kept copy, after the user types its id (or --yes). Refused while a sandbox session
    /// runs on it (kept_copy_busy).
    Delete {
        #[command(flatten)]
        review: Review,
        /// The kept copy's id.
        id: String,
        /// Remove it without asking.
        #[arg(long)]
        yes: bool,
    },
    /// Write a kept copy's changes as a git patch against the base commit the copy was made from,
    /// which `git apply` takes. To standard output, or to FILE, which must not exist. Needs a
    /// project in git (not_a_repository).
    Patch {
        /// The kept copy's id.
        id: String,
        /// Include changes at or below these relative paths. Omit to include all changes.
        paths: Vec<PathBuf>,
        /// Write the patch to this file instead of standard output.
        #[arg(long, value_name = "FILE")]
        out: Option<PathBuf>,
    },
    /// Make a branch in the project's repository, with the copy's changes as one commit on the base
    /// commit the copy was made from. The working tree and the current branch are not changed.
    Branch {
        /// The kept copy's id.
        id: String,
        /// The new branch's name, which must not exist in the project (branch_exists).
        name: String,
    },
}

#[derive(Subcommand)]
enum SeedCommand {
    /// Make a seed of the folder at PATH of a kept copy, as its guest left it, and keep it in the
    /// store of the workspace of the copy's project. Links are kept as links and never followed;
    /// devices, sockets and pipes are left out. Refused while a sandbox session runs on the copy
    /// (kept_copy_busy), and when the copy has no folder of its own at PATH (seed_source_missing).
    /// The answer's schema is `seed_make` in `ampoule schema`.
    Make {
        /// The kept copy's id, as `ampoule kept list` shows it.
        #[arg(long, value_name = "ID")]
        kept: String,
        /// The folder to keep, relative to the copy, as the guest sees it under /work, such as
        /// node_modules or target.
        #[arg(long, value_name = "PATH")]
        path: String,
        /// Keep only this path under PATH, relative to it, with what is under it. Repeat for
        /// several. One that is not there is listed as missing, and the rest are kept.
        #[arg(long, value_name = "SUB")]
        only: Vec<String>,
        /// A note on what the seed holds, for `ampoule seed list`.
        #[arg(long, value_name = "TEXT")]
        label: String,
    },
    /// List the seeds of the workspace: each digest, size, path and label. The answer's schema is
    /// `seed_list` in `ampoule schema`.
    List {
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
    /// Remove a seed of the workspace, after the user types its digest (or --yes). A seed that is
    /// not there is seed_not_found. The answer's schema is `seed_delete` in `ampoule schema`.
    Delete {
        /// The seed's digest, as `ampoule seed list` shows it.
        digest: String,
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Remove it without asking.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum PolicyCommand {
    /// Write the default policy as the workspace's policy, with a comment on each field, for you to
    /// edit. The project's toolchains, found from Cargo.toml, rust-toolchain.toml, package.json and
    /// go.mod, are named and locked. Their registry hosts, the git remote's host and a GIT_TOKEN
    /// bound to it are proposed, commented out: none is allowed until you remove its #. Refused
    /// when the workspace has one (policy_exists). On a
    /// terminal, a folder with no workspace is asked about; with no terminal, --init makes it.
    Init {
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Make the workspace of DIR, as workroom proposes it, when it has none.
        #[arg(long)]
        init: bool,
    },
    /// Print where the workspace's policy is, and whether it is there.
    Path {
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
}

#[derive(Subcommand)]
enum SecretCommand {
    /// Keep a value as the secret NAME of the workspace, in place of the value it had. The value is
    /// read from standard input, never from an argument: on a terminal, one line typed without
    /// echo; otherwise all of standard input. Newlines at its end are not part of it. The answer's
    /// schema is `secret_set` in `ampoule schema`.
    Set {
        /// The secret's name, as the policy's [[secrets]] names it: letters, digits and `_`.
        name: String,
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
    },
    /// Remove the secret NAME of the workspace, after you type its name (or --yes). The answer's
    /// schema is `secret_delete` in `ampoule schema`.
    Delete {
        /// The secret's name.
        name: String,
        /// The project folder. Without it, the current folder.
        #[arg(long, value_name = "DIR")]
        workspace: Option<PathBuf>,
        /// Delete without asking.
        #[arg(long)]
        yes: bool,
    },
}

#[derive(Subcommand)]
enum ToolchainCommand {
    /// Build each pack on this machine with potion's installer for its kind, in a VM that reaches
    /// only the installer's hosts, keep it as a disk image, and pin its digest in the lock beside the
    /// policy file (its path with the extension `lock`, in potion's lock format). A run does the same
    /// for a pack the lock does not name yet, so locking ahead is optional; a pack the lock names
    /// and this machine keeps is not built again. The answer's schema is `toolchain_lock` in
    /// `ampoule schema`.
    Lock {
        /// The policy file whose lock is written. Without it, the policy of the workspace of the
        /// current folder, as `ampoule policy path` shows it.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// The packs to lock, each KIND@VERSION: rust, node, go or python with an exact version,
        /// such as go@1.27.5, or the userland at its dated version.
        #[arg(required = true, value_name = "KIND@VERSION")]
        refs: Vec<String>,
    },
}

#[derive(Subcommand)]
enum ReceiptCommand {
    /// Check the signature of a run's receipt: the JSON document `vm run --json` printed, read
    /// from --file or standard input (its schema is the `vm_run` output in `ampoule schema`).
    /// A receipt that does not verify exits 3, with the code receipt_invalid.
    Verify {
        /// The run's JSON document. Without it, standard input.
        #[arg(long, value_name = "FILE")]
        file: Option<PathBuf>,
    },
    /// Print this user's public receipt key, made the first time it is needed.
    Key,
}

#[derive(Subcommand)]
enum NativeCommand {
    /// Run PROGRAM, a path inside the folder DIR, in the native sandbox, in the foreground, until it
    /// exits or Ctrl-C. `{files}` in an argument is the folder where the --file files are. The
    /// report gives how it ended, the tail of its standard error, its group's peak memory, and
    /// whether the GPU was granted and whether the system could withhold it.
    Run {
        /// The program's folder: its programs and libraries.
        #[arg(long, value_name = "DIR")]
        folder: PathBuf,
        /// A file or folder the program reads, such as a model, as NAME=PATH. It is put in the
        /// files folder under NAME. Repeat for several.
        #[arg(long = "file", value_name = "NAME=PATH")]
        files: Vec<String>,
        /// An absolute folder the program may read where it is, such as an interpreter's install.
        /// Repeat for several.
        #[arg(long, value_name = "DIR")]
        read_only: Vec<PathBuf>,
        /// Let the program listen on a TCP port of the loopback.
        #[arg(long)]
        listen: bool,
        /// Let the program serve on a Unix socket named NAME, in an owner-only folder, which it binds
        /// at the path `{socket}` stands for in its arguments. The path to connect to is printed on
        /// standard error as the program starts. Without --listen, the program has no TCP at all.
        #[arg(long, value_name = "NAME")]
        socket: Option<String>,
        /// Let the program use the GPU. Off by default. Linux withholds the GPU without it; macOS
        /// cannot, and the report says so.
        #[arg(long)]
        gpu: bool,
        /// The program, a path inside DIR, then its arguments, after --.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
}

#[derive(Subcommand)]
enum VmCommand {
    /// Run a command in the VM sandbox over a copy of the project in DIR. DIR is in a workspace: on a
    /// terminal, one is asked about and made when it has none; with no terminal, --init makes it. The
    /// policy is read from --policy, or from standard input; on a terminal, with no --policy, the
    /// default policy is used.
    Run {
        /// The project folder: the run copies it, and changes it only with --apply.
        #[arg(long, value_name = "DIR")]
        workspace: PathBuf,
        /// Make the workspace of DIR, as workroom proposes it, when it has none. Needed when there is
        /// no terminal to ask on.
        #[arg(long)]
        init: bool,
        /// The policy file, in TOML. Without it, the policy is read from standard input; when
        /// standard input is a terminal, the default policy is used: the workspace alone, no host,
        /// potion's userland as the root.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Stop the command, and everything in the guest, after this long: a number with ms, s, m or
        /// h. Without it, there is no limit.
        #[arg(long, value_parser = parse_duration)]
        timeout: Option<Duration>,
        /// Apply the copy's changes to the project after the run. A file the run touched that changed
        /// in the project meanwhile is left out and named (exit code 2); the others are applied.
        #[arg(long)]
        apply: bool,
        /// Show the workspace's seed DIGEST at PATH, relative to the project, read only; what the
        /// command writes there stays in the copy and is never applied. PATH must be one the
        /// project has nothing at, or that the guest is not shown (seed_path_shown). Repeat for
        /// several. `ampoule seed list` shows the digests.
        #[arg(long = "seed", value_name = "PATH=DIGEST")]
        seeds: Vec<String>,
        /// The command, then its arguments, after --. It runs with no shell.
        #[arg(required = true, last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// Run a program on a terminal in the VM sandbox over a copy of the project in DIR, with this
    /// terminal attached: keys and the window's size go to the guest, what the program shows comes
    /// back. For an interactive program, such as a shell or an agent. Needs a terminal;
    /// for a script, use vm session. The changes are deleted unless --apply, and standard error
    /// says what the run did when the program ends.
    Shell {
        /// The project folder: the shell works on a copy, and changes it only with --apply.
        #[arg(long, value_name = "DIR")]
        workspace: PathBuf,
        /// Make the workspace of DIR, as workroom proposes it, when it has none.
        #[arg(long)]
        init: bool,
        /// The policy file, in TOML. Without it, the default policy.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Apply the changes to the project when the program ends. A file they touched that changed in
        /// the project meanwhile is left out and named (exit code 2); the others are applied.
        #[arg(long)]
        apply: bool,
        /// The program, then its arguments, after --. Without it, sh.
        #[arg(last = true, value_name = "PROGRAM")]
        argv: Vec<OsString>,
    },
    /// Run many commands in one VM sandbox over one copy of the project in DIR, a sandbox session:
    /// each command sees what the ones before it wrote. Standard input has one command per line, as
    /// JSON ({"argv": ["make", "test"]}, with optional dir, env and timeout_ms); standard output has
    /// one JSON event per line: each command's output as it comes, its exit, and at the end of input
    /// the changes and the signed receipt of every command. Always JSON; `ampoule schema` describes
    /// the line (vm_session_command) and the events (vm_session_event).
    Session {
        /// The project folder: the sandbox session copies it, and changes it only with --apply.
        #[arg(long, value_name = "DIR")]
        workspace: PathBuf,
        /// Make the workspace of DIR, as workroom proposes it, when it has none.
        #[arg(long)]
        init: bool,
        /// The policy file, in TOML. Without it, the default policy: the workspace alone, no host,
        /// potion's userland as the root. Standard input carries the commands.
        #[arg(long, value_name = "FILE")]
        policy: Option<PathBuf>,
        /// Allow outbound HTTP/HTTPS requests to this host or wildcard. Repeat for several.
        #[arg(long = "allow-host", value_name = "HOST")]
        allow_hosts: Vec<String>,
        /// Auto-detect Rust, Go, Node and Python toolchains when no policy file is present.
        #[arg(long)]
        auto_detect: bool,
        /// Additional directories to scan for toolchain manifests when `--auto-detect` is used.
        /// Repeat for several; checked in order before `--workspace`.
        #[arg(long = "detect-dir", value_name = "DIR")]
        detect_dirs: Vec<PathBuf>,
        /// Ensure this toolchain is mounted when no policy file is present (`KIND` or
        /// `KIND@VERSION`). Repeat for several.
        #[arg(long = "toolchain", value_name = "TOOL")]
        toolchains: Vec<String>,
        /// Apply the changes of every command to the project at the end of input. A file they touched
        /// that changed in the project meanwhile is left out and named (exit code 2); the others are applied.
        #[arg(long)]
        apply: bool,
        /// Keep the copy at the end of input instead of deleting it; the finished
        /// event gives its id, for `ampoule kept` and a later --kept.
        #[arg(long)]
        keep: bool,
        /// Open the sandbox session on this kept copy instead of a new copy of DIR. DIR is the
        /// project the copy was made from.
        #[arg(long, value_name = "ID")]
        kept: Option<String>,
        /// Show the workspace's seed DIGEST at PATH, relative to the project, read only; what the
        /// commands write there stays in the copy and is never applied. PATH must be one the
        /// project has nothing at, or that the guest is not shown (seed_path_shown). Repeat for
        /// several. Not with --kept or --keep.
        #[arg(long = "seed", value_name = "PATH=DIGEST")]
        seeds: Vec<String>,
    },
}

/// A duration as `--timeout` takes it: a whole number and a unit, `ms`, `s`, `m` or `h`.
fn parse_duration(text: &str) -> Result<Duration, String> {
    let split = text
        .find(|c: char| !c.is_ascii_digit())
        .ok_or_else(|| format!("'{text}' has no unit; use ms, s, m or h"))?;
    let (number, unit) = text.split_at(split);
    let number: u64 = number
        .parse()
        .map_err(|_| format!("'{text}' does not start with a whole number"))?;
    let too_large = || format!("'{text}' exceeds the supported time limit on this system");
    let duration = match unit {
        "ms" => Duration::from_millis(number),
        "s" => Duration::from_secs(number),
        "m" => Duration::from_secs(number.checked_mul(60).ok_or_else(too_large)?),
        "h" => Duration::from_secs(number.checked_mul(3600).ok_or_else(too_large)?),
        _ => return Err(format!("'{unit}' is not a unit; use ms, s, m or h")),
    };
    if duration.is_zero() {
        return Err("a time limit must be more than zero".to_string());
    }
    std::time::Instant::now()
        .checked_add(duration)
        .ok_or_else(too_large)?;
    Ok(duration)
}

#[cfg(feature = "start-profile")]
mod start;

fn main() -> ExitCode {
    #[cfg(feature = "start-profile")]
    start::mark();
    let cli = match Cli::try_parse() {
        Ok(cli) => cli,
        Err(error) => return parse_failure(error, wants_json(std::env::args_os())),
    };
    let as_json = cli.json;
    match run(cli.command, as_json) {
        Ok(answer) => {
            if let Some(report) = &answer.report {
                // Without --json the report is for people, beside the program's own output.
                let _ = io::stderr().write_all(report.as_bytes());
            }
            if answer.json.is_null() {
                // The command wrote its own output as it came (`vm session`).
                return ExitCode::from(answer.exit);
            }
            let status = write_out(&if as_json {
                output::json_text(&answer.json)
            } else {
                answer.text
            });
            // A command that did only some of what it was asked says so in its exit code.
            #[cfg(feature = "start-profile")]
            start::emit();
            if answer.exit != 0 {
                return ExitCode::from(answer.exit);
            }
            status
        }
        Err(error) => {
            report(&error, as_json);
            ExitCode::from(error.exit_code())
        }
    }
}

/// Writes the result. A closed output, as when piped into `head`, is exit code 141, not a crash.
fn write_out(text: &str) -> ExitCode {
    let mut out = io::stdout().lock();
    match out.write_all(text.as_bytes()).and_then(|()| out.flush()) {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) if error.kind() == io::ErrorKind::BrokenPipe => {
            ExitCode::from(EXIT_OUTPUT_CLOSED)
        }
        Err(error) => {
            let _ = writeln!(io::stderr(), "ampoule: could not write the result: {error}");
            ExitCode::from(1)
        }
    }
}

/// One line on standard error: `ampoule: <message>`, or a JSON object with the error's code.
fn report(error: &CliError, as_json: bool) {
    let line = if as_json {
        serde_json::json!({ "error": { "code": error.code(), "message": error.to_string() } })
            .to_string()
    } else {
        format!("ampoule: {error}")
    };
    let _ = writeln!(io::stderr(), "{line}");
}

/// Whether `--json` appears before `--` on the command line. Read from the arguments, not from
/// clap, so a usage error is reported as JSON even when clap cannot make sense of the rest.
fn wants_json(args: impl Iterator<Item = OsString>) -> bool {
    args.skip(1)
        .take_while(|arg| arg != "--")
        .any(|arg| arg == "--json")
}

/// Help and the version go to standard output with exit code 0. A usage error is reported like any
/// other error: one line, exit code 2.
fn parse_failure(error: clap::Error, as_json: bool) -> ExitCode {
    use clap::error::ErrorKind;
    match error.kind() {
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion => write_out(&error.to_string()),
        kind => {
            let rendered = error.to_string();
            let first = rendered
                .lines()
                .next()
                .unwrap_or("")
                .trim_start_matches("error:")
                .trim();
            let message = if kind == ErrorKind::DisplayHelpOnMissingArgumentOrSubcommand
                || first.is_empty()
            {
                "a command is needed; see --help".to_string()
            } else {
                format!("{first}; see --help")
            };
            report(&CliError::Usage(message), as_json);
            ExitCode::from(2)
        }
    }
}

/// A flag that Ctrl-C sets, so a wait ends and stops what it waits for.
fn interrupt_flag() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let set = flag.clone();
    if let Err(error) = ctrlc::set_handler(move || set.store(true, Ordering::SeqCst)) {
        let _ = writeln!(
            io::stderr(),
            "ampoule: warning: Ctrl-C cannot be handled ({error}); an interrupt may leave the program running"
        );
    }
    flag
}

fn run(command: Command, as_json: bool) -> Result<output::Answer, CliError> {
    match command {
        Command::Run {
            workspace,
            policy,
            allow_hosts,
            secrets,
            no_detect,
            timeout,
            apply,
            keep,
            seeds,
            argv,
        } => {
            #[cfg(unix)]
            {
                vm::quick_run(
                    vm::QuickRunArgs {
                        workspace,
                        policy,
                        allow_hosts,
                        secrets,
                        no_detect,
                        timeout,
                        apply,
                        keep,
                        seeds,
                        argv,
                    },
                    interrupt_flag(),
                    as_json,
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (
                    workspace,
                    policy,
                    allow_hosts,
                    secrets,
                    no_detect,
                    timeout,
                    apply,
                    keep,
                    seeds,
                    argv,
                    as_json,
                );
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Exec {
            dir,
            allow_hosts,
            no_seed,
            no_condense,
            require_policy,
            data_dir,
            command,
        } => exec::run(
            exec::Args {
                dir,
                allow_hosts,
                no_seed,
                no_condense,
                require_policy,
                data_dir,
                command,
            },
            as_json,
        ),
        Command::Diff {
            id,
            workspace,
            stat,
            paths,
        } => {
            #[cfg(unix)]
            {
                kept::diff(id, workspace, stat, paths)
            }
            #[cfg(not(unix))]
            {
                let _ = (id, workspace, stat, paths);
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Apply {
            review,
            id,
            workspace,
            yes: _,
            paths,
        } => {
            #[cfg(unix)]
            {
                kept::quick_apply(id, workspace, paths, review)
            }
            #[cfg(not(unix))]
            {
                let _ = (review, id, workspace, paths);
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Discard {
            review,
            id,
            workspace,
            yes: _,
            paths,
        } => {
            #[cfg(unix)]
            {
                kept::quick_discard(id, workspace, paths, review)
            }
            #[cfg(not(unix))]
            {
                let _ = (review, id, workspace, paths);
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Session { command } => {
            #[cfg(unix)]
            {
                match command {
                    SessionCommand::Checkpoint {
                        name,
                        id,
                        workspace,
                    } => kept::session_checkpoint(name, id, workspace),
                    SessionCommand::Checkpoints { id, workspace } => {
                        kept::session_checkpoints(id, workspace)
                    }
                    SessionCommand::Rewind {
                        name,
                        id,
                        workspace,
                    } => kept::session_rewind(name, id, workspace),
                    SessionCommand::Run {
                        id,
                        workspace,
                        policy,
                        allow_hosts,
                        secrets,
                        no_detect,
                        timeout,
                        argv,
                    } => vm::session_run(
                        id,
                        vm::ZeroConfigVmArgs {
                            workspace,
                            policy,
                            allow_hosts,
                            secrets,
                            no_detect,
                            timeout,
                            argv,
                        },
                        interrupt_flag(),
                        as_json,
                    ),
                }
            }
            #[cfg(not(unix))]
            {
                let _ = (command, as_json);
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Swarm {
            workspace,
            policy,
            allow_hosts,
            secrets,
            no_detect,
            writable,
            timeout,
            inputs,
            inputs_file,
            max_in_flight,
            cooldown,
            argv,
        } => {
            #[cfg(unix)]
            {
                let wave = match (max_in_flight, cooldown) {
                    (None, None) => None,
                    (None, Some(_)) => {
                        return Err(CliError::Usage(
                            "--cooldown requires --max-in-flight".to_string(),
                        ));
                    }
                    (Some(cap), cd) => {
                        let Some(wave) =
                            poet_sandbox::SwarmWave::new(cap, cd.unwrap_or(Duration::ZERO))
                        else {
                            return Err(CliError::Usage(
                                "--max-in-flight must be at least 1".to_string(),
                            ));
                        };
                        Some(wave)
                    }
                };
                vm::swarm_cmd(
                    vm::ZeroConfigVmArgs {
                        workspace,
                        policy,
                        allow_hosts,
                        secrets,
                        no_detect,
                        timeout,
                        argv,
                    },
                    writable,
                    inputs,
                    inputs_file,
                    wave,
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (
                    workspace,
                    policy,
                    allow_hosts,
                    secrets,
                    no_detect,
                    writable,
                    timeout,
                    inputs,
                    inputs_file,
                    max_in_flight,
                    cooldown,
                    argv,
                );
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Fork {
            workspace,
            policy,
            allow_hosts,
            secrets,
            no_detect,
            writable,
            timeout,
            priority,
            call,
            actual,
            argv,
        } => {
            #[cfg(unix)]
            {
                let priority = if priority == "utility" {
                    poet_sandbox::ClonePriority::Utility
                } else {
                    poet_sandbox::ClonePriority::Background
                };
                vm::fork_cmd(
                    vm::ZeroConfigVmArgs {
                        workspace,
                        policy,
                        allow_hosts,
                        secrets,
                        no_detect,
                        timeout,
                        argv,
                    },
                    writable,
                    call,
                    actual,
                    priority,
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (
                    workspace,
                    policy,
                    allow_hosts,
                    secrets,
                    no_detect,
                    writable,
                    timeout,
                    priority,
                    call,
                    actual,
                    argv,
                );
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Ready {
            backend,
            dir,
            policy,
        } => readiness::inspect(&backend, &dir, policy.as_deref()),
        Command::Schema => {
            let document = schema::document();
            Ok(output::Answer {
                exit: 0,
                text: output::json_text(&document),
                report: None,
                json: document,
            })
        }
        Command::Vm {
            command:
                VmCommand::Run {
                    workspace,
                    init,
                    policy,
                    timeout,
                    apply,
                    seeds,
                    argv,
                },
        } => {
            #[cfg(unix)]
            {
                vm::run(
                    vm::Args {
                        workspace,
                        init,
                        policy,
                        timeout,
                        apply,
                        seeds,
                        argv,
                    },
                    interrupt_flag(),
                    as_json,
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (
                    workspace, init, policy, timeout, apply, seeds, argv, as_json,
                );
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Vm {
            command:
                VmCommand::Session {
                    workspace,
                    init,
                    policy,
                    allow_hosts,
                    auto_detect,
                    detect_dirs,
                    toolchains,
                    apply,
                    keep,
                    kept,
                    seeds,
                },
        } => {
            #[cfg(unix)]
            {
                vm::session(
                    vm::SessionArgs {
                        workspace,
                        init,
                        policy,
                        allow_hosts,
                        auto_detect,
                        detect_dirs,
                        toolchains,
                        apply,
                        keep,
                        kept,
                        seeds,
                    },
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (
                    workspace,
                    init,
                    policy,
                    allow_hosts,
                    auto_detect,
                    detect_dirs,
                    toolchains,
                    apply,
                    keep,
                    kept,
                    seeds,
                );
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Vm {
            command:
                VmCommand::Shell {
                    workspace,
                    init,
                    policy,
                    apply,
                    argv,
                },
        } => {
            #[cfg(unix)]
            {
                vm::shell(
                    vm::ShellArgs {
                        workspace,
                        init,
                        policy,
                        apply,
                        argv,
                    },
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (workspace, init, policy, apply, argv);
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Native {
            command:
                NativeCommand::Run {
                    folder,
                    files,
                    read_only,
                    listen,
                    socket,
                    gpu,
                    argv,
                },
        } => native::run(
            native::Args {
                folder,
                files,
                read_only,
                listen,
                socket,
                gpu,
                argv,
            },
            interrupt_flag(),
        ),
        Command::Receipt {
            command: ReceiptCommand::Verify { file },
        } => receipt::verify(file),
        Command::Receipt {
            command: ReceiptCommand::Key,
        } => receipt::show_key(),
        Command::Kept { command } => {
            #[cfg(unix)]
            {
                kept::run(match command {
                    KeptCommand::List => kept::Action::List,
                    KeptCommand::Show { id } => kept::Action::Show { id },
                    KeptCommand::Apply {
                        id,
                        paths,
                        yes,
                        review,
                    } => kept::Action::Apply {
                        id,
                        paths,
                        yes,
                        review,
                    },
                    KeptCommand::Discard {
                        id,
                        paths,
                        yes,
                        review,
                    } => kept::Action::Discard {
                        id,
                        paths,
                        yes,
                        review,
                    },
                    KeptCommand::Delete { id, yes, review } => {
                        kept::Action::Delete { id, yes, review }
                    }
                    KeptCommand::Patch { id, paths, out } => kept::Action::Patch { id, paths, out },
                    KeptCommand::Branch { id, name } => kept::Action::Branch { id, name },
                })
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Seed { command } => {
            #[cfg(unix)]
            {
                seed::run(match command {
                    SeedCommand::Make {
                        kept,
                        path,
                        only,
                        label,
                    } => seed::Action::Make {
                        kept,
                        path,
                        only,
                        label,
                    },
                    SeedCommand::List { workspace } => seed::Action::List { workspace },
                    SeedCommand::Delete {
                        digest,
                        workspace,
                        yes,
                    } => seed::Action::Delete {
                        digest,
                        workspace,
                        yes,
                    },
                })
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Policy { command } => {
            #[cfg(unix)]
            {
                match command {
                    PolicyCommand::Init { workspace, init } => vm::policy_init(workspace, init),
                    PolicyCommand::Path { workspace } => vm::policy_path(workspace),
                }
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Secret { command } => {
            #[cfg(unix)]
            {
                match command {
                    SecretCommand::Set { name, workspace } => secret::set(name, workspace),
                    SecretCommand::Delete {
                        name,
                        workspace,
                        yes,
                    } => secret::delete(name, workspace, yes),
                }
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
        Command::Toolchain {
            command: ToolchainCommand::Lock { policy, refs },
        } => {
            #[cfg(unix)]
            {
                toolchain::lock(toolchain::LockArgs { policy, refs }, interrupt_flag())
            }
            #[cfg(not(unix))]
            {
                let _ = (policy, refs);
                Err(CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
                    reason: "the VM sandbox is Unix only so far (ADR p34v)",
                }))
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    /// Every command the start-here text shows parses: its command names and its flags exist.
    #[test]
    fn the_start_here_text_shows_real_commands() {
        let commands: Vec<&str> = START_HERE
            .lines()
            .filter(|line| line.trim_start().starts_with("poet-sandbox "))
            // A command ends where its explanation begins: after two spaces.
            .map(|line| line.trim_start().split("  ").next().unwrap())
            .collect();
        assert!(commands.len() >= 2, "{commands:?}");
        for command in commands {
            let parsed = Cli::command().try_get_matches_from(command.split_whitespace());
            assert!(parsed.is_ok(), "'{command}' does not parse: {parsed:?}");
        }
    }

    /// The start-here text names both sandboxes, each with what it gives and what it gives up
    ///.
    #[test]
    fn the_start_here_text_names_both_sandboxes_with_their_trade_off() {
        let vm = START_HERE.find("the VM sandbox").expect("the VM sandbox");
        let native = START_HERE
            .find("the native sandbox")
            .expect("the native sandbox");
        assert!(START_HERE[vm..native].contains("no GPU"), "{START_HERE}");
        assert!(START_HERE[native..].contains("the GPU"), "{START_HERE}");
        assert!(
            START_HERE[native..].contains("no network out"),
            "{START_HERE}"
        );
    }

    #[test]
    fn the_root_help_ends_with_the_start_here_text() {
        let help = Cli::command().render_long_help().to_string();
        assert!(help.contains("Start here"), "{help}");
        assert!(help.trim_end().ends_with("every error code."), "{help}");
    }

    /// Every command and flag has help text.
    #[test]
    fn every_command_and_argument_has_help_text() {
        fn check(command: &clap::Command, path: &str) {
            assert!(
                command.get_about().is_some(),
                "command '{path}' has no help text"
            );
            for arg in command.get_arguments() {
                let id = arg.get_id().as_str();
                if id == "help" || id == "version" {
                    continue;
                }
                assert!(arg.get_help().is_some(), "'{path} {id}' has no help text");
            }
            for sub in command.get_subcommands() {
                check(sub, &format!("{path} {}", sub.get_name()));
            }
        }
        check(&Cli::command(), "ampoule");
    }

    #[test]
    fn the_command_definition_is_valid() {
        Cli::command().debug_assert();
    }

    #[test]
    fn a_time_limit_is_a_whole_number_and_a_unit() {
        assert_eq!(parse_duration("500ms"), Ok(Duration::from_millis(500)));
        assert_eq!(parse_duration("2s"), Ok(Duration::from_secs(2)));
        assert_eq!(parse_duration("10m"), Ok(Duration::from_secs(600)));
        assert_eq!(parse_duration("1h"), Ok(Duration::from_secs(3600)));
        for unit in ["m", "h"] {
            let scale = if unit == "m" { 60 } else { 3600 };
            let overflow = u64::MAX / scale + 1;
            assert!(parse_duration(&format!("{overflow}{unit}")).is_err());
        }
        let largest = Duration::from_secs(u64::MAX);
        assert_eq!(
            parse_duration(&format!("{}s", u64::MAX)).is_ok(),
            std::time::Instant::now().checked_add(largest).is_some()
        );
        for wrong in ["10", "m", "1.5s", "10d", "0s", "-1s", ""] {
            assert!(parse_duration(wrong).is_err(), "{wrong}");
        }
    }

    #[test]
    fn json_is_wanted_only_before_the_programs_arguments() {
        let args = |items: &[&str]| items.iter().map(OsString::from).collect::<Vec<_>>();
        assert!(wants_json(
            args(&["ampoule", "--json", "vm", "run", "--", "x"]).into_iter()
        ));
        assert!(!wants_json(
            args(&["ampoule", "vm", "run", "--", "x", "--json"]).into_iter()
        ));
    }
}
