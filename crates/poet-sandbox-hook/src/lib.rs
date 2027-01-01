//! Coding-agent integration for poet-sandbox (ADR xrt9): PreToolUse hook, compound shell execution,
//! automatic read-only build seeds for Rust, Go, Node and Python, hook installer and MCP stdio
//! server.
//!
//! All domain rules operate through [`Host`] so hook classification, multi-language seeding, patch
//! filtering, installation and MCP JSON-RPC handling are tested deterministically with a fake host.
#![warn(missing_docs)]

mod config;
mod error;
mod hook;
pub mod host;
pub mod install;
pub mod mcp;
mod patch;
mod report;
mod runner;
pub mod seed;
pub mod shell;

use std::path::PathBuf;

pub use config::{Config, CONFIG_FILE};
pub use error::{Error, EXIT_NOT_STARTED, EXIT_SANDBOX_FAILED, EXIT_TIMED_OUT};
pub use hook::{
    decide, guest_dir, hook_answer, parse_hook_input, resolve_command_target, resolve_leading_cd,
    HookCall, HookProtocol, Pass, TargetResolution, Verdict,
};
pub use patch::filter_patch;
pub use report::{report_json, report_text, schema};
pub use runner::{
    run, Counts, Exit, Finished, Host, PolicyState, RunReport, RunRequest, Seed, SeedEntry,
    SeedMount, SeedRequest, SeedStatus, SessionEvent, SessionRequest, Stream,
};
pub use shell::{join_command_args, shell_quote};

/// Default data directory (`$HOME/.chrysopoet/poet-sandbox-hook`) storing patches, receipts and seed
/// failure markers.
pub fn default_data_dir() -> Result<PathBuf, Error> {
    let home = std::env::var_os("HOME").ok_or_else(|| Error::Usage("HOME is not set".into()))?;
    Ok(PathBuf::from(home)
        .join(".chrysopoet")
        .join("poet-sandbox-hook"))
}

/// Resolves an optional helper binary from environment variables (returning `None` if set to
/// `"off"`) or falls back to locating `name` on `PATH`.
pub fn find_program(variables: &[&str], name: &str) -> Option<PathBuf> {
    for variable in variables {
        if let Some(v) = std::env::var_os(variable) {
            if v == "off" {
                return None;
            }
            if !v.is_empty() {
                return Some(PathBuf::from(v));
            }
        }
    }
    std::env::var_os("PATH").and_then(|paths| {
        std::env::split_paths(&paths)
            .map(|dir| dir.join(name))
            .find(|p| p.is_file())
    })
}
