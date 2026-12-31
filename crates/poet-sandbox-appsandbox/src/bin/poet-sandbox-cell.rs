//! `poet-sandbox-cell --denied HOME -- PROGRAM [ARGS...]`: the App Sandbox helper of poet-sandbox.
//! It runs nothing unless it is confined: a listing of `HOME`, the user's real home folder, must be
//! refused. Then it becomes `PROGRAM`, which keeps its sandbox. Exit 125 when it is not confined,
//! 126 when the program cannot be started, 2 for a wrong command line.

use std::process::{Command, ExitCode};

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (home, program, rest) = match args.as_slice() {
        [flag, home, dashes, program, rest @ ..] if flag == "--denied" && dashes == "--" => {
            (home, program, rest)
        }
        _ => {
            eprintln!(
                "poet-sandbox-cell: usage: poet-sandbox-cell --denied HOME -- PROGRAM [ARGS...]"
            );
            return ExitCode::from(2);
        }
    };
    match std::fs::read_dir(home) {
        Err(error) if error.kind() == std::io::ErrorKind::PermissionDenied => {}
        _ => {
            eprintln!(
                "poet-sandbox-cell: not confined by the App Sandbox; refusing to run {program}"
            );
            return ExitCode::from(125);
        }
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let error = Command::new(program).args(rest).exec();
        eprintln!("poet-sandbox-cell: start {program}: {error}");
        ExitCode::from(126)
    }
    #[cfg(not(unix))]
    {
        let _ = (Command::new(program), rest);
        eprintln!("poet-sandbox-cell: the App Sandbox is macOS only");
        ExitCode::from(126)
    }
}
