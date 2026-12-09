//! The calls into libkrun. libkrun is loaded when the runner starts, with `dlopen`, so this crate
//! builds and its other tests run on a machine that has none. The only `unsafe` of this crate is
//! here, and each block says why it is sound.

use std::ffi::{c_char, c_void, CString};
use std::io;
use std::path::Path;

/// The build of libkrun macOS loads: upstream with ampoule's patch, built by `libkrun/build` into
/// `~/.chrysopoet/ampoule/libkrun/<BUILD>/libkrun.dylib` (ADR 0056). It is the `build` line of
/// `libkrun/lock`, which a test keeps equal.
pub const PINNED_BUILD: &str = "1.19.8-ampoule.7";

/// Where libkrun is looked for on Linux, in order, when `AMPOULE_LIBKRUN` does not name it. A bare
/// name goes through the system's own search.
#[cfg(not(target_os = "macos"))]
const NAMES: &[&str] = &["libkrun.so.1", "libkrun.so"];

/// The pinned build's path on this machine.
pub fn pinned_path() -> Option<std::path::PathBuf> {
    let home = std::env::var_os("HOME")?;
    Some(
        std::path::PathBuf::from(home)
            .join(".chrysopoet/ampoule/libkrun")
            .join(PINNED_BUILD)
            .join("libkrun.dylib"),
    )
}

/// The calls of libkrun that the runner makes. Each returns the library's result: zero or more on
/// success, negative on failure.
pub struct Krun {
    handle: *mut c_void,
    create_ctx: unsafe extern "C" fn() -> i32,
    set_log_level: unsafe extern "C" fn(u32) -> i32,
    set_vm_config: unsafe extern "C" fn(u32, u8, u32) -> i32,
    set_root: unsafe extern "C" fn(u32, *const c_char) -> i32,
    add_virtiofs3: unsafe extern "C" fn(u32, *const c_char, *const c_char, u64, bool) -> i32,
    add_disk: unsafe extern "C" fn(u32, *const c_char, *const c_char, bool) -> i32,
    disable_implicit_vsock: unsafe extern "C" fn(u32) -> i32,
    add_vsock: unsafe extern "C" fn(u32, u32) -> i32,
    add_vsock_port2: unsafe extern "C" fn(u32, u32, *const c_char, bool) -> i32,
    set_exec:
        unsafe extern "C" fn(u32, *const c_char, *const *const c_char, *const *const c_char) -> i32,
    start_enter: unsafe extern "C" fn(u32) -> i32,
    #[cfg(target_os = "macos")]
    set_balloon_free_page_reporting_mode: unsafe extern "C" fn(u32, u32) -> i32,
}

/// libkrun's `KRUN_FREE_PAGE_REPORTING_MODE_REPLACE`: the pages the guest reports free are replaced
/// with fresh memory, so macOS takes them back.
#[cfg(target_os = "macos")]
const FREE_PAGE_REPORTING_MODE_REPLACE: u32 = 1;

/// Loads a symbol as the function type `T`.
///
/// # Safety
/// `T` must be the type of the function `name` in the library.
unsafe fn symbol<T: Copy>(handle: *mut c_void, name: &str) -> io::Result<T> {
    let c_name = CString::new(name).expect("a symbol name has no NUL");
    // SAFETY: `handle` is a handle that `dlopen` returned and `c_name` is a valid C string.
    let address = unsafe { libc::dlsym(handle, c_name.as_ptr()) };
    if address.is_null() {
        return Err(io::Error::other(format!("libkrun has no {name}")));
    }
    assert_eq!(std::mem::size_of::<T>(), std::mem::size_of::<*mut c_void>());
    // SAFETY: the caller says `T` is the function's type, and it is as large as a pointer.
    Ok(unsafe { std::mem::transmute_copy::<*mut c_void, T>(&address) })
}

impl Krun {
    /// Loads libkrun: from the file `AMPOULE_LIBKRUN` names if it is set; else, on macOS, the pinned
    /// build alone, since the system's lists a folder that holds a deleted path as not empty (ADR
    /// 0056); else from the usual places.
    pub fn load() -> io::Result<Krun> {
        if let Some(path) = std::env::var_os("AMPOULE_LIBKRUN") {
            return Krun::open(Path::new(&path).to_string_lossy().as_ref());
        }
        #[cfg(target_os = "macos")]
        {
            let path = pinned_path().ok_or_else(|| io::Error::other("HOME is not set"))?;
            if !path.is_file() {
                return Err(io::Error::other(format!(
                    "the patched libkrun {PINNED_BUILD} is not built at {}; run libkrun/build in ampoule's repository",
                    path.display()
                )));
            }
            Krun::open(path.to_string_lossy().as_ref())
        }
        #[cfg(not(target_os = "macos"))]
        {
            let mut last = io::Error::other("libkrun was not looked for");
            for name in NAMES {
                match Krun::open(name) {
                    Ok(krun) => return Ok(krun),
                    Err(error) => last = error,
                }
            }
            Err(last)
        }
    }

    fn open(name: &str) -> io::Result<Krun> {
        let c_name = CString::new(name).map_err(io::Error::other)?;
        // SAFETY: `c_name` is a valid C string that lives through the call.
        let handle = unsafe { libc::dlopen(c_name.as_ptr(), libc::RTLD_NOW | libc::RTLD_LOCAL) };
        if handle.is_null() {
            return Err(io::Error::other(format!("cannot load {name}")));
        }
        // SAFETY: each type below is the signature of that function in `libkrun.h`.
        unsafe {
            Ok(Krun {
                handle,
                create_ctx: symbol(handle, "krun_create_ctx")?,
                set_log_level: symbol(handle, "krun_set_log_level")?,
                set_vm_config: symbol(handle, "krun_set_vm_config")?,
                set_root: symbol(handle, "krun_set_root")?,
                add_virtiofs3: symbol(handle, "krun_add_virtiofs3")?,
                add_disk: symbol(handle, "krun_add_disk")?,
                disable_implicit_vsock: symbol(handle, "krun_disable_implicit_vsock")?,
                add_vsock: symbol(handle, "krun_add_vsock")?,
                add_vsock_port2: symbol(handle, "krun_add_vsock_port2")?,
                set_exec: symbol(handle, "krun_set_exec")?,
                start_enter: symbol(handle, "krun_start_enter")?,
                #[cfg(target_os = "macos")]
                set_balloon_free_page_reporting_mode: symbol(
                    handle,
                    "krun_set_balloon_free_page_reporting_mode",
                )?,
            })
        }
    }

    /// Sets how much libkrun logs (0 is none).
    pub fn set_log_level(&self, level: u32) -> i32 {
        // SAFETY: takes one integer.
        unsafe { (self.set_log_level)(level) }
    }

    /// Makes a context for one VM, and returns its number (negative on failure).
    pub fn create_ctx(&self) -> i32 {
        // SAFETY: takes nothing.
        unsafe { (self.create_ctx)() }
    }

    /// Sets the processors and memory (MiB) of the VM.
    pub fn set_vm_config(&self, ctx: u32, cpus: u8, memory_mib: u32) -> i32 {
        // SAFETY: takes integers.
        unsafe { (self.set_vm_config)(ctx, cpus, memory_mib) }
    }

    /// Gives the memory the guest frees back to macOS (ADR 0070). The guest reports its free pages
    /// through the balloon device; by default libkrun `madvise`s them, which on macOS releases
    /// nothing the guest has written to, so a world would hold the most it ever touched until it
    /// ends. In replace mode libkrun swaps those pages for fresh ones, which macOS takes back.
    #[cfg(target_os = "macos")]
    pub fn return_free_memory(&self, ctx: u32) -> i32 {
        // SAFETY: takes integers.
        unsafe {
            (self.set_balloon_free_page_reporting_mode)(ctx, FREE_PAGE_REPORTING_MODE_REPLACE)
        }
    }

    /// Makes `path` the root of the guest, shared over virtio-fs.
    pub fn set_root(&self, ctx: u32, path: &Path) -> i32 {
        let Some(path) = c_path(path) else { return -22 };
        // SAFETY: `path` is a valid C string that lives through the call, which copies it.
        unsafe { (self.set_root)(ctx, path.as_ptr()) }
    }

    /// Shares the host folder `path` with the guest under `tag`, read-only when asked.
    pub fn add_virtiofs(&self, ctx: u32, tag: &str, path: &Path, read_only: bool) -> i32 {
        let (Ok(tag), Some(path)) = (CString::new(tag), c_path(path)) else {
            return -22;
        };
        // SAFETY: both are valid C strings that live through the call, which copies them.
        unsafe { (self.add_virtiofs3)(ctx, tag.as_ptr(), path.as_ptr(), 0, read_only) }
    }

    /// Attaches the raw disk image `path` to the guest as a block device named `id`, read-only when
    /// asked. libkrun opens only raw images by this call, which is why the runner uses it: another
    /// format could name other files of the host.
    pub fn add_disk(&self, ctx: u32, id: &str, path: &Path, read_only: bool) -> i32 {
        let (Ok(id), Some(path)) = (CString::new(id), c_path(path)) else {
            return -22;
        };
        // SAFETY: both are valid C strings that live through the call, which copies them.
        unsafe { (self.add_disk)(ctx, id.as_ptr(), path.as_ptr(), read_only) }
    }

    /// Gives the guest no network device: turns off the implicit vsock device that passes the
    /// guest's sockets to the host.
    pub fn disable_implicit_vsock(&self, ctx: u32) -> i32 {
        // SAFETY: takes one integer.
        unsafe { (self.disable_implicit_vsock)(ctx) }
    }

    /// Adds a vsock device with no socket-passing features.
    pub fn add_vsock(&self, ctx: u32) -> i32 {
        // SAFETY: takes integers.
        unsafe { (self.add_vsock)(ctx, 0) }
    }

    /// Makes libkrun listen on the Unix socket `socket` on the host, and pass each connection to
    /// the guest's vsock `port`.
    pub fn add_vsock_listener(&self, ctx: u32, port: u32, socket: &Path) -> i32 {
        let Some(socket) = c_path(socket) else {
            return -22;
        };
        // SAFETY: `socket` is a valid C string that lives through the call, which copies it.
        unsafe { (self.add_vsock_port2)(ctx, port, socket.as_ptr(), true) }
    }

    /// Lets the guest connect to the host's vsock `port`, which libkrun passes to the Unix socket
    /// `socket` (where the relay listens).
    pub fn add_vsock_connector(&self, ctx: u32, port: u32, socket: &Path) -> i32 {
        let Some(socket) = c_path(socket) else {
            return -22;
        };
        // SAFETY: as in `add_vsock_listener`; the flag says the guest, not the host, starts connections.
        unsafe { (self.add_vsock_port2)(ctx, port, socket.as_ptr(), false) }
    }

    /// Sets the program the guest starts: `path` in its root, with no arguments, and `env` as
    /// `NAME=value` strings.
    pub fn set_exec(&self, ctx: u32, path: &str, env: &[String]) -> i32 {
        let Ok(path) = CString::new(path) else {
            return -22;
        };
        let Ok(env) = env
            .iter()
            .map(|e| CString::new(e.as_str()))
            .collect::<Result<Vec<_>, _>>()
        else {
            return -22;
        };
        let mut env_pointers: Vec<*const c_char> = env.iter().map(|e| e.as_ptr()).collect();
        env_pointers.push(std::ptr::null());
        let no_arguments: [*const c_char; 1] = [std::ptr::null()];
        // SAFETY: the strings and both arrays live through the call, which copies them, and both
        // arrays end with a null pointer as the function requires.
        unsafe {
            (self.set_exec)(
                ctx,
                path.as_ptr(),
                no_arguments.as_ptr(),
                env_pointers.as_ptr(),
            )
        }
    }

    /// Starts the VM and does not return unless that fails; then it returns the error.
    pub fn start_enter(&self, ctx: u32) -> i32 {
        // SAFETY: takes one integer. A context that was configured above is valid.
        unsafe { (self.start_enter)(ctx) }
    }
}

impl Drop for Krun {
    fn drop(&mut self) {
        // SAFETY: `handle` came from `dlopen` and is closed once. The function pointers are not
        // used after the struct is dropped.
        unsafe {
            libc::dlclose(self.handle);
        }
    }
}

fn c_path(path: &Path) -> Option<CString> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(path.as_os_str().as_bytes()).ok()
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_pinned_build_is_the_one_the_lock_names() {
        let lock = include_str!("../../../libkrun/lock");
        let build = lock
            .lines()
            .find_map(|line| line.strip_prefix("build "))
            .expect("a build line");
        assert_eq!(build.trim(), super::PINNED_BUILD);
    }
}
