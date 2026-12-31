//! The encoding. A payload is a tag byte and its fields: a number is big-endian, a byte string is
//! its length (4 bytes) and its bytes, a list is its count (4 bytes) and its items, a flag is 0 or 1.

use std::fmt;
use std::io::{self, Read, Write};

use crate::message::{Checks, Exit, Mount, Refusal, Request, Response, RunRequest, Stream};

/// The most bytes a frame may hold. A longer one is refused before anything is allocated for it.
pub const MAX_FRAME: usize = 1 << 20;

/// The most items a list may hold.
pub const MAX_ITEMS: usize = 4096;

/// Why a frame could not be read or written.
#[derive(Debug)]
pub enum WireError {
    /// The connection failed, or ended in the middle of a frame.
    Io(io::Error),
    /// A frame, or a message to send, is longer than its limit: [`MAX_FRAME`] for the agent's messages.
    TooLarge {
        /// Its length in bytes.
        length: usize,
    },
    /// The payload ended before its message did.
    Truncated,
    /// The payload starts with a tag that is no message.
    UnknownTag(u8),
    /// A field has a value it cannot have: a flag that is not 0 or 1, text that is not UTF-8, or a
    /// list longer than [`MAX_ITEMS`].
    Malformed,
    /// The message ended, and bytes follow it.
    TrailingBytes,
}

impl fmt::Display for WireError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WireError::Io(source) => write!(f, "the connection failed ({source})"),
            WireError::TooLarge { length } => write!(f, "a frame of {length} bytes is too large"),
            WireError::Truncated => write!(f, "a message ended before it was complete"),
            WireError::UnknownTag(tag) => write!(f, "unknown message tag {tag}"),
            WireError::Malformed => write!(f, "a field has a value it cannot have"),
            WireError::TrailingBytes => write!(f, "bytes follow the end of a message"),
        }
    }
}

impl std::error::Error for WireError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            WireError::Io(source) => Some(source),
            _ => None,
        }
    }
}

// ---- frames

/// Reads one frame's payload, or `None` when the connection ended cleanly before a new frame. A
/// frame longer than `limit` is refused before anything is allocated for it. Another protocol that
/// frames its messages the same way, such as `poet-sandbox-channel`, reads its frames with this.
pub fn read_frame(from: &mut impl Read, limit: usize) -> Result<Option<Vec<u8>>, WireError> {
    let mut length = [0u8; 4];
    let mut got = 0;
    while got < length.len() {
        match from.read(&mut length[got..]) {
            Ok(0) if got == 0 => return Ok(None),
            Ok(0) => return Err(WireError::Io(io::ErrorKind::UnexpectedEof.into())),
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(WireError::Io(e)),
        }
    }
    let length = u32::from_be_bytes(length) as usize;
    if length > limit {
        return Err(WireError::TooLarge { length });
    }
    let mut payload = vec![0u8; length];
    from.read_exact(&mut payload).map_err(WireError::Io)?;
    Ok(Some(payload))
}

/// Writes `payload` as one frame, its length and its bytes in one write, so a connection sends the
/// frame whole, not a length that waits for its bytes. A payload longer than `limit`, or than a
/// length's 4 bytes can say, is refused.
pub fn write_frame(to: &mut impl Write, payload: &[u8], limit: usize) -> Result<(), WireError> {
    if payload.len() > limit || u32::try_from(payload.len()).is_err() {
        return Err(WireError::TooLarge {
            length: payload.len(),
        });
    }
    let mut frame = Vec::with_capacity(4 + payload.len());
    frame.extend_from_slice(&(payload.len() as u32).to_be_bytes());
    frame.extend_from_slice(payload);
    to.write_all(&frame).map_err(WireError::Io)
}

/// Writes `request` as one frame.
pub fn write_request(to: &mut impl Write, request: &Request) -> Result<(), WireError> {
    let mut out = Vec::new();
    match request {
        Request::Ping => out.push(1),
        Request::Check => out.push(2),
        Request::Run(run) => {
            out.push(3);
            put_run(&mut out, run);
        }
        Request::Terminal { run, rows, cols } => {
            out.push(4);
            put_run(&mut out, run);
            out.extend_from_slice(&rows.to_be_bytes());
            out.extend_from_slice(&cols.to_be_bytes());
        }
        Request::Input(data) => {
            out.push(5);
            put_bytes(&mut out, data);
        }
        Request::Resize { rows, cols } => {
            out.push(6);
            out.extend_from_slice(&rows.to_be_bytes());
            out.extend_from_slice(&cols.to_be_bytes());
        }
    }
    write_frame(to, &out, MAX_FRAME)
}

fn put_run(out: &mut Vec<u8>, run: &RunRequest) {
    put_list(out, &run.argv, |out, arg| put_bytes(out, arg));
    match &run.dir {
        None => out.push(0),
        Some(dir) => {
            out.push(1);
            put_bytes(out, dir);
        }
    }
    put_list(out, &run.env, |out, (key, value)| {
        put_bytes(out, key);
        put_bytes(out, value);
    });
}

fn read_run(r: &mut Reader<'_>) -> Result<RunRequest, WireError> {
    let argv = r.list(|r| r.bytes())?;
    let dir = if r.flag()? { Some(r.bytes()?) } else { None };
    let env = r.list(|r| Ok((r.bytes()?, r.bytes()?)))?;
    Ok(RunRequest { argv, dir, env })
}

/// Reads one request, or `None` when the connection ended cleanly before one.
pub fn read_request(from: &mut impl Read) -> Result<Option<Request>, WireError> {
    let Some(payload) = read_frame(from, MAX_FRAME)? else {
        return Ok(None);
    };
    let mut r = Reader(&payload);
    let request = match r.byte()? {
        1 => Request::Ping,
        2 => Request::Check,
        3 => Request::Run(read_run(&mut r)?),
        4 => {
            let run = read_run(&mut r)?;
            Request::Terminal {
                run,
                rows: r.u16()?,
                cols: r.u16()?,
            }
        }
        5 => Request::Input(r.bytes()?),
        6 => Request::Resize {
            rows: r.u16()?,
            cols: r.u16()?,
        },
        tag => return Err(WireError::UnknownTag(tag)),
    };
    r.finish()?;
    Ok(Some(request))
}

/// Writes `response` as one frame.
pub fn write_response(to: &mut impl Write, response: &Response) -> Result<(), WireError> {
    let mut out = Vec::new();
    match response {
        Response::Pong => out.push(1),
        Response::Checked(checks) => {
            out.push(2);
            put_bytes(&mut out, checks.build.as_bytes());
            put_list(&mut out, &checks.interfaces, |out, name| {
                put_bytes(out, name.as_bytes())
            });
            put_list(&mut out, &checks.mounts, |out, mount| {
                put_bytes(out, mount.path.as_bytes());
                out.push(mount.read_only as u8);
            });
        }
        Response::Output { stream, data } => {
            out.push(3);
            out.push(match stream {
                Stream::Stdout => 0,
                Stream::Stderr => 1,
            });
            put_bytes(&mut out, data);
        }
        Response::Exited(exit) => {
            out.push(4);
            let (kind, number) = match exit {
                Exit::Code(code) => (0, *code),
                Exit::Signal(signal) => (1, *signal),
            };
            out.push(kind);
            out.extend_from_slice(&number.to_be_bytes());
        }
        Response::Refused(reason) => {
            out.push(5);
            out.push(match reason {
                Refusal::NoProgram => 0,
                Refusal::NotFound => 1,
                Refusal::NotAllowed => 2,
                Refusal::Other => 3,
            });
        }
    }
    write_frame(to, &out, MAX_FRAME)
}

/// Reads one response, or `None` when the connection ended cleanly before one.
pub fn read_response(from: &mut impl Read) -> Result<Option<Response>, WireError> {
    let Some(payload) = read_frame(from, MAX_FRAME)? else {
        return Ok(None);
    };
    let mut r = Reader(&payload);
    let response = match r.byte()? {
        1 => Response::Pong,
        2 => Response::Checked(Checks {
            build: r.text()?,
            interfaces: r.list(|r| r.text())?,
            mounts: r.list(|r| {
                Ok(Mount {
                    path: r.text()?,
                    read_only: r.flag()?,
                })
            })?,
        }),
        3 => Response::Output {
            stream: match r.byte()? {
                0 => Stream::Stdout,
                1 => Stream::Stderr,
                _ => return Err(WireError::Malformed),
            },
            data: r.bytes()?,
        },
        4 => {
            let kind = r.byte()?;
            let number = i32::from_be_bytes(r.take(4)?.try_into().expect("four bytes"));
            Response::Exited(match kind {
                0 => Exit::Code(number),
                1 => Exit::Signal(number),
                _ => return Err(WireError::Malformed),
            })
        }
        5 => Response::Refused(match r.byte()? {
            0 => Refusal::NoProgram,
            1 => Refusal::NotFound,
            2 => Refusal::NotAllowed,
            3 => Refusal::Other,
            _ => return Err(WireError::Malformed),
        }),
        tag => return Err(WireError::UnknownTag(tag)),
    };
    r.finish()?;
    Ok(Some(response))
}

// ---- fields

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn put_list<T>(out: &mut Vec<u8>, items: &[T], mut put: impl FnMut(&mut Vec<u8>, &T)) {
    out.extend_from_slice(&(items.len() as u32).to_be_bytes());
    for item in items {
        put(out, item);
    }
}

/// A cursor over a payload. Every read is checked against what is left.
struct Reader<'a>(&'a [u8]);

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], WireError> {
        if self.0.len() < n {
            return Err(WireError::Truncated);
        }
        let (head, rest) = self.0.split_at(n);
        self.0 = rest;
        Ok(head)
    }

    fn byte(&mut self) -> Result<u8, WireError> {
        Ok(self.take(1)?[0])
    }

    fn u16(&mut self) -> Result<u16, WireError> {
        Ok(u16::from_be_bytes(
            self.take(2)?.try_into().expect("two bytes"),
        ))
    }

    fn flag(&mut self) -> Result<bool, WireError> {
        match self.byte()? {
            0 => Ok(false),
            1 => Ok(true),
            _ => Err(WireError::Malformed),
        }
    }

    fn count(&mut self) -> Result<usize, WireError> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().expect("four bytes")) as usize)
    }

    fn bytes(&mut self) -> Result<Vec<u8>, WireError> {
        let length = self.count()?;
        Ok(self.take(length)?.to_vec())
    }

    fn text(&mut self) -> Result<String, WireError> {
        String::from_utf8(self.bytes()?).map_err(|_| WireError::Malformed)
    }

    /// A list. Its count is checked against [`MAX_ITEMS`] and against the bytes left (an item is at
    /// least one byte), so a count alone allocates nothing.
    fn list<T>(
        &mut self,
        mut item: impl FnMut(&mut Reader<'a>) -> Result<T, WireError>,
    ) -> Result<Vec<T>, WireError> {
        let count = self.count()?;
        if count > MAX_ITEMS || count > self.0.len() {
            return Err(WireError::Malformed);
        }
        (0..count).map(|_| item(self)).collect()
    }

    fn finish(&self) -> Result<(), WireError> {
        if self.0.is_empty() {
            Ok(())
        } else {
            Err(WireError::TrailingBytes)
        }
    }
}
