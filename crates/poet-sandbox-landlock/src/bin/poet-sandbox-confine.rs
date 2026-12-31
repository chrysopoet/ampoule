//! `poet-sandbox-confine [--require-abi N] [--exec PATH]... [--read PATH]... [--write PATH]...
//! [--device PATH]... [--listen] -- PROGRAM [ARGS...]`: the Linux helper of the native sandbox
//!. It confines itself with Landlock (ABI 6 at least, every restriction a hard
//! requirement) and seccomp, then becomes `PROGRAM`, which keeps them. It runs nothing (exit 125)
//! unless every restriction is in force; 126 when the program cannot be started; 2 for a wrong
//! command line.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let policy = match poet_sandbox_landlock::helper::Policy::parse(&args) {
        Ok(policy) => policy,
        Err(message) => {
            eprintln!("poet-sandbox-confine: {message}");
            return ExitCode::from(2);
        }
    };
    if let Err(message) = poet_sandbox_landlock::helper::confine(&policy) {
        eprintln!(
            "poet-sandbox-confine: not confined ({message}); refusing to run {}",
            policy.program
        );
        return ExitCode::from(125);
    }
    let error = poet_sandbox_landlock::helper::become_program(&policy);
    eprintln!("poet-sandbox-confine: start {}: {error}", policy.program);
    ExitCode::from(126)
}
