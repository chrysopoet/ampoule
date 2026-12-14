//! The runner: starts one libkrun microVM and does not return while it runs. It is started by
//! `ampoule-krun` as a service, and its command line is `RunnerArgs` of that crate. It needs the
//! hypervisor entitlement on macOS.

#[cfg(unix)]
fn main() {
    use ampoule_krun::runner::{
        protocol_of_line, RunnerArgs, EXIT_KRUN_FAILED, EXIT_NO_LIBKRUN, EXIT_PROTOCOL, EXIT_USAGE,
        PROTOCOL,
    };
    use ampoule_krun::sys::Krun;

    let words: Vec<String> = std::env::args().skip(1).collect();
    if matches!(words.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        print!("{}", ampoule_krun::runner::help());
        return;
    }
    // Before the rest of the line: a host with another protocol may send flags this runner lacks.
    if protocol_of_line(&words).is_some_and(|sent| sent != PROTOCOL) {
        eprintln!("{PROTOCOL}");
        std::process::exit(EXIT_PROTOCOL)
    }
    let args = RunnerArgs::parse(&words).unwrap_or_else(|message| {
        eprintln!("ampoule-krun-runner: {message}");
        std::process::exit(EXIT_USAGE)
    });
    let krun = Krun::load().unwrap_or_else(|error| {
        eprintln!("ampoule-krun-runner: libkrun cannot be loaded ({error})");
        std::process::exit(EXIT_NO_LIBKRUN)
    });
    let fail = |step: &str, code: i32| -> ! {
        eprintln!("ampoule-krun-runner: {step} failed ({code})");
        std::process::exit(EXIT_KRUN_FAILED)
    };
    let check = |step: &str, result: i32| {
        if result < 0 {
            fail(step, result)
        }
    };

    check("set_log_level", krun.set_log_level(0));
    let ctx = krun.create_ctx();
    check("create_ctx", ctx);
    let ctx = ctx as u32;
    check(
        "set_vm_config",
        krun.set_vm_config(ctx, args.cpus, args.memory_mib),
    );
    // On Linux the guest's freed memory goes back to the host already; on macOS only in replace
    // mode.
    #[cfg(target_os = "macos")]
    check("return_free_memory", krun.return_free_memory(ctx));
    check("set_root", krun.set_root(ctx, &args.image));
    for share in &args.shares {
        check(
            "add_virtiofs",
            krun.add_virtiofs(ctx, &share.tag, &share.host, share.read_only),
        );
    }
    // The read-only disks, in the order the guest names them: each disk's sidecar, then its image
    // (`vda`, `vdb`, `vdc`, ...), attached read-only, and raw only.
    for (n, disk) in args.disks.iter().enumerate() {
        check(
            "add_disk",
            krun.add_disk(ctx, &format!("disk{n}s"), &disk.sidecar, true),
        );
        check(
            "add_disk",
            krun.add_disk(ctx, &format!("disk{n}i"), &disk.image, true),
        );
    }
    // No network device: the implicit vsock device passes the guest's sockets to the host.
    check("disable_implicit_vsock", krun.disable_implicit_vsock(ctx));
    check("add_vsock", krun.add_vsock(ctx));
    if let Some(relay) = &args.relay {
        check(
            "add_vsock_connector",
            krun.add_vsock_connector(ctx, ampoule_wire::RELAY_PORT, relay),
        );
    }
    // Each host port the guest may reach: its vsock port carried to the port's link.
    for (port, socket) in &args.ports {
        check(
            "add_vsock_connector",
            krun.add_vsock_connector(ctx, ampoule_wire::HOST_PORT_BASE + u32::from(*port), socket),
        );
    }
    check(
        "add_vsock_listener",
        krun.add_vsock_listener(ctx, ampoule_wire::PORT, &args.socket),
    );
    let env = vec![
        "PATH=/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin".to_string(),
        "HOME=/root".to_string(),
        format!("AMPOULE_MOUNTS={}", args.mounts_variable()),
        format!("AMPOULE_DISKS={}", args.disks_variable()),
    ];
    // With a relay, the agent serves the proxy port and commands use it for HTTP. The port
    // is the policy's, given at boot, so the image holds none.
    let mut env = env;
    if let Some(overlay) = args.overlay_variable() {
        env.push(format!("AMPOULE_OVERLAY={overlay}"));
    }
    if args.relay.is_some() {
        let proxy = format!("http://127.0.0.1:{}", args.proxy_port);
        env.push(format!("AMPOULE_PROXY_PORT={}", args.proxy_port));
        env.push(format!("HTTP_PROXY={proxy}"));
        env.push(format!("http_proxy={proxy}"));
        // HTTPS goes through the same port, as a tunnel.
        env.push(format!("HTTPS_PROXY={proxy}"));
        env.push(format!("https_proxy={proxy}"));
    }
    if !args.ports.is_empty() {
        let ports: Vec<String> = args
            .ports
            .iter()
            .map(|(port, _)| port.to_string())
            .collect();
        env.push(format!("AMPOULE_PORTS={}", ports.join(",")));
        // A granted port is reached directly at the guest's loopback, not through the relay.
        env.push("no_proxy=127.0.0.1,localhost".to_string());
        env.push("NO_PROXY=127.0.0.1,localhost".to_string());
    }
    check("set_exec", krun.set_exec(ctx, "/sbin/ampoule-agent", &env));
    let result = krun.start_enter(ctx);
    fail("start_enter", result)
}

#[cfg(not(unix))]
fn main() {
    eprintln!("ampoule-krun-runner: this system has no libkrun backend yet");
    std::process::exit(2);
}
