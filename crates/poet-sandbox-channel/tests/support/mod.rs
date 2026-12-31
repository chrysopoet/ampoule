//! A connection in memory: reads from bytes given, and records every write.
//! Each test file uses part of it.
#![allow(dead_code)]

use std::io::{self, Cursor, Read, Write};
use std::net::Shutdown;
use std::sync::{Arc, Mutex};

use poet_sandbox_channel::Stream;

/// Reads `input`; each write is kept whole, in `writes`. Its clones share both.
#[derive(Clone, Default)]
pub struct Memory {
    pub input: Arc<Mutex<Cursor<Vec<u8>>>>,
    pub writes: Arc<Mutex<Vec<Vec<u8>>>>,
}

impl Memory {
    pub fn reading(bytes: Vec<u8>) -> Memory {
        Memory {
            input: Arc::new(Mutex::new(Cursor::new(bytes))),
            ..Memory::default()
        }
    }

    /// Every byte written, in order.
    pub fn written(&self) -> Vec<u8> {
        self.writes.lock().unwrap().concat()
    }
}

impl Read for Memory {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.input.lock().unwrap().read(buf)
    }
}

impl Write for Memory {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.writes.lock().unwrap().push(buf.to_vec());
        Ok(buf.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl Stream for Memory {
    fn try_clone(&self) -> io::Result<Self> {
        Ok(self.clone())
    }
    fn shutdown(&self, _how: Shutdown) -> io::Result<()> {
        Ok(())
    }
    fn set_nonblocking(&self, _nonblocking: bool) -> io::Result<()> {
        Ok(())
    }
}

/// A frame as the channel writes it: the length, then the kind and the bytes.
pub fn frame(kind: u8, bytes: &[u8]) -> Vec<u8> {
    let mut out = ((1 + bytes.len()) as u32).to_be_bytes().to_vec();
    out.push(kind);
    out.extend_from_slice(bytes);
    out
}
