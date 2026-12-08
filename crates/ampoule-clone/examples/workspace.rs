//! Measures one workspace's life on this machine, for ledgerbook (ADR 0013): the clone (the copy and
//! the two snapshots it takes), the changes, and the removal. Prints one run in the form
//! `ledgerbook record` reads, with each phase in milliseconds.
//!
//! ```sh
//! cargo build --release -p ampoule-clone --examples
//! ledgerbook run -- target/release/examples/workspace SOURCE COPIES
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use ampoule_clone::DiskCloner;
use ampoule_sandbox::Cloner;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [source, copies] = args.as_slice() else {
        eprintln!("workspace: usage: workspace SOURCE COPIES");
        return ExitCode::from(2);
    };
    let cloner = DiskCloner::new(PathBuf::from(copies));
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1000.0;
    let started = Instant::now();
    let workspace = match cloner.clone_workspace(&PathBuf::from(source)) {
        Ok(workspace) => workspace,
        Err(error) => {
            eprintln!("workspace: {error}");
            return ExitCode::from(1);
        }
    };
    let clone = ms(started);
    let started = Instant::now();
    let changes = workspace.changes().map(|changes| changes.is_empty());
    let read = ms(started);
    let started = Instant::now();
    let removed = workspace.discard();
    let discard = ms(started);
    if !matches!(changes, Ok(true)) || removed.is_err() {
        eprintln!("workspace: the copy changed or could not be removed");
        return ExitCode::from(1);
    }
    let number = |name: &str, value: f64| {
        format!(
            r#"{{"name":"{name}","kind":"number","value":{value:.3},"unit":"ms","better":"lower"}}"#
        )
    };
    println!(
        r#"{{"measurement":"workspace-phases","observations":[{},{},{}]}}"#,
        number("clone", clone),
        number("changes", read),
        number("discard", discard)
    );
    ExitCode::SUCCESS
}
