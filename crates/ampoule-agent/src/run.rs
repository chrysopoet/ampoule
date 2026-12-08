//! Running one command and streaming its output.

use std::ffi::OsString;
use std::io::{self, Read, Write};
use std::os::fd::{AsFd, BorrowedFd};
use std::os::unix::ffi::OsStringExt;
use std::os::unix::process::ExitStatusExt;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::thread;

use ampoule_wire::{write_response, Exit, Refusal, Response, RunRequest, Stream, WireError};

use crate::sys;

/// How much output goes in one frame.
const CHUNK: usize = 16 * 1024;

/// Runs the command of `request`, and streams its output and its exit on `to`. When `connection`
/// ends, or anything arrives on it, the command's group is killed (ADR 0021).
pub(crate) fn run<W: Write + Send>(
    request: &RunRequest,
    to: &Mutex<&mut W>,
    connection: BorrowedFd<'_>,
) -> Result<(), WireError> {
    let send = |response: &Response| {
        let mut to = to.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        write_response(&mut **to, response)
    };
    let Some((program, arguments)) = request.argv.split_first() else {
        return send(&Response::Refused(Refusal::NoProgram));
    };
    let mut command = Command::new(OsString::from_vec(program.clone()));
    command
        .args(arguments.iter().map(|arg| OsString::from_vec(arg.clone())))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // A session of its own: no terminal to wait on, and a group of its own to stop (ADR 0024).
    sys::in_own_session(&mut command);
    if let Some(dir) = &request.dir {
        command.current_dir(PathBuf::from(OsString::from_vec(dir.clone())));
    }
    for (key, value) in &request.env {
        command.env(
            OsString::from_vec(key.clone()),
            OsString::from_vec(value.clone()),
        );
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return send(&Response::Refused(refusal(&error))),
    };
    let group = child.id() as i32;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());

    let mut failure = None;
    // Without a pipe the command still runs; only its stop at a hang-up is lost.
    let (wake_read, mut wake_write) = match sys::wake_pipe() {
        Ok((read, write)) => (Some(read), Some(write)),
        Err(_) => (None, None),
    };
    let status = thread::scope(|scope| {
        let pump = |stream, from: Option<Box<dyn Read + Send>>| {
            scope.spawn(move || -> Result<(), WireError> {
                let Some(mut from) = from else { return Ok(()) };
                let mut buffer = vec![0u8; CHUNK];
                loop {
                    match from.read(&mut buffer) {
                        Ok(0) => return Ok(()),
                        Ok(n) => {
                            let data = buffer[..n].to_vec();
                            let mut to = to.lock().unwrap_or_else(|p| p.into_inner());
                            write_response(&mut **to, &Response::Output { stream, data })?;
                        }
                        Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                        Err(e) => return Err(WireError::Io(e)),
                    }
                }
            })
        };
        let out = pump(
            Stream::Stdout,
            stdout.map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let err = pump(
            Stream::Stderr,
            stderr.map(|p| Box::new(p) as Box<dyn Read + Send>),
        );
        let watch = wake_read.as_ref().map(|read| {
            let read = read.as_fd();
            scope.spawn(move || {
                if sys::wait_hangup(connection, read) {
                    sys::kill_group(group);
                }
            })
        });
        let status = child.wait();
        // Closing the pipe's write end wakes the watch at once.
        drop(wake_write.take());
        if let Some(watch) = watch {
            let _ = watch.join();
        }
        // What the command left running ends with it, which also closes the pipes that the two
        // readers are waiting on.
        sys::kill_group(group);
        sys::reap_group(group);
        for reader in [out, err] {
            if let Err(error) = reader.join().unwrap_or(Err(WireError::Truncated)) {
                failure.get_or_insert(error);
            }
        }
        status
    });
    if let Some(error) = failure {
        return Err(error);
    }
    let exit = match status {
        Ok(status) => match (status.code(), status.signal()) {
            (Some(code), _) => Exit::Code(code),
            (None, Some(signal)) => Exit::Signal(signal),
            (None, None) => Exit::Code(-1),
        },
        Err(error) => return Err(WireError::Io(error)),
    };
    send(&Response::Exited(exit))
}

fn refusal(error: &io::Error) -> Refusal {
    match error.kind() {
        io::ErrorKind::NotFound => Refusal::NotFound,
        io::ErrorKind::PermissionDenied => Refusal::NotAllowed,
        _ => Refusal::Other,
    }
}

/// Runs the command of `request` on a terminal of `rows` and `cols` (ADR 0029): it is in a session
/// of its own with the terminal as its controlling terminal and its three streams. What it writes is
/// sent as standard output; `Input` from `from` is written to it, and `Resize` applied, until the
/// connection ends, which stops the command's group.
pub(crate) fn terminal<W: Write + Send, R: Read + AsFd + Send>(
    request: &RunRequest,
    rows: u16,
    cols: u16,
    to: &Mutex<&mut W>,
    from: &mut R,
) -> Result<(), WireError> {
    let send = |response: &Response| {
        let mut to = to.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        write_response(&mut **to, response)
    };
    let Some((program, arguments)) = request.argv.split_first() else {
        return send(&Response::Refused(Refusal::NoProgram));
    };
    let (controlling, terminal) = sys::open_terminal(rows, cols).map_err(WireError::Io)?;
    let stream = || terminal.try_clone().map(Stdio::from).map_err(WireError::Io);
    let mut command = Command::new(OsString::from_vec(program.clone()));
    command
        .args(arguments.iter().map(|arg| OsString::from_vec(arg.clone())))
        .stdin(stream()?)
        .stdout(stream()?)
        .stderr(stream()?);
    sys::in_own_session_with_terminal(&mut command);
    if let Some(dir) = &request.dir {
        command.current_dir(PathBuf::from(OsString::from_vec(dir.clone())));
    }
    for (key, value) in &request.env {
        command.env(
            OsString::from_vec(key.clone()),
            OsString::from_vec(value.clone()),
        );
    }
    let mut child = match command.spawn() {
        Ok(child) => child,
        Err(error) => return send(&Response::Refused(refusal(&error))),
    };
    // Only the command holds the terminal end now, so its output ends when it and what it started
    // have closed it.
    drop(command);
    drop(terminal);
    let group = child.id() as i32;
    let mut output = std::fs::File::from(controlling.try_clone().map_err(WireError::Io)?);
    let mut input = std::fs::File::from(controlling.try_clone().map_err(WireError::Io)?);
    let mut failure = None;
    let status = thread::scope(|scope| {
        let pump = scope.spawn(|| -> Result<(), WireError> {
            let mut buffer = vec![0u8; CHUNK];
            loop {
                match output.read(&mut buffer) {
                    // A terminal whose other end has closed reads as an error (EIO) on Linux.
                    Ok(0) | Err(_) => return Ok(()),
                    Ok(n) => send(&Response::Output {
                        stream: Stream::Stdout,
                        data: buffer[..n].to_vec(),
                    })?,
                }
            }
        });
        let keys = scope.spawn(|| loop {
            match ampoule_wire::read_request(from) {
                Ok(Some(ampoule_wire::Request::Input(data))) => {
                    if io::Write::write_all(&mut input, &data).is_err() {
                        return;
                    }
                }
                Ok(Some(ampoule_wire::Request::Resize { rows, cols })) => {
                    sys::set_terminal_size(controlling.as_fd(), rows, cols)
                }
                // The end of the connection, or anything else on it, stops the command.
                _ => {
                    sys::kill_group(group);
                    return;
                }
            }
        });
        let status = child.wait();
        sys::kill_group(group);
        sys::reap_group(group);
        if let Err(error) = pump.join().unwrap_or(Err(WireError::Truncated)) {
            failure.get_or_insert(error);
        }
        let exit = match &status {
            Ok(status) => match (status.code(), status.signal()) {
                (Some(code), _) => Exit::Code(code),
                (None, Some(signal)) => Exit::Signal(signal),
                (None, None) => Exit::Code(-1),
            },
            Err(_) => Exit::Code(-1),
        };
        if failure.is_none() {
            if let Err(error) = send(&Response::Exited(exit)) {
                failure = Some(error);
            }
        }
        // The host closes the connection when it has the exit, which ends the reader.
        let _ = keys.join();
        status
    });
    if let Some(error) = failure {
        return Err(error);
    }
    status.map(|_| ()).map_err(WireError::Io)
}
