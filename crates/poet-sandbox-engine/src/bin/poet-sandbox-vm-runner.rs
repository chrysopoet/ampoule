//! The runner of one poet-vm guest: see `poet_sandbox_engine::runner`, and `--help`.

#[cfg(unix)]
fn main() {
    use poet_sandbox_engine::protocol::{
        help, protocol_of_line, RunnerLine, EXIT_FAILED, EXIT_NO_PLATFORM, EXIT_PROTOCOL,
        EXIT_USAGE, PROTOCOL,
    };

    let words: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let text: Vec<String> = words
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    if matches!(text.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        print!("{}", help());
        return;
    }
    // Before the rest of the line: a host with another protocol may send flags this runner lacks.
    match protocol_of_line(&text) {
        Some(sent) if sent == PROTOCOL => {}
        Some(_) => {
            eprintln!("{PROTOCOL}");
            std::process::exit(EXIT_PROTOCOL)
        }
        None => {
            eprintln!("poet-sandbox-vm-runner: the command line starts with --protocol {PROTOCOL}");
            std::process::exit(EXIT_USAGE)
        }
    }
    let line = RunnerLine::parse(&words[2..]).unwrap_or_else(|message| {
        eprintln!("poet-sandbox-vm-runner: {message}");
        std::process::exit(EXIT_USAGE)
    });
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    if !has_hypervisor_entitlement() {
        eprintln!("poet-sandbox-vm-runner: sign the runner with the com.apple.security.hypervisor entitlement");
        std::process::exit(poet_sandbox_engine::protocol::EXIT_ENTITLEMENT)
    }
    let mut platform = match poet_vm_hvf::HvfPlatform::new() {
        Ok(platform) => platform,
        Err(poet_vm::Error::NoPlatform) => {
            eprintln!("poet-sandbox-vm-runner: this system has no belljar platform");
            std::process::exit(EXIT_NO_PLATFORM)
        }
        Err(error) => {
            eprintln!("poet-sandbox-vm-runner: the platform cannot start: {error}");
            std::process::exit(EXIT_FAILED)
        }
    };
    let served = match line {
        RunnerLine::World(args) => {
            poet_sandbox_engine::runner::serve_with_read_ahead(*args, &mut platform)
        }
        RunnerLine::Clone(args) => {
            poet_sandbox_engine::runner::serve_clone_with_read_ahead(args, &mut platform)
        }
    };
    if let Err(failure) = served {
        eprintln!("poet-sandbox-vm-runner: {}", failure.message);
        std::process::exit(failure.code)
    }
}

/// Inspect the running image, even if its path has since been replaced.
#[cfg(all(target_os = "macos", target_arch = "aarch64"))]
fn has_hypervisor_entitlement() -> bool {
    use core_foundation::base::{CFAllocatorRef, CFType, CFTypeRef, TCFType};
    use core_foundation::boolean::CFBoolean;
    use core_foundation::error::CFErrorRef;
    use core_foundation::string::{CFString, CFStringRef};
    use std::ptr;

    #[link(name = "Security", kind = "framework")]
    unsafe extern "C" {
        fn SecTaskCreateFromSelf(allocator: CFAllocatorRef) -> CFTypeRef;
        fn SecTaskCopyValueForEntitlement(
            task: CFTypeRef,
            key: CFStringRef,
            error: *mut CFErrorRef,
        ) -> CFTypeRef;
    }

    let key = CFString::new("com.apple.security.hypervisor");
    // SAFETY: Security accepts the default allocator and a null error output.
    // Both Create and Copy return owned references. Keep the task and key
    // alive through the call and wrap each non-null result exactly once.
    unsafe {
        let task = SecTaskCreateFromSelf(ptr::null());
        if task.is_null() {
            return false;
        }
        let task = CFType::wrap_under_create_rule(task);
        let value = SecTaskCopyValueForEntitlement(
            task.as_CFTypeRef(),
            key.as_concrete_TypeRef(),
            ptr::null_mut(),
        );
        !value.is_null()
            && CFType::wrap_under_create_rule(value)
                .downcast::<CFBoolean>()
                .is_some_and(bool::from)
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!("poet-sandbox-vm-runner: this system has no belljar platform");
    std::process::exit(poet_sandbox_engine::protocol::EXIT_NO_PLATFORM);
}
