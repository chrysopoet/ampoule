//! The agent binary: the first process of a guest (ADR 0032). It mounts what commands need and the
//! host folders, then listens on vsock and serves each connection on a thread of its own. It only
//! ever runs in a Linux guest.

#[cfg(target_os = "linux")]
fn main() {
    use std::fs::File;
    use std::thread;

    // The agent is the guest's first process (ADR 0032): it mounts and cleans up before it listens.
    ampoule_agent::init::start(&std::env::var("AMPOULE_MOUNTS").unwrap_or_default());
    let listener = match ampoule_agent::sys::listen_vsock(ampoule_wire::PORT) {
        Ok(listener) => listener,
        Err(error) => {
            eprintln!("ampoule-agent: cannot listen on vsock: {error}");
            std::process::exit(1);
        }
    };
    // With a relay, the guest's HTTP clients reach the host through a loopback port (ADR 0005).
    if std::env::var_os("AMPOULE_RELAY").is_some() {
        use std::net::TcpListener;
        use std::os::fd::OwnedFd;
        use std::os::unix::net::UnixStream;
        let proxy =
            TcpListener::bind(("127.0.0.1", ampoule_wire::PROXY_PORT)).unwrap_or_else(|error| {
                eprintln!("ampoule-agent: cannot listen on the proxy port: {error}");
                std::process::exit(1);
            });
        let connect: ampoule_agent::forward::Connect = std::sync::Arc::new(|| {
            let fd: OwnedFd = ampoule_agent::sys::connect_host(ampoule_wire::RELAY_PORT)?;
            Ok(UnixStream::from(fd))
        });
        thread::spawn(move || ampoule_agent::forward::forward(proxy, connect));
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
