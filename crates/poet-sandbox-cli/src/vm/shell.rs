//! Interactive terminal VM sessions (`poet-sandbox vm shell`).

use std::ffi::OsString;
use std::io::{self, IsTerminal, Read, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;

use poet_sandbox::{GuestCommand, OutputSink};
use serde_json::json;

use crate::error::CliError;
use crate::output::Answer;

use super::{
    apply_run, changes, document, ended, here, policy_line, prepare, refusal_exit, refused_line,
    session_policy, usage_text,
};

/// How often the window's size is looked at while a shell runs.
const SIZE_POLL: Duration = Duration::from_millis(200);

/// What `vm shell` was given.
pub struct ShellArgs {
    /// The project folder.
    pub workspace: PathBuf,
    /// Whether to make the workspace of the folder when it has none.
    pub init: bool,
    /// The policy file, or `None` for the default policy.
    pub policy: Option<PathBuf>,
    /// Whether to apply the changes at the end.
    pub apply: bool,
    /// The program and its arguments; `sh` when empty.
    pub argv: Vec<OsString>,
}

/// The terminal in raw mode while this lives: keys go to the guest as they are typed, Ctrl-C too.
/// Dropping it puts the terminal back as it was.
struct RawMode {
    original: rustix::termios::Termios,
}

impl RawMode {
    fn enter() -> io::Result<RawMode> {
        let stdin = io::stdin();
        let original = rustix::termios::tcgetattr(&stdin)?;
        let mut raw = original.clone();
        raw.make_raw();
        rustix::termios::tcsetattr(&stdin, rustix::termios::OptionalActions::Now, &raw)?;
        Ok(RawMode { original })
    }
}

impl Drop for RawMode {
    fn drop(&mut self) {
        let _ = rustix::termios::tcsetattr(
            io::stdin(),
            rustix::termios::OptionalActions::Now,
            &self.original,
        );
    }
}

/// The size of the terminal on standard output, as rows and columns; 24 by 80 when it gives none.
fn window_size() -> (u16, u16) {
    match rustix::termios::tcgetwinsize(io::stdout()) {
        Ok(size) if size.ws_row > 0 && size.ws_col > 0 => (size.ws_row, size.ws_col),
        _ => (24, 80),
    }
}

/// Runs a program on a terminal in the VM sandbox, with the user's terminal attached:
/// keys and window sizes go to the guest, what it shows comes back. The changes and the receipt are
/// as for `vm run`.
pub fn shell(args: ShellArgs, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    if !(io::stdin().is_terminal() && io::stdout().is_terminal()) {
        return Err(CliError::Usage(
            "vm shell needs a terminal on standard input and output; for a script, use vm session"
                .to_string(),
        ));
    }
    let vm = here(interrupted.clone())?;
    let (source, file) = session_policy(&vm, &args.policy, &args.workspace)?;
    let mut prepared = prepare(&vm, &args.workspace, args.init, file, &source, vec![])?;
    prepared.use_terminal();
    let argv = if args.argv.is_empty() {
        vec![OsString::from("sh")]
    } else {
        args.argv.clone()
    };
    let term = std::env::var_os("TERM").unwrap_or_else(|| "xterm-256color".into());
    {
        let rules = prepared.request().rules.clone();
        let mut opened = vm.open(prepared)?;
        let session = opened.session();
        let (rows, cols) = window_size();
        let (events, receiver) = std::sync::mpsc::channel();
        let command = GuestCommand {
            argv,
            env: vec![("TERM".into(), term)],
            output: Some(OutputSink::new(|_, data| {
                let mut out = io::stdout().lock();
                let _ = out.write_all(data);
                let _ = out.flush();
            })),
            ..GuestCommand::default()
        };
        let done = Arc::new(AtomicBool::new(false));
        let raw =
            RawMode::enter().map_err(|e| CliError::Data(poet_sandbox_data::DataError::Io(e)))?;
        {
            // Keys as they are typed. The thread ends with the process: a read of standard input
            // cannot be called off.
            let events = events.clone();
            std::thread::spawn(move || {
                let mut buffer = [0u8; 1024];
                loop {
                    match io::stdin().lock().read(&mut buffer) {
                        Ok(0) | Err(_) => return,
                        Ok(n) => {
                            if events
                                .send(poet_sandbox::TerminalEvent::Input(buffer[..n].to_vec()))
                                .is_err()
                            {
                                return;
                            }
                        }
                    }
                }
            });
        }
        let sizes = {
            let (events, done) = (events.clone(), done.clone());
            std::thread::spawn(move || {
                let mut last = (rows, cols);
                while !done.load(Ordering::SeqCst) {
                    std::thread::sleep(SIZE_POLL);
                    let now = window_size();
                    if now != last {
                        last = now;
                        let resize = poet_sandbox::TerminalEvent::Resize {
                            rows: now.0,
                            cols: now.1,
                        };
                        if events.send(resize).is_err() {
                            return;
                        }
                    }
                }
            })
        };
        drop(events);
        let outcome = session.terminal(command, rows, cols, receiver);
        done.store(true, Ordering::SeqCst);
        let _ = sizes.join();
        drop(raw);
        let outcome = outcome?;
        let mut run = opened.finish()?;
        // Each path is written on its own: a refused one is named and the command exits 2.
        let refused = if args.apply {
            apply_run(&mut run)?
        } else {
            Vec::new()
        };
        let applied = args.apply && refused.is_empty();
        let line = policy_line(&rules, &run.receipt.decisions);
        let mut report = format!(
            "\npoet-sandbox: {}; changes: {}; {}; {}\n",
            ended(&outcome.exit),
            changes(&run.receipt),
            if applied {
                "applied to the project"
            } else if refused.is_empty() {
                "not applied"
            } else {
                "applied in part"
            },
            usage_text(&run.usage)
        );
        if let Some(line) = &line {
            report.push_str(&format!(
                "poet-sandbox: requests to hosts the policy does not allow were refused; to allow them, put this line in the policy: {line}\n"
            ));
        }
        report.push_str(&refused_line(&refused));
        let mut json = document(Some(&outcome), &run, applied, &vm)?;
        json["policy_line"] = json!(line);
        Ok(Answer {
            exit: refusal_exit(&refused),
            text: String::new(),
            report: Some(report),
            json,
        })
    }
}
