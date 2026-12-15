//! A terminal command's pseudo-terminal (ADR nbn5): the runner keeps its controlling side, and the
//! world gets the terminal as its standard streams. The host's keys are written to the controlling
//! side, except the interrupt and quit keys while the terminal sends signals, which go to the world
//! as signals, as a line discipline sends them to its foreground group.

use std::fs::File;
use std::io;
use std::os::fd::OwnedFd;

use belljar::TerminalSignal;

/// The interrupt and quit keys of a terminal whose settings send signals (`ISIG`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Keys {
    /// The interrupt key (`VINTR`).
    pub interrupt: u8,
    /// The quit key (`VQUIT`).
    pub quit: u8,
}

/// The signal a key sends on a terminal with `keys`, if any. A key of 0 sends nothing, as a
/// control character set to 0 is turned off.
pub fn signal_of(byte: u8, keys: Option<Keys>) -> Option<TerminalSignal> {
    let keys = keys?;
    match byte {
        0 => None,
        b if b == keys.interrupt => Some(TerminalSignal::Interrupt),
        b if b == keys.quit => Some(TerminalSignal::Quit),
        _ => None,
    }
}

/// A pseudo-terminal: the side the runner writes keys to and reads output from, and the terminal
/// the world gets.
pub struct Pty {
    /// The controlling side.
    pub master: File,
    /// The terminal.
    pub slave: OwnedFd,
}

#[cfg(target_os = "macos")]
mod sys {
    use std::fs::File;
    use std::io;
    use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};

    use super::{Keys, Pty};

    #[repr(C)]
    struct Winsize {
        rows: u16,
        cols: u16,
        x: u16,
        y: u16,
    }

    unsafe extern "C" {
        fn openpty(
            master: *mut i32,
            slave: *mut i32,
            name: *mut u8,
            termp: *const u8,
            winp: *const Winsize,
        ) -> i32;
        fn ioctl(fd: i32, request: u64, ...) -> i32;
        fn tcgetattr(fd: i32, t: *mut [u64; 9]) -> i32;
    }

    /// Darwin's `TIOCSWINSZ`, `ISIG`, and the places of `VINTR` and `VQUIT` in `c_cc`.
    const TIOCSWINSZ: u64 = 0x8008_7467;
    const ISIG: u64 = 0x80;
    const VINTR: usize = 8;
    const VQUIT: usize = 9;

    pub fn open(rows: u16, cols: u16) -> io::Result<Pty> {
        let (mut master, mut slave) = (0, 0);
        let size = Winsize {
            rows,
            cols,
            x: 0,
            y: 0,
        };
        // SAFETY: two descriptors are written, and the size is read.
        let r = unsafe {
            openpty(
                &mut master,
                &mut slave,
                std::ptr::null_mut(),
                std::ptr::null(),
                &size,
            )
        };
        if r != 0 {
            return Err(io::Error::last_os_error());
        }
        // SAFETY: both descriptors were just made, and are owned here alone.
        Ok(unsafe {
            Pty {
                master: File::from_raw_fd(master),
                slave: OwnedFd::from_raw_fd(slave),
            }
        })
    }

    pub fn resize(master: &File, rows: u16, cols: u16) -> io::Result<()> {
        let size = Winsize {
            rows,
            cols,
            x: 0,
            y: 0,
        };
        // SAFETY: the size is read by the call.
        match unsafe { ioctl(master.as_raw_fd(), TIOCSWINSZ, &size) } {
            0 => Ok(()),
            _ => Err(io::Error::last_os_error()),
        }
    }

    /// The keys of the terminal whose controlling side is `master`, which reads its settings.
    pub fn keys(master: &File) -> Option<Keys> {
        let mut t = [0u64; 9];
        // SAFETY: Darwin's `struct termios` is 72 bytes, the size of `t`.
        if unsafe { tcgetattr(master.as_raw_fd(), &mut t) } != 0 || t[3] & ISIG == 0 {
            return None;
        }
        // `c_cc` follows the four flag words.
        let cc = t[4]
            .to_ne_bytes()
            .into_iter()
            .chain(t[5].to_ne_bytes())
            .collect::<Vec<u8>>();
        Some(Keys {
            interrupt: cc[VINTR],
            quit: cc[VQUIT],
        })
    }
}

#[cfg(not(target_os = "macos"))]
mod sys {
    use std::fs::File;
    use std::io;
    use std::os::fd::OwnedFd;

    use super::{Keys, Pty};

    // belljar runs worlds on macOS alone, so no terminal is made elsewhere.
    pub fn open(_rows: u16, _cols: u16) -> io::Result<Pty> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    pub fn resize(_master: &File, _rows: u16, _cols: u16) -> io::Result<()> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    pub fn keys(_master: &File) -> Option<Keys> {
        None
    }
}

impl Pty {
    /// A pseudo-terminal of `rows` and `cols`.
    pub fn open(rows: u16, cols: u16) -> io::Result<Pty> {
        sys::open(rows, cols)
    }

    /// Gives the terminal a new size, which its program reads after `SIGWINCH`.
    pub fn resize(&self, rows: u16, cols: u16) -> io::Result<()> {
        sys::resize(&self.master, rows, cols)
    }

    /// The keys that send signals now, or `None` while the terminal sends none.
    pub fn keys(&self) -> Option<Keys> {
        sys::keys(&self.master)
    }

    /// The controlling side alone, which keeps no copy of the terminal: its output ends once the
    /// terminal's last copy is closed.
    pub fn controller(&self) -> io::Result<Controller> {
        Ok(Controller {
            master: self.master.try_clone()?,
        })
    }
}

/// A terminal's controlling side: what the host's keys are written to.
pub struct Controller {
    /// The controlling side.
    pub master: File,
}

impl Controller {
    /// Gives the terminal a new size, which its program reads after `SIGWINCH`.
    pub fn resize(&self, rows: u16, cols: u16) -> io::Result<()> {
        sys::resize(&self.master, rows, cols)
    }

    /// The keys that send signals now, or `None` while the terminal sends none.
    pub fn keys(&self) -> Option<Keys> {
        sys::keys(&self.master)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_interrupt_and_quit_keys_send_signals_only_while_the_terminal_sends_them() {
        let keys = Some(Keys {
            interrupt: 3,
            quit: 0x1c,
        });
        assert_eq!(signal_of(3, keys), Some(TerminalSignal::Interrupt));
        assert_eq!(signal_of(0x1c, keys), Some(TerminalSignal::Quit));
        assert_eq!(signal_of(b'a', keys), None);
        assert_eq!(signal_of(3, None), None, "a raw terminal sends no signal");
        let off = Some(Keys {
            interrupt: 0,
            quit: 0,
        });
        assert_eq!(signal_of(0, off), None, "a key set to 0 is off");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn a_new_terminal_sends_signals_on_its_usual_keys_and_takes_a_size() {
        let pty = Pty::open(24, 80).unwrap();
        assert_eq!(
            pty.keys(),
            Some(Keys {
                interrupt: 3,
                quit: 0x1c
            })
        );
        pty.resize(40, 100).unwrap();
        // Read from the controlling side, as the key forwarder reads them: a raw terminal sends
        // no signal.
        let control = pty.controller().unwrap();
        let mut t = [0u64; 9];
        unsafe extern "C" {
            fn tcgetattr(fd: i32, t: *mut [u64; 9]) -> i32;
            fn tcsetattr(fd: i32, when: i32, t: *const [u64; 9]) -> i32;
        }
        use std::os::fd::AsRawFd;
        // SAFETY: Darwin's `struct termios` is 72 bytes, the size of `t`.
        unsafe {
            assert_eq!(tcgetattr(pty.slave.as_raw_fd(), &mut t), 0);
            t[3] &= !0x80; // ISIG
            assert_eq!(tcsetattr(pty.slave.as_raw_fd(), 0, &t), 0);
        }
        assert_eq!(control.keys(), None);
    }
}
