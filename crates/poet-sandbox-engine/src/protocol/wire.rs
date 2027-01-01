//! Runner request (`Asked`) and response (`Answer`, `End`) framing and binary codecs.

use poet_proc::NotStarted;
use poet_sandbox::{Stream, OUTPUT_LIMIT};
#[cfg(unix)]
use poet_sandbox_wire::{
    read_frame, read_request, write_frame, write_request, Request, RunRequest,
};

#[cfg(unix)]
use super::INPUT_LIMIT;
use super::OUTPUT_PIECE;

/// The first byte of the runner's own request to keep a command: the wire's tags are below it.
/// The requests travel over a Unix socket, so only there.
#[cfg(unix)]
pub(super) const ASK_KEEP: u8 = 0x40;
/// The first byte of the runner's own request to run its clone.
#[cfg(unix)]
pub(super) const ASK_CLONE: u8 = 0x41;
#[cfg(unix)]
pub(super) const ASK_CHECKED_CLONE: u8 = 0x42;
#[cfg(unix)]
pub(super) const ASK_WRITABLE_KEEP: u8 = 0x43;
#[cfg(unix)]
pub(super) const ASK_WRITABLE_CLONE: u8 = 0x44;
#[cfg(unix)]
pub(super) const CHECKED_LIMIT: usize = INPUT_LIMIT + 1 + std::mem::size_of::<[u64; 7]>();

/// A request a runner reads: one of the wire's, or one of its own.
#[cfg(unix)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Asked {
    /// A request of the wire's form.
    Wire(Request),
    /// Run this command until it waits for its standard input, and keep the world there. Answered
    /// with [`Answer::Kept`], or with [`Answer::Ran`] when nothing was kept.
    Keep(RunRequest),
    /// Keep this command with a private layer.
    WritableKeep(RunRequest),
    /// Run the clone this runner holds, with these bytes as its standard input. Answered with
    /// [`Answer::Ran`].
    Clone(Vec<u8>),
    /// As [Asked::Clone], with the identity returned by the snapshot writer.
    CheckedClone([u64; 7], Vec<u8>),
    /// Resume a writable source into the clone runner's own scratch folder.
    WritableClone([u64; 7], Vec<u8>),
}

/// The payload of a wire request's frame.
#[cfg(unix)]
fn wire_payload(request: &Request) -> Result<Vec<u8>, poet_sandbox_wire::WireError> {
    let mut framed = vec![];
    write_request(&mut framed, request)?;
    Ok(framed.split_off(4))
}

/// Writes one request of the runner's own, as one frame.
#[cfg(unix)]
pub fn write_asked(
    to: &mut impl std::io::Write,
    asked: &Asked,
) -> Result<(), poet_sandbox_wire::WireError> {
    match asked {
        Asked::Wire(request) => write_request(to, request),
        Asked::Keep(run) | Asked::WritableKeep(run) => {
            let mut payload = vec![if matches!(asked, Asked::Keep(_)) {
                ASK_KEEP
            } else {
                ASK_WRITABLE_KEEP
            }];
            payload.extend(wire_payload(&Request::Run(run.clone()))?);
            write_frame(to, &payload, poet_sandbox_wire::MAX_FRAME)
        }
        Asked::Clone(input) => {
            let mut payload = vec![ASK_CLONE];
            payload.extend_from_slice(input);
            write_frame(to, &payload, INPUT_LIMIT + 1)
        }
        Asked::CheckedClone(words, input) | Asked::WritableClone(words, input) => {
            let mut payload = vec![if matches!(asked, Asked::CheckedClone(..)) {
                ASK_CHECKED_CLONE
            } else {
                ASK_WRITABLE_CLONE
            }];
            put_identity(&mut payload, words);
            payload.extend_from_slice(input);
            write_frame(to, &payload, CHECKED_LIMIT)
        }
    }
}

/// Reads one request, or `None` when the connection ended cleanly before one.
#[cfg(unix)]
pub fn read_asked(
    from: &mut impl std::io::Read,
) -> Result<Option<Asked>, poet_sandbox_wire::WireError> {
    use poet_sandbox_wire::WireError;
    let Some(payload) = read_frame(from, CHECKED_LIMIT)? else {
        return Ok(None);
    };
    // A wire request read back from its own frame, so its limits and its checks are the wire's.
    let wire = |payload: &[u8]| -> Result<Request, WireError> {
        if payload.len() > poet_sandbox_wire::MAX_FRAME {
            return Err(WireError::TooLarge {
                length: payload.len(),
            });
        }
        let mut framed = (payload.len() as u32).to_be_bytes().to_vec();
        framed.extend_from_slice(payload);
        read_request(&mut framed.as_slice())?.ok_or(WireError::Malformed)
    };
    match payload.first() {
        Some(&ASK_KEEP) | Some(&ASK_WRITABLE_KEEP) => match wire(&payload[1..])? {
            Request::Run(run) if payload[0] == ASK_WRITABLE_KEEP => {
                Ok(Some(Asked::WritableKeep(run)))
            }
            Request::Run(run) => Ok(Some(Asked::Keep(run))),
            _ => Err(WireError::Malformed),
        },
        Some(&ASK_CLONE) if payload.len() > INPUT_LIMIT + 1 => Err(WireError::TooLarge {
            length: payload.len(),
        }),
        Some(&ASK_CLONE) => Ok(Some(Asked::Clone(payload[1..].to_vec()))),
        Some(&ASK_CHECKED_CLONE) | Some(&ASK_WRITABLE_CLONE) => {
            let mut reader = Reader {
                bytes: &payload,
                at: 1,
            };
            let words = reader.identity().map_err(|_| WireError::Malformed)?;
            let input = payload[reader.at..].to_vec();
            Ok(Some(if payload[0] == ASK_WRITABLE_CLONE {
                Asked::WritableClone(words, input)
            } else {
                Asked::CheckedClone(words, input)
            }))
        }
        _ => Ok(Some(Asked::Wire(wire(&payload)?))),
    }
}

/// How a run ended, as the runner says it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum End {
    /// The program exited with this status.
    Code(i32),
    /// The program was not started, and nothing ran.
    NotStarted(NotStarted),
    /// The program made a system call poet-vm does not answer, by its number.
    UnknownCall(u64),
    /// The run failed for a reason of the platform or the host; the detail is for people.
    Failed(String),
    /// The command waited, but poet-vm cannot keep its world there, as with a busy sibling.
    KeepRefused,
    /// The world needed more memory than its ceiling, and was ended.
    OutOfMemory,
}

/// One answer of the runner.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Answer {
    /// The answer to `Ping`: the world is made and the runner waits for commands.
    Pong,
    /// The answer to `Check`: the runner's build, and each place it packed into the world's image,
    /// as the start checks read a guest's mounts.
    Checked {
        /// The runner's build.
        build: String,
        /// Each grant's guest path, and whether the world's writes to it are refused.
        mounts: Vec<(String, bool)>,
    },
    /// A piece of a running command's output, as it wrote it on one stream: a run's output comes
    /// in these, before its [`Answer::Ran`]. At most [`OUTPUT_PIECE`] bytes.
    Output {
        /// The stream it was written on.
        stream: Stream,
        /// The bytes.
        data: Vec<u8>,
    },
    /// The answer to `Run`, after its output.
    Ran {
        /// How it ended.
        end: End,
        /// Its standard output, at most `OUTPUT_LIMIT` bytes: empty for a run, whose output came in
        /// [`Answer::Output`] frames.
        stdout: Vec<u8>,
        /// Its standard error, at most `OUTPUT_LIMIT` bytes.
        stderr: Vec<u8>,
        /// Whether either was cut at the limit.
        truncated: bool,
    },
    /// Before a run's `Ran`, when its world ran: the most memory the world held at once, in bytes,
    /// as poet-vm reports it, apart from the runner's own.
    Peak {
        /// The bytes.
        memory: u64,
    },
    /// The answer to a keep: the world is kept in the runner's scratch folder, as `kept-N.state`
    /// with the image it saw as `kept-N.img`.
    Kept {
        /// N, the number of the files.
        number: u32,
        /// The SHA-256 of the state's file.
        digest: [u8; 32],
        /// The snapshot writer's file identity, for the clone platform to compare.
        checked: [u64; 7],
        /// The bytes of the world's memory it keeps.
        memory: u64,
        /// What the command wrote before it waited, both streams together, at most
        /// `OUTPUT_LIMIT` bytes.
        output: Vec<u8>,
    },
}

/// Why an answer could not be read.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AnswerError {
    /// The bytes are not an answer: an unknown kind, a field cut short, or bytes left over.
    Malformed,
}

const PONG: u8 = 0;
const RAN: u8 = 1;
const CHECKED: u8 = 2;
const KEPT: u8 = 3;
const OUTPUT: u8 = 4;
const PEAK: u8 = 5;
const STDOUT: u8 = 1;
const STDERR: u8 = 2;
const END_CODE: u8 = 0;
const END_NOT_STARTED: u8 = 1;
const END_UNKNOWN_CALL: u8 = 2;
const END_FAILED: u8 = 4;
const END_KEEP_REFUSED: u8 = 5;
const END_OUT_OF_MEMORY: u8 = 6;

fn put_identity(out: &mut Vec<u8>, words: &[u64; 7]) {
    for word in words {
        out.extend_from_slice(&word.to_be_bytes());
    }
}

fn put_bytes(out: &mut Vec<u8>, bytes: &[u8]) {
    out.extend_from_slice(&(bytes.len() as u32).to_be_bytes());
    out.extend_from_slice(bytes);
}

fn not_started_byte(reason: NotStarted) -> u8 {
    match reason {
        NotStarted::NotFound => 0,
        NotStarted::NotAllowed => 1,
        NotStarted::Other => 2,
    }
}

impl Answer {
    /// The answer's bytes, one frame's payload.
    pub fn encode(&self) -> Vec<u8> {
        let mut out = vec![];
        match self {
            Answer::Pong => out.push(PONG),
            Answer::Checked { build, mounts } => {
                out.push(CHECKED);
                put_bytes(&mut out, build.as_bytes());
                out.extend_from_slice(&(mounts.len() as u32).to_be_bytes());
                for (path, read_only) in mounts {
                    put_bytes(&mut out, path.as_bytes());
                    out.push(u8::from(*read_only));
                }
            }
            Answer::Output { stream, data } => {
                out.push(OUTPUT);
                out.push(match stream {
                    Stream::Stdout => STDOUT,
                    Stream::Stderr => STDERR,
                });
                put_bytes(&mut out, data);
            }
            Answer::Ran {
                end,
                stdout,
                stderr,
                truncated,
            } => {
                out.push(RAN);
                match end {
                    End::Code(code) => {
                        out.push(END_CODE);
                        out.extend_from_slice(&code.to_be_bytes());
                    }
                    End::NotStarted(reason) => {
                        out.push(END_NOT_STARTED);
                        out.push(not_started_byte(*reason));
                    }
                    End::UnknownCall(nr) => {
                        out.push(END_UNKNOWN_CALL);
                        out.extend_from_slice(&nr.to_be_bytes());
                    }
                    End::Failed(detail) => {
                        out.push(END_FAILED);
                        put_bytes(&mut out, detail.as_bytes());
                    }
                    End::KeepRefused => out.push(END_KEEP_REFUSED),
                    End::OutOfMemory => out.push(END_OUT_OF_MEMORY),
                }
                out.push(u8::from(*truncated));
                put_bytes(&mut out, stdout);
                put_bytes(&mut out, stderr);
            }
            Answer::Peak { memory } => {
                out.push(PEAK);
                out.extend_from_slice(&memory.to_be_bytes());
            }
            Answer::Kept {
                number,
                digest,
                checked,
                memory,
                output,
            } => {
                out.push(KEPT);
                out.extend_from_slice(&number.to_be_bytes());
                out.extend_from_slice(digest);
                put_identity(&mut out, checked);
                out.extend_from_slice(&memory.to_be_bytes());
                put_bytes(&mut out, output);
            }
        }
        out
    }

    /// Reads an answer from a frame's payload: every byte must belong to it.
    pub fn decode(bytes: &[u8]) -> Result<Answer, AnswerError> {
        let mut reader = Reader { bytes, at: 0 };
        let answer = match reader.byte()? {
            PONG => Answer::Pong,
            CHECKED => {
                let text = |bytes: &[u8]| {
                    String::from_utf8(bytes.to_vec()).map_err(|_| AnswerError::Malformed)
                };
                let build = text(reader.bytes()?)?;
                let count = u32::from_be_bytes(reader.array()?) as usize;
                // Each mount takes five bytes at least, so a count beyond the bytes left is refused
                // before anything is kept for it.
                if count > (bytes.len() - reader.at) / 5 {
                    return Err(AnswerError::Malformed);
                }
                let mut mounts = Vec::with_capacity(count);
                for _ in 0..count {
                    let path = text(reader.bytes()?)?;
                    let read_only = match reader.byte()? {
                        0 => false,
                        1 => true,
                        _ => return Err(AnswerError::Malformed),
                    };
                    mounts.push((path, read_only));
                }
                Answer::Checked { build, mounts }
            }
            RAN => {
                let end = match reader.byte()? {
                    END_CODE => End::Code(i32::from_be_bytes(reader.array()?)),
                    END_NOT_STARTED => End::NotStarted(match reader.byte()? {
                        0 => NotStarted::NotFound,
                        1 => NotStarted::NotAllowed,
                        2 => NotStarted::Other,
                        _ => return Err(AnswerError::Malformed),
                    }),
                    END_UNKNOWN_CALL => End::UnknownCall(u64::from_be_bytes(reader.array()?)),
                    END_FAILED => End::Failed(
                        String::from_utf8(reader.bytes()?.to_vec())
                            .map_err(|_| AnswerError::Malformed)?,
                    ),
                    END_KEEP_REFUSED => End::KeepRefused,
                    END_OUT_OF_MEMORY => End::OutOfMemory,
                    _ => return Err(AnswerError::Malformed),
                };
                let truncated = match reader.byte()? {
                    0 => false,
                    1 => true,
                    _ => return Err(AnswerError::Malformed),
                };
                let stdout = reader.bytes()?.to_vec();
                let stderr = reader.bytes()?.to_vec();
                if stdout.len() > OUTPUT_LIMIT || stderr.len() > OUTPUT_LIMIT {
                    return Err(AnswerError::Malformed);
                }
                Answer::Ran {
                    end,
                    stdout,
                    stderr,
                    truncated,
                }
            }
            OUTPUT => {
                let stream = match reader.byte()? {
                    STDOUT => Stream::Stdout,
                    STDERR => Stream::Stderr,
                    _ => return Err(AnswerError::Malformed),
                };
                let data = reader.bytes()?.to_vec();
                if data.len() > OUTPUT_PIECE {
                    return Err(AnswerError::Malformed);
                }
                Answer::Output { stream, data }
            }
            PEAK => Answer::Peak {
                memory: u64::from_be_bytes(reader.array()?),
            },
            KEPT => {
                let number = u32::from_be_bytes(reader.array()?);
                let digest = reader.array()?;
                let checked = reader.identity()?;
                let memory = u64::from_be_bytes(reader.array()?);
                let output = reader.bytes()?.to_vec();
                if output.len() > OUTPUT_LIMIT {
                    return Err(AnswerError::Malformed);
                }
                Answer::Kept {
                    number,
                    digest,
                    checked,
                    memory,
                    output,
                }
            }
            _ => return Err(AnswerError::Malformed),
        };
        if reader.at != bytes.len() {
            return Err(AnswerError::Malformed);
        }
        Ok(answer)
    }
}

struct Reader<'b> {
    bytes: &'b [u8],
    at: usize,
}

impl<'b> Reader<'b> {
    fn identity(&mut self) -> Result<[u64; 7], AnswerError> {
        let mut words = [0; 7];
        for word in &mut words {
            *word = u64::from_be_bytes(self.array()?);
        }
        Ok(words)
    }

    fn take(&mut self, n: usize) -> Result<&'b [u8], AnswerError> {
        let end = self.at.checked_add(n).ok_or(AnswerError::Malformed)?;
        let taken = self.bytes.get(self.at..end).ok_or(AnswerError::Malformed)?;
        self.at = end;
        Ok(taken)
    }
    fn byte(&mut self) -> Result<u8, AnswerError> {
        Ok(self.take(1)?[0])
    }
    fn array<const N: usize>(&mut self) -> Result<[u8; N], AnswerError> {
        let mut out = [0u8; N];
        out.copy_from_slice(self.take(N)?);
        Ok(out)
    }
    fn bytes(&mut self) -> Result<&'b [u8], AnswerError> {
        let len = u32::from_be_bytes(self.array()?) as usize;
        self.take(len)
    }
}
