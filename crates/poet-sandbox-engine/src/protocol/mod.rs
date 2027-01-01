//! What the host tells the runner, and how the runner answers. The runner is a program of its own,
//! so its command line, its exit codes and its answers are its interface (ADR nbn5).
//!
//! The host asks with the wire's requests (`Ping`, `Check`, `Run`) over the guest's Unix socket,
//! and with two of the runner's own ([`Asked`]): keep a command for clones, and run a clone. The
//! runner answers each in one frame of the wire's form: a kind byte, then the kind's fields. A run's
//! output comes first, in [`Answer::Output`] frames as the command writes it, then its end.
//!
//! A runner holds a world (`--root`), or one clone of a kept command (`--clone`), as its command
//! line says ([`RunnerLine`]).

mod args;
mod read_ahead;
#[cfg(test)]
mod tests;
mod wire;

use std::path::{Path, PathBuf};

use poet_sandbox::OUTPUT_LIMIT;

pub use args::{CloneArgs, DiskArg, GrantArg, OverlayArg, RunnerArgs, RunnerLine, SeedArg};
pub use read_ahead::{
    read_read_ahead_file, write_read_ahead_file, ReadAheadRange, ReadAheadTarget,
    DEFAULT_MAX_PARALLEL_READ_AHEAD, DEFAULT_READ_AHEAD_MAX_GAP_BYTES,
};
#[cfg(unix)]
pub use wire::{read_asked, write_asked, Asked};
pub use wire::{Answer, AnswerError, End};

/// The number of the runner's command line and answers. Any change that a runner built before it
/// would not accept raises it. The host sends it first, and a runner with another number refuses.
pub const PROTOCOL: u32 = 15;
/// The runner's command line was wrong.
pub const EXIT_USAGE: i32 = 2;
/// This system has no poet-vm platform: poet-vm runs on macOS on Apple silicon.
pub const EXIT_NO_PLATFORM: i32 = 3;
/// The runner could not make the world: the platform refused, or the image could not be packed.
pub const EXIT_FAILED: i32 = 4;
/// The host sent another [`PROTOCOL`]. The runner's standard error is then its own number, alone.
pub const EXIT_PROTOCOL: i32 = 5;
/// The running process lacks permission to use Hypervisor.framework.
pub const EXIT_ENTITLEMENT: i32 = 6;

/// The most bytes of one answer: both streams at their limit, and room for the rest.
pub const ANSWER_LIMIT: usize = 2 * OUTPUT_LIMIT + (64 << 10);

/// The most bytes of one [`Answer::Output`].
pub const OUTPUT_PIECE: usize = 64 << 10;

/// The most bytes of a clone's standard input.
pub const INPUT_LIMIT: usize = 16 << 20;

/// The protocol number a command line starts with, or `None` when it does not start with one.
pub fn protocol_of_line(words: &[String]) -> Option<u32> {
    match words {
        [flag, number, ..] if flag == "--protocol" => number.parse().ok(),
        _ => None,
    }
}

/// The number a runner prints on standard error when it exits with [`EXIT_PROTOCOL`], or `None`
/// when that is anything but a number.
pub fn protocol_of_runner(output: &[u8]) -> Option<u32> {
    std::str::from_utf8(output).ok()?.trim().parse().ok()
}

/// The files of the world kept as `number` in a runner's scratch folder `scratch`: its state and
/// its image.
pub fn kept_files(scratch: &Path, number: u32) -> (PathBuf, PathBuf) {
    (
        scratch.join(format!("kept-{number}.state")),
        scratch.join(format!("kept-{number}.img")),
    )
}

/// What `poet-sandbox-vm-runner --help` prints, built from the constants so it cannot drift.
pub fn help() -> String {
    format!(
        "poet-sandbox-vm-runner runs the commands of one poet-sandbox guest in poet-vm's process VM.\n\
         \n\
         Usage: poet-sandbox-vm-runner --protocol {PROTOCOL} --socket PATH --scratch DIR --root DIR\n\
         \x20                             [--root-image IMAGE] [--grant HOST GUEST ro|rw]... [--disk IMAGE GUEST]...\n\
         \x20                             [--overlay TARGET LOWER UPPER [--review PATTERN]... [--skip PATTERN]...\n\
         \x20                              [--skip-ignored] [--seed IMAGE PATH]...]\n\
         \x20                             [--memory-mib MIB] [--cpus N] [--read-ahead PATH]\n\
         \x20      poet-sandbox-vm-runner --protocol {PROTOCOL} --socket PATH --clone STATE --image IMAGE\n\
         \x20                             [--shared IMAGE]... [--priority normal|utility|background]\n\
         \x20                             [--read-ahead PATH]\n\
         \n\
         It packs the root folder, each grant at its guest path, and the contents of each disk's\n\
         layer image IMAGE at its guest path, read-only, into one layer image in DIR, whose files\n\
         stay in the disks' images, shared. With --root-image the root folder lies over that layer\n\
         image, shared too, in overlayfs's form: its writes and removals go to the root folder.\n\
         then answers the host on the Unix socket PATH, a command at a time; a command it is asked to\n\
         keep is kept in DIR. With --overlay the world sees at TARGET the grant at LOWER under the\n\
         folder UPPER, a guest path under a read-write grant, and its changes there are written to\n\
         UPPER in overlayfs's form; the grants that hold LOWER and UPPER are not shown. Of LOWER\n\
         it hides skipped paths. --skip-ignored hides ignored paths outside review too.\n\
         Unless reviewed it also hides ignored tagged caches, __pycache__,\n\
         target beside Cargo.toml and .venv with pyvenv.cfg. With --seed it sees the contents of\n\
         the layer image IMAGE, read-only, at PATH under TARGET, a relative path, its changes there\n\
         written to UPPER at PATH in overlayfs's form. A world uses at most MIB MiB of memory, and is told of at most N\n\
         processors. With --clone it runs one clone of the command kept in STATE, over the\n\
         layer image IMAGE it was kept with, when the host sends its input, its processors at\n\
         --priority against other work (normal by default; background runs on what the machine has\n\
         spare). It must be signed with\n\
         the hypervisor entitlement on macOS.\n\
         \n\
         Exit codes: {EXIT_USAGE} the command line was wrong; {EXIT_NO_PLATFORM} this system has no poet-vm \
         platform;\n\
         {EXIT_FAILED} the world could not be made; {EXIT_PROTOCOL} another protocol (standard error is the \
         runner's number); {EXIT_ENTITLEMENT} missing com.apple.security.hypervisor entitlement.\n"
    )
}
