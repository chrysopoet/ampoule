//! A typed channel between a program on the host and a program in a guest: framed,
//! ordered and cancellable, over the host socket a sandbox session grants. It carries
//! messages of bytes and holds no protocol of its own above them.
//!
//! The host listens on a Unix socket with [`Listener`] and grants its path; the guest reaches it at
//! `127.0.0.1:PORT` with [`Channel::connect`]. Both ends are a [`Channel`]: [`Channel::send`] writes
//! one message, [`Channel::receive`] reads the next, in the order they were sent. A [`Canceller`]
//! stops a channel from any thread, and a [`Sender`] may be shared by threads whose messages never
//! interleave.
//!
//! A frame is the wire's ([`poet_sandbox_wire::read_frame`]): a length of 4 bytes, big-endian, and that
//! many bytes, the first of them a kind (0 a message, 1 the end, 2 a cancel). The peer is not
//! trusted: a frame is checked against the receiver's limit before anything is allocated for it,
//! and an unknown kind is refused. Each frame is written in one write, and a TCP connection sends
//! each write at once (`TCP_NODELAY`), so a small message never waits for the one before it to be
//! acknowledged.
//!
//! It depends on nothing but `poet-sandbox-wire`, so a program in a guest links it alone.

// Every public item is documented: a product that depends on poet-sandbox reads this API in rustdoc.
#![warn(missing_docs)]

use std::fmt;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream, ToSocketAddrs};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use poet_sandbox_wire::WireError;

#[cfg(unix)]
mod listener;
#[cfg(unix)]
pub use listener::{AcceptCanceller, Listener};

/// The most bytes a message may hold when the caller sets no limit.
pub const DEFAULT_LIMIT: usize = 1 << 20;

/// The highest limit a caller may set: a message of more bytes is never read or written.
pub const MAX_LIMIT: usize = 16 << 20;

/// The kind of a frame: its first byte.
const MESSAGE: u8 = 0;
const END: u8 = 1;
const CANCEL: u8 = 2;

/// A connection a channel can run over: it reads and writes, can be cloned so that one thread reads
/// while another writes, and can be shut down from any thread. TCP and Unix streams are; a test may
/// give its own.
pub trait Stream: Read + Write + Send + Sync + Sized + 'static {
    /// Another handle to the same connection.
    fn try_clone(&self) -> io::Result<Self>;
    /// Shuts the connection down in one or both directions, waking a read that waits on it.
    fn shutdown(&self, how: Shutdown) -> io::Result<()>;
    /// Makes reads and writes return at once instead of waiting.
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()>;
}

impl Stream for TcpStream {
    fn try_clone(&self) -> io::Result<Self> {
        TcpStream::try_clone(self)
    }
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        TcpStream::shutdown(self, how)
    }
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        TcpStream::set_nonblocking(self, nonblocking)
    }
}

#[cfg(unix)]
impl Stream for std::os::unix::net::UnixStream {
    fn try_clone(&self) -> io::Result<Self> {
        std::os::unix::net::UnixStream::try_clone(self)
    }
    fn shutdown(&self, how: Shutdown) -> io::Result<()> {
        std::os::unix::net::UnixStream::shutdown(self, how)
    }
    fn set_nonblocking(&self, nonblocking: bool) -> io::Result<()> {
        std::os::unix::net::UnixStream::set_nonblocking(self, nonblocking)
    }
}

/// Why a channel could not send or receive, with a code a caller matches.
#[derive(Debug)]
pub enum ChannelError {
    /// The connection failed for a reason of the system (`channel_io`).
    Io(io::Error),
    /// A message is longer than the limit, on send before anything is written, on receive before
    /// anything is allocated (`channel_too_large`). A receiving channel is broken after it.
    TooLarge {
        /// The message's length in bytes.
        length: usize,
        /// The limit it is over.
        limit: usize,
    },
    /// A limit of 0, or over [`MAX_LIMIT`] (`channel_limit_invalid`).
    LimitInvalid {
        /// The limit asked for.
        limit: usize,
    },
    /// A frame is empty or of an unknown kind (`channel_malformed`). The channel is broken after it.
    Malformed,
    /// The connection ended without the peer's end: in the middle of a frame, or between frames
    /// with no end sent (`channel_cut`).
    Cut,
    /// This end was cancelled by its [`Canceller`] (`channel_cancelled`).
    Cancelled,
    /// The peer cancelled the channel (`channel_peer_cancelled`).
    PeerCancelled,
    /// This end already sent its end, so it sends nothing more (`channel_ended`).
    Ended,
    /// An earlier receive failed in a way that leaves no frame boundary to read from
    /// (`channel_broken`).
    Broken,
}

impl ChannelError {
    /// Every code a channel's error can carry.
    pub const CODES: &'static [&'static str] = &[
        "channel_io",
        "channel_too_large",
        "channel_limit_invalid",
        "channel_malformed",
        "channel_cut",
        "channel_cancelled",
        "channel_peer_cancelled",
        "channel_ended",
        "channel_broken",
    ];

    /// The error's identity. Callers decide on it, never on the text.
    pub fn code(&self) -> &'static str {
        match self {
            ChannelError::Io(_) => "channel_io",
            ChannelError::TooLarge { .. } => "channel_too_large",
            ChannelError::LimitInvalid { .. } => "channel_limit_invalid",
            ChannelError::Malformed => "channel_malformed",
            ChannelError::Cut => "channel_cut",
            ChannelError::Cancelled => "channel_cancelled",
            ChannelError::PeerCancelled => "channel_peer_cancelled",
            ChannelError::Ended => "channel_ended",
            ChannelError::Broken => "channel_broken",
        }
    }
}

impl fmt::Display for ChannelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            ChannelError::Io(source) => write!(f, "the channel's connection failed ({source})"),
            ChannelError::TooLarge { length, limit } => {
                write!(
                    f,
                    "a message of {length} bytes is over the limit of {limit}"
                )
            }
            ChannelError::LimitInvalid { limit } => {
                write!(
                    f,
                    "a limit of {limit} bytes is not between 1 and {MAX_LIMIT}"
                )
            }
            ChannelError::Malformed => write!(f, "the peer sent a frame of no known kind"),
            ChannelError::Cut => write!(f, "the connection ended before the peer's end"),
            ChannelError::Cancelled => write!(f, "the channel was cancelled"),
            ChannelError::PeerCancelled => write!(f, "the peer cancelled the channel"),
            ChannelError::Ended => write!(f, "this end of the channel has already ended"),
            ChannelError::Broken => write!(f, "the channel is broken by an earlier error"),
        }
    }
}

impl std::error::Error for ChannelError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            ChannelError::Io(source) => Some(source),
            _ => None,
        }
    }
}

/// What both halves of a channel share.
struct Shared<S> {
    /// The handle frames are written to; held for the whole of a frame, so frames never interleave.
    writer: Mutex<S>,
    /// A handle only to shut the connection down, so a cancel never waits for a send.
    control: S,
    cancelled: AtomicBool,
    ended: AtomicBool,
    limit: usize,
}

impl<S: Stream> Shared<S> {
    fn cancel(&self) {
        if self.cancelled.swap(true, Ordering::SeqCst) {
            return;
        }
        // The peer is told when nothing else is being written and the frame fits without waiting;
        // otherwise it sees the connection cut. Either way the connection is shut down at once.
        let _ = self.control.set_nonblocking(true);
        if let Ok(mut writer) = self.writer.try_lock() {
            let _ = poet_sandbox_wire::write_frame(&mut *writer, &[CANCEL], 1);
        }
        let _ = self.control.shutdown(Shutdown::Both);
    }

    fn write(&self, payload: &[u8]) -> Result<(), ChannelError> {
        if self.cancelled.load(Ordering::SeqCst) {
            return Err(ChannelError::Cancelled);
        }
        let mut writer = self
            .writer
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        match poet_sandbox_wire::write_frame(&mut *writer, payload, self.limit + 1) {
            Ok(()) => Ok(()),
            Err(_) if self.cancelled.load(Ordering::SeqCst) => Err(ChannelError::Cancelled),
            Err(WireError::Io(source)) => Err(ChannelError::Io(source)),
            Err(_) => Err(ChannelError::TooLarge {
                length: payload.len().saturating_sub(1),
                limit: self.limit,
            }),
        }
    }
}

/// One end of a channel. Built over a connected [`Stream`], by [`Channel::connect`] in a guest, or
/// by [`Listener::accept`] on the host.
pub struct Channel<S: Stream> {
    sender: Sender<S>,
    receiver: Receiver<S>,
}

impl Channel<TcpStream> {
    /// Connects to `address`, such as `127.0.0.1:PORT` in a guest where a host socket is granted at
    /// `PORT`, and sends each write at once.
    pub fn connect(address: impl ToSocketAddrs) -> Result<Self, ChannelError> {
        let stream = TcpStream::connect(address).map_err(ChannelError::Io)?;
        Channel::over_tcp(stream)
    }

    /// A channel over a connected TCP stream, which from now on sends each write at once.
    pub fn over_tcp(stream: TcpStream) -> Result<Self, ChannelError> {
        stream.set_nodelay(true).map_err(ChannelError::Io)?;
        Channel::new(stream)
    }
}

impl<S: Stream> Channel<S> {
    /// A channel over `stream`, whose messages may hold up to [`DEFAULT_LIMIT`] bytes.
    pub fn new(stream: S) -> Result<Self, ChannelError> {
        Channel::with_limit(stream, DEFAULT_LIMIT)
    }

    /// A channel over `stream` whose messages may hold up to `limit` bytes, in both directions.
    /// Both ends must use the same limit, or a message the larger one sends is refused by the other.
    pub fn with_limit(stream: S, limit: usize) -> Result<Self, ChannelError> {
        if limit == 0 || limit > MAX_LIMIT {
            return Err(ChannelError::LimitInvalid { limit });
        }
        let writer = stream.try_clone().map_err(ChannelError::Io)?;
        let control = stream.try_clone().map_err(ChannelError::Io)?;
        let shared = Arc::new(Shared {
            writer: Mutex::new(writer),
            control,
            cancelled: AtomicBool::new(false),
            ended: AtomicBool::new(false),
            limit,
        });
        Ok(Channel {
            sender: Sender {
                shared: Arc::clone(&shared),
            },
            receiver: Receiver {
                reader: stream,
                shared,
                state: State::Open,
            },
        })
    }

    /// Sends one message. See [`Sender::send`].
    pub fn send(&self, message: &[u8]) -> Result<(), ChannelError> {
        self.sender.send(message)
    }

    /// Receives the next message. See [`Receiver::receive`].
    pub fn receive(&mut self) -> Result<Option<Vec<u8>>, ChannelError> {
        self.receiver.receive()
    }

    /// Sends this end's end. See [`Sender::end`].
    pub fn end(&self) -> Result<(), ChannelError> {
        self.sender.end()
    }

    /// A handle that cancels this channel from any thread.
    pub fn canceller(&self) -> Canceller {
        Canceller {
            cancel: self.sender.shared.clone(),
        }
    }

    /// The two halves, so one thread sends while another receives.
    pub fn split(self) -> (Sender<S>, Receiver<S>) {
        (self.sender, self.receiver)
    }

    /// The limit of a message, in bytes.
    pub fn limit(&self) -> usize {
        self.sender.shared.limit
    }
}

/// The sending half of a channel. Clones send on the same channel; a message is written whole
/// before another starts, so the peer receives each one entire, in the order they were written.
pub struct Sender<S: Stream> {
    shared: Arc<Shared<S>>,
}

impl<S: Stream> Clone for Sender<S> {
    fn clone(&self) -> Self {
        Sender {
            shared: Arc::clone(&self.shared),
        }
    }
}

impl<S: Stream> Sender<S> {
    /// Sends one message, in one write. A message over the limit is refused before anything is
    /// written, and the channel stays usable.
    pub fn send(&self, message: &[u8]) -> Result<(), ChannelError> {
        if self.shared.ended.load(Ordering::SeqCst) {
            return Err(ChannelError::Ended);
        }
        if message.len() > self.shared.limit {
            return Err(ChannelError::TooLarge {
                length: message.len(),
                limit: self.shared.limit,
            });
        }
        let mut payload = Vec::with_capacity(1 + message.len());
        payload.push(MESSAGE);
        payload.extend_from_slice(message);
        self.shared.write(&payload)
    }

    /// Says that this end sends nothing more: the peer receives every message sent before, then
    /// `None`. This end may still receive.
    pub fn end(&self) -> Result<(), ChannelError> {
        if self.shared.ended.swap(true, Ordering::SeqCst) {
            return Err(ChannelError::Ended);
        }
        self.shared.write(&[END])
    }

    /// A handle that cancels this channel from any thread.
    pub fn canceller(&self) -> Canceller {
        Canceller {
            cancel: self.shared.clone(),
        }
    }
}

/// Where a receiving half stands.
enum State {
    Open,
    /// The peer sent its end: every receive from now is `None`.
    PeerEnded,
    /// A receive failed in a way that leaves no frame boundary.
    Broken,
}

/// The receiving half of a channel.
pub struct Receiver<S: Stream> {
    reader: S,
    shared: Arc<Shared<S>>,
    state: State,
}

impl<S: Stream> Receiver<S> {
    /// Waits for the next message, in the order the peer sent them. `None` once the peer has sent
    /// its end, and every time after. A frame over the limit is refused before anything is
    /// allocated for it.
    pub fn receive(&mut self) -> Result<Option<Vec<u8>>, ChannelError> {
        match self.state {
            State::PeerEnded => return Ok(None),
            State::Broken => return Err(ChannelError::Broken),
            State::Open => {}
        }
        if self.shared.cancelled.load(Ordering::SeqCst) {
            return Err(ChannelError::Cancelled);
        }
        let read = poet_sandbox_wire::read_frame(&mut self.reader, self.shared.limit + 1);
        let cancelled = self.shared.cancelled.load(Ordering::SeqCst);
        let outcome = match read {
            _ if cancelled => Err(ChannelError::Cancelled),
            Ok(None) => Err(ChannelError::Cut),
            Ok(Some(payload)) => match payload.split_first() {
                Some((&MESSAGE, message)) => Ok(Some(message.to_vec())),
                Some((&END, [])) => {
                    self.state = State::PeerEnded;
                    Ok(None)
                }
                Some((&CANCEL, [])) => Err(ChannelError::PeerCancelled),
                _ => Err(ChannelError::Malformed),
            },
            Err(WireError::TooLarge { length }) => Err(ChannelError::TooLarge {
                length: length.saturating_sub(1),
                limit: self.shared.limit,
            }),
            Err(WireError::Io(source)) if source.kind() == io::ErrorKind::UnexpectedEof => {
                Err(ChannelError::Cut)
            }
            Err(WireError::Io(source)) => Err(ChannelError::Io(source)),
            Err(_) => Err(ChannelError::Malformed),
        };
        if outcome.is_err() {
            self.state = State::Broken;
        }
        outcome
    }

    /// A handle that cancels this channel from any thread.
    pub fn canceller(&self) -> Canceller {
        Canceller {
            cancel: self.shared.clone(),
        }
    }
}

/// Cancels a channel from any thread: a receive that waits returns [`ChannelError::Cancelled`], and
/// so does every later send and receive on this end. The peer receives
/// [`ChannelError::PeerCancelled`] when the cancel could be written at once, and
/// [`ChannelError::Cut`] when it could not, such as while a send waited for the peer to read.
#[derive(Clone)]
pub struct Canceller {
    cancel: Arc<dyn Cancel>,
}

impl Canceller {
    /// Cancels the channel. A second cancel does nothing.
    pub fn cancel(&self) {
        self.cancel.cancel();
    }
}

impl fmt::Debug for Canceller {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Canceller")
    }
}

/// What a [`Canceller`] calls, so the handle does not carry the stream's type.
trait Cancel: Send + Sync {
    fn cancel(&self);
}

impl<S: Stream> Cancel for Shared<S> {
    fn cancel(&self) {
        Shared::cancel(self);
    }
}
