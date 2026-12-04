//! The process adapter of ampoule (ADR 0001): [`System`] implements the [`Program`] port on this
//! machine. Every program is started in its own process group (a job object on Windows), so
//! everything it starts ends with it, and an interruption or a time limit stops all of it. Output
//! goes to files, never to pipes, so a process left holding one cannot hold the caller.
//!
//! This is the only crate of ampoule with `unsafe` code.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::atomic::AtomicBool;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use ampoule::{
    Error, Execution, Program, Reading, Service, ServiceState, Start, Stderr, Stdout, Stopped,
    TAIL_BYTES,
};

/// How often a running program is checked against its time limit and for an interruption, and a
/// stopping one for its end.
const POLL: Duration = Duration::from_millis(5);

/// Starts programs on this machine.
#[derive(Default)]
pub struct System {
    /// Set when the user interrupts (Ctrl-C). Waits end promptly and stop what they wait for.
    interrupted: Arc<AtomicBool>,
}

impl System {
    /// A system that stops what it waits for when `interrupted` is set, as on Ctrl-C.
    pub fn new(interrupted: Arc<AtomicBool>) -> Self {
        System { interrupted }
    }
}

/// The files that hold a program's kept output.
struct Outputs {
    stdout: Option<File>,
    stderr: Option<File>,
}

/// The command for a start: no shell, empty standard input, its folder and environment, and its
/// output sent where the start says. A service's kept standard output is discarded.
fn command(start: &Start, service: bool) -> Result<(Command, Outputs), Error> {
    let mut command = Command::new(start.program());
    command.args(start.arguments()).stdin(Stdio::null());
    if let Some(dir) = start.working_dir() {
        command.current_dir(dir);
    }
    if start.clears_env() {
        command.env_clear();
    }
    for (key, value) in start.env_changes() {
        match value {
            Some(value) => command.env(key, value),
            None => command.env_remove(key),
        };
    }
    let file = || -> Result<(File, Stdio), Error> {
        let file = tempfile::tempfile().map_err(Error::Machine)?;
        let stdio = Stdio::from(file.try_clone().map_err(Error::Machine)?);
        Ok((file, stdio))
    };
    let stdout = match (start.stdout_to(), service) {
        (Stdout::Inherit, _) => {
            command.stdout(Stdio::inherit());
            None
        }
        (Stdout::Keep, true) => {
            command.stdout(Stdio::null());
            None
        }
        (Stdout::Keep, false) => {
            let (file, stdio) = file()?;
            command.stdout(stdio);
            Some(file)
        }
    };
    let stderr = match start.stderr_to() {
        Stderr::Inherit => {
            command.stderr(Stdio::inherit());
            None
        }
        Stderr::Tail => {
            let (file, stdio) = file()?;
            command.stderr(stdio);
            Some(file)
        }
    };
    Ok((command, Outputs { stdout, stderr }))
}

/// The whole of a file a program wrote.
fn whole(file: &mut File) -> io::Result<Vec<u8>> {
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(0))?;
    file.read_to_end(&mut bytes)?;
    Ok(bytes)
}

/// The last [`TAIL_BYTES`] at most of a file a program writes.
fn tail_of(file: &mut File) -> io::Result<Vec<u8>> {
    let length = file.metadata()?.len();
    let from = length.saturating_sub(TAIL_BYTES as u64);
    let mut bytes = Vec::new();
    file.seek(SeekFrom::Start(from))?;
    file.take(TAIL_BYTES as u64).read_to_end(&mut bytes)?;
    Ok(bytes)
}

impl Program for System {
    fn execute(&self, start: &Start, limit: Option<Duration>) -> Result<Execution, Error> {
        let (mut command, mut outputs) = command(start, false)?;
        let began = Instant::now();
        let (mut child, group) = platform::spawn(&mut command).map_err(Error::not_started)?;
        let waited = platform::wait(&mut child, &group, began, limit, &self.interrupted);
        // Whatever the command left running ends with it, whatever happened to the wait.
        group.kill();
        let waited = waited.map_err(Error::Machine)?;
        if waited.interrupted {
            return Err(Error::Interrupted);
        }
        let stdout = match (&mut outputs.stdout, waited.timed_out) {
            (Some(file), false) => whole(file).map_err(Error::Machine)?,
            _ => Vec::new(),
        };
        let stderr_tail = match &mut outputs.stderr {
            Some(file) => tail_of(file).map_err(Error::Machine)?,
            None => Vec::new(),
        };
        Ok(Execution {
            stdout,
            stderr_tail,
            code: if waited.timed_out {
                None
            } else {
                waited.status.code()
            },
            elapsed: began.elapsed(),
            timed_out: waited.timed_out,
            peak_memory: waited.peak_memory,
        })
    }

    fn start(&self, start: &Start) -> Result<Box<dyn Service>, Error> {
        let (mut command, outputs) = command(start, true)?;
        let (child, group) = platform::spawn(&mut command).map_err(Error::not_started)?;
        Ok(Box::new(Running {
            child,
            group,
            grace: start.grace_time(),
            stderr: outputs.stderr,
            ended: None,
            stopped: None,
        }))
    }
}

/// A service started by [`System`]. Its first process is reaped by [`platform::try_reap`] and
/// [`platform::reap`], which read its peak memory and footprint as they do; never through `Child`.
struct Running {
    child: Child,
    group: platform::Group,
    grace: Duration,
    stderr: Option<File>,
    /// How its first process ended, once it has been reaped.
    ended: Option<Ended>,
    /// Once it has been stopped: what it used, or `None` when that could not be read.
    stopped: Option<Option<Stopped>>,
}

/// How a process ended: its status, its peak memory in bytes, and, on macOS and when it was asked
/// for, its lifetime peak physical footprint in bytes.
#[derive(Clone, Copy)]
struct Ended {
    status: ExitStatus,
    peak_memory: u64,
    peak_footprint: Option<u64>,
}

/// Whether the footprint of a process is read when it ends: a service's is, a command's is not,
/// because a command's [`Execution`] has no footprint.
const FOOTPRINT: bool = true;

impl Service for Running {
    fn state(&mut self) -> Result<ServiceState, Error> {
        if self.ended.is_none() {
            self.ended = platform::try_reap(&mut self.child, FOOTPRINT).map_err(Error::Machine)?;
        }
        Ok(match &self.ended {
            Some(ended) => ServiceState::Exited(ended.status.code()),
            None => ServiceState::Running,
        })
    }

    fn memory(&mut self) -> Result<Option<Reading>, Error> {
        if self.state()? != ServiceState::Running {
            return Ok(None);
        }
        platform::memory_now(&self.child).map_err(Error::Machine)
    }

    fn tail(&mut self) -> Result<Vec<u8>, Error> {
        match &mut self.stderr {
            Some(file) => tail_of(file).map_err(Error::Machine),
            None => Ok(Vec::new()),
        }
    }

    /// Asks the group to end. When its first process has ended, or after the grace time, whatever
    /// remains is killed, and the first process is reaped for its peak memory.
    fn stop(&mut self) -> Result<Stopped, Error> {
        match self.stopped {
            Some(Some(stopped)) => Ok(stopped),
            Some(None) => Err(Error::Machine(io::Error::other(
                "the memory of the service could not be read when it was stopped",
            ))),
            None => {
                let result = self.end();
                // Whatever happened, the service is not stopped twice.
                self.stopped = Some(result.as_ref().ok().copied());
                result.map_err(Error::Machine)
            }
        }
    }
}

impl Running {
    fn end(&mut self) -> io::Result<Stopped> {
        if self.ended.is_none() {
            self.group.terminate();
            let deadline = Instant::now() + self.grace;
            while self.ended.is_none() && Instant::now() < deadline {
                match platform::try_reap(&mut self.child, FOOTPRINT) {
                    Ok(Some(ended)) => self.ended = Some(ended),
                    Ok(None) => thread::sleep(POLL),
                    Err(error) => {
                        self.group.kill();
                        return Err(error);
                    }
                }
            }
        }
        self.group.kill();
        let ended = match self.ended {
            Some(ended) => ended,
            None => {
                let ended = platform::reap(&mut self.child, FOOTPRINT)?;
                self.ended = Some(ended);
                ended
            }
        };
        Ok(Stopped {
            peak_memory: ended.peak_memory,
            peak_footprint: ended.peak_footprint,
        })
    }
}

impl Drop for Running {
    /// Stops the service, unless [`Service::stop`] already has.
    fn drop(&mut self) {
        let _ = self.stop();
    }
}

/// How a command's wait ended: its status, its peak memory in bytes, and why it was stopped, if it
/// was.
struct Waited {
    status: ExitStatus,
    peak_memory: u64,
    timed_out: bool,
    interrupted: bool,
}

/// Process groups, waiting, and memory, for each system, for a command and a service alike.
/// Unix: a process group, and `wait4`, which returns the child's own resource use when it is reaped.
/// Windows: a job object that ends its processes when it closes, and the peak working set read from
/// the process handle after the process exits. Both memory figures are the largest resident memory
/// of the process. macOS also: a service's lifetime peak physical footprint, read with `waitid`
/// (`WNOWAIT`) and `proc_pid_rusage` after it has ended and before `wait4` reaps it.
#[cfg(unix)]
mod platform {
    use std::io;
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::process::{Child, Command, ExitStatus};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use ampoule::Reading;

    use super::{Ended, Waited, POLL};

    /// Reaps the child if it has ended, with its own resource use, without waiting. With
    /// `footprint`, its peak footprint is read first, on macOS.
    pub fn try_reap(child: &mut Child, footprint: bool) -> io::Result<Option<Ended>> {
        wait4(child, libc::WNOHANG, footprint)
    }

    /// Waits until the child has ended, and reaps it with its own resource use. With `footprint`,
    /// its peak footprint is read first, on macOS.
    pub fn reap(child: &mut Child, footprint: bool) -> io::Result<Ended> {
        loop {
            match wait4(child, 0, footprint) {
                Ok(Some(ended)) => return Ok(ended),
                Ok(None) => continue,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(error) => return Err(error),
            }
        }
    }

    fn pid(child: &Child) -> io::Result<libc::pid_t> {
        libc::pid_t::try_from(child.id()).map_err(|_| io::Error::other("a process id out of range"))
    }

    fn wait4(child: &Child, options: libc::c_int, footprint: bool) -> io::Result<Option<Ended>> {
        let pid = pid(child)?;
        #[cfg(target_os = "macos")]
        let peak_footprint = if footprint {
            match footprint_at_end(pid, options)? {
                Some(bytes) => Some(bytes),
                // It has not ended.
                None => return Ok(None),
            }
        } else {
            None
        };
        // Other Unix systems keep no lifetime peak footprint.
        #[cfg(not(target_os = "macos"))]
        let peak_footprint = {
            let _ = footprint;
            None
        };
        let mut status: libc::c_int = 0;
        // SAFETY: `pid` is our own child, reaped only here; `status` and `usage` are valid for
        // writes for the duration of the call.
        let mut usage: libc::rusage = unsafe { std::mem::zeroed() };
        let reaped = unsafe { libc::wait4(pid, &mut status, options, &mut usage) };
        if reaped == pid {
            Ok(Some(Ended {
                status: ExitStatus::from_raw(status),
                peak_memory: peak_bytes(&usage),
                peak_footprint,
            }))
        } else if reaped == -1 {
            Err(io::Error::last_os_error())
        } else {
            Ok(None)
        }
    }

    /// Waits until the child `pid` has ended (or, with `WNOHANG` in `options`, sees whether it has),
    /// without reaping it, and reads the lifetime peak of its physical footprint, which the kernel
    /// keeps on macOS only, while it is a zombie. `None` when it has not ended. The caller reaps it.
    #[cfg(target_os = "macos")]
    fn footprint_at_end(pid: libc::pid_t, options: libc::c_int) -> io::Result<Option<u64>> {
        let id =
            libc::id_t::try_from(pid).map_err(|_| io::Error::other("a process id out of range"))?;
        // SAFETY: `info` is valid for writes for the call. WNOWAIT leaves the child to be reaped by
        // `wait4`, so its process id stays ours while it is read below.
        let mut info: libc::siginfo_t = unsafe { std::mem::zeroed() };
        let flags = libc::WEXITED | libc::WNOWAIT | (options & libc::WNOHANG);
        if unsafe { libc::waitid(libc::P_PID, id, &mut info, flags) } == -1 {
            return Err(io::Error::last_os_error());
        }
        if info.si_pid != pid {
            return Ok(None);
        }
        Ok(Some(rusage(pid)?.ri_lifetime_max_phys_footprint))
    }

    /// The kernel's resource use of our child `pid`, which is running, or ended and not yet reaped.
    #[cfg(target_os = "macos")]
    fn rusage(pid: libc::pid_t) -> io::Result<libc::rusage_info_v4> {
        // SAFETY: `usage` is a `rusage_info_v4`, the struct the flavor RUSAGE_INFO_V4 writes, valid
        // for writes for the call; `pid` is our child, not yet reaped, so its id is still ours.
        let mut usage: libc::rusage_info_v4 = unsafe { std::mem::zeroed() };
        let read = unsafe {
            libc::proc_pid_rusage(
                pid,
                libc::RUSAGE_INFO_V4,
                (&mut usage as *mut libc::rusage_info_v4).cast::<libc::rusage_info_t>(),
            )
        };
        if read != 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(usage)
    }

    /// The memory of a running child now: on macOS its resident size and physical footprint.
    #[cfg(target_os = "macos")]
    pub fn memory_now(child: &Child) -> io::Result<Option<Reading>> {
        let usage = rusage(pid(child)?)?;
        Ok(Some(Reading {
            resident: usage.ri_resident_size,
            footprint: Some(usage.ri_phys_footprint),
        }))
    }

    /// The memory of a running child now: on Linux its resident size, from `/proc`. `None` when the
    /// process is gone, or has ended and has no memory left.
    #[cfg(target_os = "linux")]
    pub fn memory_now(child: &Child) -> io::Result<Option<Reading>> {
        let status = match std::fs::read_to_string(format!("/proc/{}/status", child.id())) {
            Ok(status) => status,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(None),
            Err(error) => return Err(error),
        };
        Ok(resident_from_status(&status).map(|resident| Reading {
            resident,
            footprint: None,
        }))
    }

    /// The `VmRSS` line of a `/proc/<pid>/status` file, in bytes.
    #[cfg(any(target_os = "linux", test))]
    pub fn resident_from_status(status: &str) -> Option<u64> {
        let line = status.lines().find(|line| line.starts_with("VmRSS:"))?;
        let kib: u64 = line
            .trim_start_matches("VmRSS:")
            .trim()
            .trim_end_matches("kB")
            .trim()
            .parse()
            .ok()?;
        Some(kib * 1024)
    }

    /// Other Unix systems are not supported, and have no reading.
    #[cfg(not(any(target_os = "macos", target_os = "linux")))]
    pub fn memory_now(_child: &Child) -> io::Result<Option<Reading>> {
        Err(io::Error::from(io::ErrorKind::Unsupported))
    }

    /// The process group of a started program. Its id is the id of its first process.
    pub struct Group(libc::pid_t);

    pub fn spawn(command: &mut Command) -> io::Result<(Child, Group)> {
        command.process_group(0);
        let child = command.spawn()?;
        let pid = pid(&child)?;
        Ok((child, Group(pid)))
    }

    impl Group {
        /// Asks every process of the group to end.
        pub fn terminate(&self) {
            self.signal(libc::SIGTERM);
        }

        /// Ends every process of the group at once. A group with no process left is not an error.
        pub fn kill(&self) {
            self.signal(libc::SIGKILL);
        }

        fn signal(&self, signal: libc::c_int) {
            // SAFETY: kill(2) with a negative id signals the process group of that id, which this
            // program created in `spawn`. An ended group returns ESRCH, which is ignored. The id
            // could only be reused by a new group after every process of ours has ended and the
            // first one was reaped, a window of microseconds in which a stray signal needs a new
            // group with exactly this id.
            unsafe {
                libc::kill(-self.0, signal);
            }
        }
    }

    pub fn wait(
        child: &mut Child,
        group: &Group,
        start: Instant,
        limit: Option<Duration>,
        interrupted: &AtomicBool,
    ) -> io::Result<Waited> {
        let (mut timed_out, mut was_interrupted) = (false, false);
        loop {
            if let Some(ended) = try_reap(child, false)? {
                return Ok(Waited {
                    status: ended.status,
                    peak_memory: ended.peak_memory,
                    timed_out,
                    interrupted: was_interrupted,
                });
            }
            if !timed_out && !was_interrupted {
                if interrupted.load(Ordering::SeqCst) {
                    group.kill();
                    was_interrupted = true;
                } else if limit.is_some_and(|limit| start.elapsed() >= limit) {
                    group.kill();
                    timed_out = true;
                }
            }
            thread::sleep(POLL);
        }
    }

    /// `ru_maxrss` is in bytes on macOS and in kibibytes elsewhere.
    fn peak_bytes(usage: &libc::rusage) -> u64 {
        let maxrss = u64::try_from(usage.ru_maxrss).unwrap_or(0);
        if cfg!(target_os = "macos") {
            maxrss
        } else {
            maxrss * 1024
        }
    }

    #[cfg(test)]
    mod tests {
        use super::resident_from_status;

        #[test]
        fn the_resident_size_is_read_from_a_status_file_in_bytes() {
            let status = "Name:\tsleep\nVmPeak:\t  8000 kB\nVmRSS:\t    1234 kB\nThreads:\t1\n";
            assert_eq!(resident_from_status(status), Some(1234 * 1024));
            assert_eq!(resident_from_status("Name:\tzombie\nState:\tZ\n"), None);
        }
    }
}

#[cfg(windows)]
mod platform {
    use std::ffi::c_void;
    use std::io;
    use std::os::windows::io::AsRawHandle;
    use std::process::{Child, Command};
    use std::sync::atomic::{AtomicBool, Ordering};
    use std::thread;
    use std::time::{Duration, Instant};

    use ampoule::Reading;
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JobObjectExtendedLimitInformation,
        SetInformationJobObject, TerminateJobObject, JOBOBJECT_EXTENDED_LIMIT_INFORMATION,
        JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
    };
    use windows_sys::Win32::System::ProcessStatus::{
        GetProcessMemoryInfo, PROCESS_MEMORY_COUNTERS,
    };

    use super::{Ended, Waited, POLL};

    /// Reaps the child if it has ended, with its peak working set, without waiting. Windows keeps
    /// no lifetime peak footprint, so none is read.
    pub fn try_reap(child: &mut Child, _footprint: bool) -> io::Result<Option<Ended>> {
        match child.try_wait()? {
            Some(status) => Ok(Some(Ended {
                status,
                peak_memory: counters(child)?.PeakWorkingSetSize as u64,
                peak_footprint: None,
            })),
            None => Ok(None),
        }
    }

    /// Waits until the child has ended, with its peak working set.
    pub fn reap(child: &mut Child, _footprint: bool) -> io::Result<Ended> {
        let status = child.wait()?;
        Ok(Ended {
            status,
            peak_memory: counters(child)?.PeakWorkingSetSize as u64,
            peak_footprint: None,
        })
    }

    /// The memory of a running child now: its working set.
    pub fn memory_now(child: &Child) -> io::Result<Option<Reading>> {
        Ok(Some(Reading {
            resident: counters(child)?.WorkingSetSize as u64,
            footprint: None,
        }))
    }

    /// A job object that holds a started program and everything it starts. Closing it ends them.
    pub struct Group(HANDLE);

    pub fn spawn(command: &mut Command) -> io::Result<(Child, Group)> {
        let group = Group::new()?;
        let mut child = command.spawn()?;
        // SAFETY: both handles are open and ours; the child's stays open while `child` lives.
        let assigned = unsafe { AssignProcessToJobObject(group.0, child.as_raw_handle()) };
        if assigned == 0 {
            let error = io::Error::last_os_error();
            let _ = child.kill();
            return Err(error);
        }
        Ok((child, group))
    }

    impl Group {
        fn new() -> io::Result<Group> {
            // SAFETY: no attributes and no name; the returned handle is checked before use.
            let job = unsafe { CreateJobObjectW(std::ptr::null(), std::ptr::null()) };
            if job.is_null() {
                return Err(io::Error::last_os_error());
            }
            let group = Group(job);
            let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = unsafe { std::mem::zeroed() };
            info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
            let size = u32::try_from(std::mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>())
                .unwrap_or(0);
            // SAFETY: `info` is a valid struct of the class and size given, for the call.
            let set = unsafe {
                SetInformationJobObject(
                    group.0,
                    JobObjectExtendedLimitInformation,
                    (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast::<c_void>(),
                    size,
                )
            };
            if set == 0 {
                return Err(io::Error::last_os_error());
            }
            Ok(group)
        }

        /// Windows has no gentle request for a process to end; the job is ended at once.
        pub fn terminate(&self) {
            self.kill();
        }

        pub fn kill(&self) {
            // SAFETY: the job handle is open. Ending a job with no process left is harmless.
            unsafe {
                TerminateJobObject(self.0, 1);
            }
        }
    }

    impl Drop for Group {
        fn drop(&mut self) {
            // SAFETY: the handle is open and closed once; the job kills what remains on close.
            unsafe {
                CloseHandle(self.0);
            }
        }
    }

    pub fn wait(
        child: &mut Child,
        group: &Group,
        start: Instant,
        limit: Option<Duration>,
        interrupted: &AtomicBool,
    ) -> io::Result<Waited> {
        let (mut timed_out, mut was_interrupted) = (false, false);
        loop {
            if let Some(ended) = try_reap(child, false)? {
                return Ok(Waited {
                    status: ended.status,
                    peak_memory: ended.peak_memory,
                    timed_out,
                    interrupted: was_interrupted,
                });
            }
            if !timed_out && !was_interrupted {
                if interrupted.load(Ordering::SeqCst) {
                    group.kill();
                    was_interrupted = true;
                } else if limit.is_some_and(|limit| start.elapsed() >= limit) {
                    group.kill();
                    timed_out = true;
                }
            }
            thread::sleep(POLL);
        }
    }

    /// The memory counters of the process, which stay readable after it exits while its handle is
    /// open.
    fn counters(child: &Child) -> io::Result<PROCESS_MEMORY_COUNTERS> {
        let mut counters: PROCESS_MEMORY_COUNTERS = unsafe { std::mem::zeroed() };
        let size = u32::try_from(std::mem::size_of::<PROCESS_MEMORY_COUNTERS>()).unwrap_or(0);
        counters.cb = size;
        // SAFETY: the handle belongs to our child and stays open while `child` lives; the counters
        // struct is written by the call, and its size is passed.
        let ok = unsafe { GetProcessMemoryInfo(child.as_raw_handle(), &mut counters, size) };
        if ok == 0 {
            return Err(io::Error::last_os_error());
        }
        Ok(counters)
    }
}
