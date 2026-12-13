//! The agent binary: the first process of a guest (ADR 0026). It mounts what commands need and the
//! host folders, then listens on vsock and serves each connection on a thread of its own. It only
//! ever runs in a Linux guest.

#[cfg(target_os = "linux")]
fn main() {
    use std::fs::File;
    use std::thread;

    // The agent is the guest's first process (ADR 0026): it mounts and cleans up before it listens.
    ampoule_agent::init::start(
        &std::env::var("AMPOULE_MOUNTS").unwrap_or_default(),
        &std::env::var("AMPOULE_DISKS").unwrap_or_default(),
        &std::env::var("AMPOULE_OVERLAY").unwrap_or_default(),
    );
    // The guest gives back what its file cache holds (ADR 0070).
    thread::spawn(ampoule_agent::memory::watch);
    let listener = match ampoule_agent::sys::listen_vsock(ampoule_wire::PORT) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("ampoule-agent: cannot listen on vsock: {error}");
            std::process::exit(1);
        }
    };
    // With a relay, the guest's HTTP clients reach the host through a loopback port (ADR k5dm), the
    // one the host names at boot (ADR 0033).
    if let Ok(text) = std::env::var("AMPOULE_PROXY_PORT") {
        use std::net::TcpListener;
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        let Some(port) = text.parse::<u16>().ok().filter(|p| *p != 0) else {
            eprintln!("ampoule-agent: AMPOULE_PROXY_PORT is not a port: {text}");
            std::process::exit(1);
        };
        let proxy = TcpListener::bind(("127.0.0.1", port)).unwrap_or_else(|error| {
            eprintln!("ampoule-agent: cannot listen on the proxy port {port}: {error}");
            std::process::exit(1);
        });
        let connect: ampoule_agent::forward::Connect = std::sync::Arc::new(|| {
            let fd: OwnedFd = ampoule_agent::sys::connect_host(ampoule_wire::RELAY_PORT)?;
            Ok(UnixStream::from(fd))
        });
        thread::spawn(move || ampoule_agent::forward::forward(proxy, connect));
    }
    // Each host port the guest may reach, at the guest's own loopback (ADR 0030).
    if let Ok(ports) = std::env::var("AMPOULE_PORTS") {
        use std::net::TcpListener;
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        for port in ports.split(',').filter_map(|p| p.parse::<u16>().ok()) {
            match TcpListener::bind(("127.0.0.1", port)) {
                Ok(listener) => {
                    let connect: ampoule_agent::forward::Connect = std::sync::Arc::new(move || {
                        let fd: OwnedFd = ampoule_agent::sys::connect_host(
                            ampoule_wire::HOST_PORT_BASE + u32::from(port),
                        )?;
                        Ok(UnixStream::from(fd))
                    });
                    thread::spawn(move || ampoule_agent::forward::forward(listener, connect));
                }
                Err(error) => eprintln!("ampoule-agent: cannot listen on port {port}: {error}"),
            }
        }
    }
    loop {
        match ampoule_agent::sys::accept(&listener) {
            Ok(connection) => {
                thread::spawn(move || {
                    let mut from = File::from(connection);
                    let Ok(mut to) = from.try_clone() else { return };
                    if let Err(error) = ampoule_agent::serve(&mut from, &mut to) {
                        eprintln!("ampoule-agent: connection ended: {error}");
                    }
                });
            }
            Err(error) => eprintln!("ampoule-agent: accept failed: {error}"),
        }
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("ampoule-agent: runs only in a Linux guest");
    std::process::exit(1);
}
