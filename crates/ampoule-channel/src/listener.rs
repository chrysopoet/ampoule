//! The host's end: a Unix socket a sandbox session grants (ADR 0047), on which the guest's program
//! connects.

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

use crate::{Channel, ChannelError, DEFAULT_LIMIT, MAX_LIMIT};

/// A Unix socket on the host that a guest's program connects to, through the grant of its path.
/// Only its owner may connect to it: its mode is set to 0600 right after the bind, so a folder only
/// its owner can open keeps others out before that too. The socket file is removed when the
/// listener is dropped.
pub struct Listener {
    inner: UnixListener,
    path: PathBuf,
    limit: usize,
    stopped: Arc<AtomicBool>,
}

impl Listener {
    /// Listens on a new socket at `path`, for channels whose messages hold up to [`DEFAULT_LIMIT`]
    /// bytes. A file already at the path is not replaced.
    pub fn bind(path: impl Into<PathBuf>) -> Result<Self, ChannelError> {
        Listener::bind_with_limit(path, DEFAULT_LIMIT)
    }

    /// Listens on a new socket at `path`, for channels whose messages hold up to `limit` bytes.
    pub fn bind_with_limit(path: impl Into<PathBuf>, limit: usize) -> Result<Self, ChannelError> {
        if limit == 0 || limit > MAX_LIMIT {
            return Err(ChannelError::LimitInvalid { limit });
        }
        let path = path.into();
        let inner = UnixListener::bind(&path).map_err(ChannelError::Io)?;
        let listener = Listener {
            inner,
            path,
            limit,
            stopped: Arc::default(),
        };
        std::fs::set_permissions(&listener.path, std::fs::Permissions::from_mode(0o600))
            .map_err(ChannelError::Io)?;
        Ok(listener)
    }

    /// The socket's path: the one to grant.
    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Waits for the next connection and gives its channel. After [`AcceptCanceller::cancel`],
    /// a wait ends with [`ChannelError::Cancelled`], and so does every later one.
    pub fn accept(&self) -> Result<Channel<UnixStream>, ChannelError> {
        if self.stopped.load(Ordering::SeqCst) {
            return Err(ChannelError::Cancelled);
        }
        let (stream, _) = self.inner.accept().map_err(ChannelError::Io)?;
        if self.stopped.load(Ordering::SeqCst) {
            return Err(ChannelError::Cancelled);
        }
        Channel::with_limit(stream, self.limit)
    }

    /// A handle that stops [`Listener::accept`] from any thread.
    pub fn canceller(&self) -> AcceptCanceller {
        AcceptCanceller {
            path: self.path.clone(),
            stopped: Arc::clone(&self.stopped),
        }
    }
}

impl Drop for Listener {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Stops a [`Listener`]'s wait for a connection, from any thread.
#[derive(Clone, Debug)]
pub struct AcceptCanceller {
    path: PathBuf,
    stopped: Arc<AtomicBool>,
}

impl AcceptCanceller {
    /// Stops the listener: a waiting `accept` returns [`ChannelError::Cancelled`], woken by a
    /// connection of its own, and so does every later one.
    pub fn cancel(&self) {
        if !self.stopped.swap(true, Ordering::SeqCst) {
            let _ = UnixStream::connect(&self.path);
        }
    }
}
