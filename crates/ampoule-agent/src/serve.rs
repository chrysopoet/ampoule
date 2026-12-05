//! Answering requests on one connection.

use std::io::{Read, Write};
use std::os::fd::AsFd;
use std::sync::Mutex;

use ampoule_wire::{read_request, write_response, Request, Response, WireError};

use crate::{check, run};

/// The identity of this build of the agent, which the start checks compare with the one expected.
pub const BUILD: &str = concat!("ampoule-agent ", env!("CARGO_PKG_VERSION"));

/// Serves requests from `from` until the connection ends cleanly, answering on `to`. Requests are
/// answered one at a time, in order. A request that cannot be read ends the connection with its
/// error, since nothing after it can be trusted to be a frame.
///
/// While a command runs the host sends nothing on its connection, so the agent watches `from`: when
/// the connection ends, as at a time limit or an interruption, or anything arrives, the command's
/// process group is killed (ADR 0027).
pub fn serve(
    from: &mut (impl Read + AsFd + Send),
    to: &mut (impl Write + Send),
) -> Result<(), WireError> {
    let to = Mutex::new(to);
    while let Some(request) = read_request(from)? {
        match request {
            Request::Ping => write_response(&mut **lock(&to), &Response::Pong)?,
            Request::Check => {
                let checks = check::read(BUILD).map_err(WireError::Io)?;
                write_response(&mut **lock(&to), &Response::Checked(checks))?
            }
            Request::Run(request) => run::run(&request, &to, from.as_fd())?,
            Request::Terminal { run, rows, cols } => {
                // A terminal run is the last request of its connection (ADR 0036).
                return run::terminal(&run, rows, cols, &to, from);
            }
            // Input and sizes belong to a terminal run, and come only while one runs.
            Request::Input(_) | Request::Resize { .. } => return Err(WireError::Malformed),
        }
    }
    Ok(())
}

fn lock<'a, W>(to: &'a Mutex<W>) -> std::sync::MutexGuard<'a, W> {
    to.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}
