//! `ampoule-confine [--require-abi N] [--exec PATH]... [--read PATH]... [--write PATH]...
//! [--device PATH]... [--listen] -- PROGRAM [ARGS...]`: the Linux helper of the native sandbox
//! (ADR 0015). It confines itself with Landlock (ABI 6 at least, every restriction a hard
//! requirement) and seccomp, then becomes `PROGRAM`, which keeps them. It runs nothing (exit 125)
//! unless every restriction is in force; 126 when the program cannot be started; 2 for a wrong
//! command line.

use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let policy = match ampoule_landlock::helper::Policy::parse(&args) {
        Ok(policy) => policy,
        Err(message) => {
            eprintln!("ampoule-confine: {message}");
            return ExitCode::from(2);
        }
    };
    if let Err(message) = ampoule_landlock::helper::confine(&policy) {
        eprintln!(
            "ampoule-confine: not confined ({message}); refusing to run {}",
            policy.program
        );
        return ExitCode::from(125);
    }
    let error = ampoule_landlock::helper::become_program(&policy);
    eprintln!("ampoule-confine: start {}: {error}", policy.program);
    ExitCode::from(126)
}
