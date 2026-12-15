//! What the host tells the runner, and how the runner answers. The runner is a program of its own,
//! so its command line and its exit codes are its interface.

use std::path::PathBuf;

use ampoule_sandbox::{Access, World};

/// The number of the runner's command line. Any change that a runner built before it would
/// not accept raises it. The host sends it first, and a runner with another number refuses at once.
pub const PROTOCOL: u32 = 2;
/// The runner exited because the host sent another [`PROTOCOL`]. Its standard error is then its own
/// number, alone, which [`protocol_of_runner`] reads.
pub const EXIT_PROTOCOL: i32 = 5;
/// The runner exited because its command line was wrong.
pub const EXIT_USAGE: i32 = 2;
/// The runner exited because it found no libkrun.
pub const EXIT_NO_LIBKRUN: i32 = 3;
/// The runner exited because a call into libkrun failed.
pub const EXIT_KRUN_FAILED: i32 = 4;

/// The protocol number a command line starts with, or `None` when it does not start with one. The
/// runner reads it before the rest, so a line from a newer host is refused for its number and not
/// for a flag the runner does not know.
pub fn protocol_of_line(words: &[String]) -> Option<u32> {
    match words {
        [flag, number, ..] if flag == "--protocol" => number.parse().ok(),
        _ => None,
    }
}

/// The number a runner prints on standard error when it exits with [`EXIT_PROTOCOL`], or `None`
/// when that is anything but a number.
pub fn protocol_of_runner(output: &[u8]) -> Option<u32> {
    std::str::from_utf8(output).ok()?.trim().parse().ok()
}

/// What `ampoule-krun-runner --help` prints: the program's purpose, its protocol and its exit codes,
/// built from the constants so it cannot drift from them.
pub fn help() -> String {
    format!(
        "ampoule-krun-runner: starts one libkrun microVM and does not return while it runs.\n\
         It is started by the ampoule-krun library, which builds its command line; run it by hand\n\
         only to look at it.\n\
         \n\
         Usage: ampoule-krun-runner --protocol {PROTOCOL} --image DIR --memory MIB --cpus N --socket PATH\n\
         \x20                          --proxy-port PORT [--relay PATH] [--port PORT PATH]...\n\
         \x20                          [--share TAG HOST GUEST ro|rw]... [--disk SIDECAR IMAGE GUEST]...\n\
         \x20                          [--overlay TARGET LOWER UPPER WORK]\n\
         \n\
         --protocol must come first. This runner has protocol {PROTOCOL}: a line with another number is\n\
         refused, and standard error is that number alone.\n\
         \n\
         Exit codes:\n\
         \x20 {EXIT_USAGE}  the command line was wrong\n\
         \x20 {EXIT_NO_LIBKRUN}  libkrun cannot be loaded\n\
         \x20 {EXIT_KRUN_FAILED}  a call into libkrun failed\n\
         \x20 {EXIT_PROTOCOL}  the host sent another protocol number\n"
    )
}

/// A host folder shared with the guest.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Share {
    /// The virtio-fs tag the guest mounts it by.
    pub tag: String,
    /// The folder on the host.
    pub host: PathBuf,
    /// The guest's path for it.
    pub guest: String,
    /// Whether the guest may not write to it. The host enforces it as well.
    pub read_only: bool,
}

/// A read-only disk attached to the guest: its sidecar, then its image, as two block devices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskArg {
    /// The sidecar on the host: the file system the agent mounts.
    pub sidecar: PathBuf,
    /// The image file on the host: the sidecar's extra device.
    pub image: PathBuf,
    /// The guest's path for it. The agent mounts the disk there.
    pub guest: String,
}

/// Everything the runner needs to start one VM.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerArgs {
    /// The folder that is the guest's root.
    pub image: PathBuf,
    /// The guest's memory, in MiB.
    pub memory_mib: u32,
    /// The guest's processors.
    pub cpus: u8,
    /// The Unix socket on the host that libkrun creates for the agent's vsock port.
    pub socket: PathBuf,
    /// The host folders the guest gets.
    pub shares: Vec<Share>,
    /// The read-only disks the guest gets, in the order they are attached. Each is two block devices,
    /// its sidecar and then its image, so the first disk is `vda` and `vdb`, the second `vdc` and
    /// `vdd`, and so on: the guest's root is a virtio-fs folder and not a disk.
    pub disks: Vec<DiskArg>,
    /// The relay's Unix socket, which the guest reaches at vsock port 6000.
    pub relay: Option<PathBuf>,
    /// The host ports the guest may reach, each with its link's Unix socket.
    pub ports: Vec<(u16, PathBuf)>,
    /// The loopback port in the guest where the agent takes requests to the relay.
    pub proxy_port: u16,
    /// The overlay the agent mounts over a layer: target, lower, upper and work, as guest
    /// paths.
    pub overlay: Option<[String; 4]>,
}

impl RunnerArgs {
    /// The arguments for the VM of `world`, whose agent is reached at `socket`.
    pub fn for_world(world: &World, socket: impl Into<PathBuf>) -> RunnerArgs {
        RunnerArgs {
            image: world.image.clone(),
            memory_mib: world.memory_mib,
            cpus: world.cpus,
            socket: socket.into(),
            relay: world.relay.clone(),
            ports: world.ports.clone(),
            proxy_port: world.proxy_port,
            overlay: world.overlay.as_ref().map(|o| {
                [
                    o.target.clone(),
                    o.lower.clone(),
                    o.upper.clone(),
                    o.work.clone(),
                ]
            }),
            disks: world
                .disks
                .iter()
                .map(|disk| DiskArg {
                    sidecar: disk.sidecar.clone(),
                    image: disk.image.clone(),
                    guest: disk.guest.clone(),
                })
                .collect(),
            shares: world
                .grants
                .iter()
                .enumerate()
                .map(|(n, grant)| Share {
                    tag: format!("g{n}"),
                    host: grant.host.clone(),
                    guest: grant.guest.clone(),
                    read_only: grant.access == Access::ReadOnly,
                })
                .collect(),
        }
    }

    /// The command line of the runner, without its own name.
    pub fn to_command_line(&self) -> Vec<String> {
        let path = |p: &PathBuf| p.to_string_lossy().into_owned();
        let mut line = vec![
            "--protocol".to_string(),
            PROTOCOL.to_string(),
            "--image".to_string(),
            path(&self.image),
            "--memory".to_string(),
            self.memory_mib.to_string(),
            "--cpus".to_string(),
            self.cpus.to_string(),
            "--socket".to_string(),
            path(&self.socket),
            "--proxy-port".to_string(),
            self.proxy_port.to_string(),
        ];
        if let Some(relay) = &self.relay {
            line.extend(["--relay".to_string(), path(relay)]);
        }
        for (port, socket) in &self.ports {
            line.extend(["--port".to_string(), port.to_string(), path(socket)]);
        }
        for share in &self.shares {
            line.extend([
                "--share".to_string(),
                share.tag.clone(),
                path(&share.host),
                share.guest.clone(),
                if share.read_only { "ro" } else { "rw" }.to_string(),
            ]);
        }
        for disk in &self.disks {
            line.extend([
                "--disk".to_string(),
                path(&disk.sidecar),
                path(&disk.image),
                disk.guest.clone(),
            ]);
        }
        if let Some(overlay) = &self.overlay {
            line.push("--overlay".to_string());
            line.extend(overlay.iter().cloned());
        }
        line
    }

    /// Reads a command line made by [`RunnerArgs::to_command_line`]. A word it does not know, a
    /// value that is missing or not a number, and a repeated or absent required flag are refused,
    /// with a message for people.
    pub fn parse(words: &[String]) -> Result<RunnerArgs, String> {
        let (mut image, mut memory, mut cpus, mut socket) = (None, None, None, None);
        let mut relay = None;
        let mut proxy_port = None;
        let mut shares = vec![];
        let mut disks = vec![];
        let mut ports = vec![];
        let mut overlay = None;
        let mut protocol = None;
        let mut words = words.iter();
        let value = |words: &mut std::slice::Iter<String>, flag: &str| {
            words.next().cloned().ok_or(format!("{flag} needs a value"))
        };
        while let Some(flag) = words.next() {
            match flag.as_str() {
                "--protocol" => {
                    let text = value(&mut words, flag)?;
                    let n: u32 = text
                        .parse()
                        .map_err(|_| format!("--protocol is not a number: {text}"))?;
                    if n != PROTOCOL {
                        return Err(format!("--protocol {n} is not this runner's {PROTOCOL}"));
                    }
                    set(&mut protocol, flag, n)?
                }
                "--image" => set(&mut image, flag, PathBuf::from(value(&mut words, flag)?))?,
                "--socket" => set(&mut socket, flag, PathBuf::from(value(&mut words, flag)?))?,
                "--memory" => {
                    let text = value(&mut words, flag)?;
                    let n: u32 = text
                        .parse()
                        .map_err(|_| format!("--memory is not a number: {text}"))?;
                    if n == 0 {
                        return Err("--memory must be more than 0".to_string());
                    }
                    set(&mut memory, flag, n)?
                }
                "--cpus" => {
                    let text = value(&mut words, flag)?;
                    let n: u8 = text
                        .parse()
                        .map_err(|_| format!("--cpus is not a number: {text}"))?;
                    if n == 0 {
                        return Err("--cpus must be more than 0".to_string());
                    }
                    set(&mut cpus, flag, n)?
                }
                "--relay" => set(&mut relay, flag, PathBuf::from(value(&mut words, flag)?))?,
                "--proxy-port" => {
                    let text = value(&mut words, flag)?;
                    let port: u16 = text
                        .parse()
                        .ok()
                        .filter(|p| *p != 0)
                        .ok_or(format!("--proxy-port is not a port: {text}"))?;
                    set(&mut proxy_port, flag, port)?
                }
                "--port" => {
                    let text = value(&mut words, flag)?;
                    let port: u16 = text
                        .parse()
                        .ok()
                        .filter(|p| *p != 0)
                        .ok_or(format!("--port is not a port: {text}"))?;
                    ports.push((port, PathBuf::from(value(&mut words, flag)?)));
                }
                "--share" => {
                    let tag = value(&mut words, flag)?;
                    let host = PathBuf::from(value(&mut words, flag)?);
                    let guest = value(&mut words, flag)?;
                    let read_only = match value(&mut words, flag)?.as_str() {
                        "ro" => true,
                        "rw" => false,
                        other => return Err(format!("a share is ro or rw, not {other}")),
                    };
                    shares.push(Share {
                        tag,
                        host,
                        guest,
                        read_only,
                    });
                }
                "--disk" => {
                    let sidecar = PathBuf::from(value(&mut words, flag)?);
                    let image = PathBuf::from(value(&mut words, flag)?);
                    let guest = value(&mut words, flag)?;
                    disks.push(DiskArg {
                        sidecar,
                        image,
                        guest,
                    });
                }
                "--overlay" => {
                    let paths = [
                        value(&mut words, flag)?,
                        value(&mut words, flag)?,
                        value(&mut words, flag)?,
                        value(&mut words, flag)?,
                    ];
                    set(&mut overlay, flag, paths)?;
                }
                other => return Err(format!("unknown argument {other}")),
            }
        }
        // First, so a host that predates the protocol is told so, not that some other flag is missing.
        if protocol.is_none() {
            return Err(format!(
                "--protocol is required: the host that started this runner is older than it, \
                 so rebuild the host against this ampoule (this runner has protocol {PROTOCOL})"
            ));
        }
        let args = RunnerArgs {
            image: need(image, "--image")?,
            memory_mib: need(memory, "--memory")?,
            cpus: need(cpus, "--cpus")?,
            socket: need(socket, "--socket")?,
            relay,
            ports,
            proxy_port: need(proxy_port, "--proxy-port")?,
            shares,
            disks,
            overlay,
        };
        Ok(args)
    }

    /// The `AMPOULE_MOUNTS` the first process of the guest reads: `TAG=PATH:ro|rw`, separated by
    /// commas. Guest paths hold no comma, colon or space (`World::validate`).
    pub fn mounts_variable(&self) -> String {
        self.shares
            .iter()
            .map(|s| {
                format!(
                    "{}={}:{}",
                    s.tag,
                    s.guest,
                    if s.read_only { "ro" } else { "rw" }
                )
            })
            .collect::<Vec<_>>()
            .join(",")
    }
}

impl RunnerArgs {
    /// The `AMPOULE_OVERLAY` the first process of the guest reads: `TARGET:LOWER:UPPER:WORK`, or
    /// nothing when there is no overlay. Guest paths hold no colon (`World::validate`).
    pub fn overlay_variable(&self) -> Option<String> {
        self.overlay.as_ref().map(|paths| paths.join(":"))
    }

    /// The `AMPOULE_DISKS` the first process of the guest reads: the guest path of each disk, in the
    /// order the disks are attached, separated by commas. The agent mounts the first's sidecar,
    /// `/dev/vda`, with `/dev/vdb` as its extra device, the second's `/dev/vdc` with `/dev/vdd`, and
    /// so on, read-only.
    pub fn disks_variable(&self) -> String {
        self.disks
            .iter()
            .map(|d| d.guest.as_str())
            .collect::<Vec<_>>()
            .join(",")
    }
}

fn need<T>(found: Option<T>, flag: &str) -> Result<T, String> {
    found.ok_or(format!("{flag} is required"))
}

fn set<T>(slot: &mut Option<T>, flag: &str, value: T) -> Result<(), String> {
    if slot.replace(value).is_some() {
        return Err(format!("{flag} given twice"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use ampoule_sandbox::Grant;

    fn world() -> World {
        World {
            root_image: None,
            image: "/images/root".into(),
            image_digest: "0000000000000000000000000000000000000000000000000000000000000000".into(),
            grants: vec![
                Grant {
                    host: "/data/work dir".into(),
                    guest: "/work".into(),
                    access: Access::ReadWrite,
                },
                Grant {
                    host: "/data/vendor".into(),
                    guest: "/vendor".into(),
                    access: Access::ReadOnly,
                },
            ],
            memory_mib: 512,
            cpus: 2,
            relay: None,
            trust: None,
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            overlay: None,
            disks: vec![],
        }
    }

    #[test]
    fn the_command_line_survives_a_round_trip_even_with_a_space_in_a_path() {
        let args = RunnerArgs::for_world(&world(), "/tmp/ak/agent.sock");
        assert_eq!(RunnerArgs::parse(&args.to_command_line()), Ok(args));
    }

    #[test]
    fn the_help_names_the_protocol_and_every_exit_code() {
        let help = help();
        assert!(help.contains(&format!("protocol {PROTOCOL}")));
        for code in [EXIT_USAGE, EXIT_NO_LIBKRUN, EXIT_KRUN_FAILED, EXIT_PROTOCOL] {
            assert!(
                help.contains(&format!("  {code}  ")),
                "exit {code} is named"
            );
        }
        let line = RunnerArgs::for_world(&world(), "/s").to_command_line();
        for flag in line.iter().filter(|w| w.starts_with("--")) {
            assert!(help.contains(flag.as_str()), "{flag} is named");
        }
    }

    #[test]
    fn the_command_line_of_a_fixed_world_is_pinned() {
        // A change to this line is a change of the protocol: raise `PROTOCOL` with it.
        let world = World {
            disks: vec![ampoule_sandbox::Disk {
                image: "/store/pack.img".into(),
                sidecar: "/store/pack.img.sidecar".into(),
                guest: "/toolchains/rust".into(),
            }],
            ..world()
        };
        let line = RunnerArgs::for_world(&world, "/tmp/ak/agent.sock").to_command_line();
        let words: Vec<&str> = line.iter().map(String::as_str).collect();
        assert_eq!(
            words,
            [
                "--protocol",
                "2",
                "--image",
                "/images/root",
                "--memory",
                "512",
                "--cpus",
                "2",
                "--socket",
                "/tmp/ak/agent.sock",
                "--proxy-port",
                "27631",
                "--share",
                "g0",
                "/data/work dir",
                "/work",
                "rw",
                "--share",
                "g1",
                "/data/vendor",
                "/vendor",
                "ro",
                "--disk",
                "/store/pack.img.sidecar",
                "/store/pack.img",
                "/toolchains/rust"
            ]
        );
        assert_eq!(PROTOCOL, 2);
    }

    #[test]
    fn the_protocol_is_read_from_the_start_of_a_line_before_the_rest() {
        let words = |w: &[&str]| w.iter().map(|s| s.to_string()).collect::<Vec<_>>();
        assert_eq!(
            protocol_of_line(&words(&["--protocol", "7", "--new-flag"])),
            Some(7)
        );
        assert_eq!(protocol_of_line(&words(&["--image", "/i"])), None);
        assert_eq!(protocol_of_line(&words(&["--protocol", "x"])), None);
        assert_eq!(protocol_of_line(&[]), None);
        assert_eq!(protocol_of_runner(b"4\n"), Some(4));
        assert_eq!(protocol_of_runner(b"unknown argument"), None);
        assert_eq!(protocol_of_runner(b""), None);
    }

    #[test]
    fn a_line_without_this_protocol_is_refused() {
        let line = RunnerArgs::for_world(&world(), "/s").to_command_line();
        assert!(RunnerArgs::parse(&line[2..])
            .unwrap_err()
            .contains("--protocol is required"));
        let mut other = line.clone();
        other[1] = "99".to_string();
        assert!(RunnerArgs::parse(&other)
            .unwrap_err()
            .contains("not this runner's"));
        other[1] = "x".to_string();
        assert!(RunnerArgs::parse(&other)
            .unwrap_err()
            .contains("not a number"));
    }

    #[test]
    fn each_grant_has_its_own_tag_and_access() {
        let args = RunnerArgs::for_world(&world(), "/s");
        assert_eq!(args.mounts_variable(), "g0=/work:rw,g1=/vendor:ro");
        assert!(!args.shares[0].read_only && args.shares[1].read_only);
        assert_eq!(
            RunnerArgs::for_world(
                &World {
                    grants: vec![],
                    ..world()
                },
                "/s"
            )
            .mounts_variable(),
            ""
        );
    }

    #[test]
    fn a_bad_command_line_is_refused_with_a_message() {
        let line = RunnerArgs::for_world(&world(), "/s").to_command_line();
        let words = |extra: &[&str]| -> Vec<String> {
            line.iter()
                .cloned()
                .chain(extra.iter().map(|s| s.to_string()))
                .collect()
        };
        let refused = |words: Vec<String>| RunnerArgs::parse(&words).unwrap_err();
        assert!(refused(vec![]).contains("--protocol is required"));
        assert!(refused(words(&[])[2..].to_vec()).contains("is older than it"));
        assert!(refused(words(&[])[..2].to_vec()).contains("--image is required"));
        assert!(refused(words(&["--surprise"])).contains("unknown"));
        assert!(refused(words(&["--cpus", "3"])).contains("twice"));
        assert!(refused(words(&["--share", "g9", "/h", "/g", "maybe"])).contains("ro or rw"));
        assert!(refused(words(&["--share", "g9"])).contains("needs a value"));
        let bad = |flag: &str, value: &str| {
            let mut w = words(&[]);
            let at = w.iter().position(|x| x == flag).unwrap();
            w[at + 1] = value.to_string();
            refused(w)
        };
        assert!(bad("--memory", "lots").contains("not a number"));
        assert!(bad("--memory", "0").contains("more than 0"));
        assert!(bad("--cpus", "256").contains("not a number"));
        assert!(bad("--cpus", "0").contains("more than 0"));
        assert!(bad("--proxy-port", "0").contains("not a port"));
        assert!(bad("--proxy-port", "65536").contains("not a port"));
        assert!(refused(words(&["--proxy-port", "3128"])).contains("twice"));
        let without: Vec<String> = {
            let at = line.iter().position(|x| x == "--proxy-port").unwrap();
            [&line[..at], &line[at + 2..]].concat()
        };
        assert!(refused(without).contains("--proxy-port is required"));
    }

    #[test]
    fn the_proxy_port_of_the_world_is_on_the_command_line() {
        let args = RunnerArgs::for_world(
            &World {
                proxy_port: 3128,
                ..world()
            },
            "/s",
        );
        let line = args.to_command_line();
        let at = line.iter().position(|w| w == "--proxy-port").unwrap();
        assert_eq!(line[at + 1], "3128");
        assert_eq!(RunnerArgs::parse(&line).map(|a| a.proxy_port), Ok(3128));
    }

    #[test]
    fn the_disks_survive_a_round_trip_and_name_the_variable_in_order() {
        let mut args = RunnerArgs::for_world(&world(), "/run/agent.sock");
        args.disks = vec![
            DiskArg {
                sidecar: PathBuf::from("/store/a pack.img.sidecar"),
                image: PathBuf::from("/store/a pack.img"),
                guest: "/toolchains/rust".into(),
            },
            DiskArg {
                sidecar: PathBuf::from("/store/b.img.sidecar"),
                image: PathBuf::from("/store/b.img"),
                guest: "/toolchains/gcc".into(),
            },
        ];
        let back = RunnerArgs::parse(&args.to_command_line()).expect("the line parses");
        assert_eq!(back, args);
        assert_eq!(args.disks_variable(), "/toolchains/rust,/toolchains/gcc");
        assert_eq!(
            RunnerArgs::for_world(&world(), "/s").disks_variable(),
            "",
            "no disks, no variable text"
        );
    }

    #[test]
    fn a_disk_with_a_missing_value_is_refused() {
        let mut line = RunnerArgs::for_world(&world(), "/s").to_command_line();
        line.extend([
            "--disk".to_string(),
            "/a.sidecar".to_string(),
            "/a.img".to_string(),
        ]);
        assert!(RunnerArgs::parse(&line).is_err());
    }
}

#[cfg(test)]
mod relay_tests {
    use super::*;
    use ampoule_sandbox::Grant;

    #[test]
    fn the_relay_socket_is_on_the_command_line_only_when_the_world_has_one() {
        let world = World {
            root_image: None,
            image: "/images/root".into(),
            image_digest: "0000000000000000000000000000000000000000000000000000000000000000".into(),
            grants: vec![Grant {
                host: "/data".into(),
                guest: "/work".into(),
                access: Access::ReadWrite,
            }],
            memory_mib: 256,
            cpus: 1,
            relay: Some("/tmp/ak/relay.sock".into()),
            trust: None,
            ports: vec![],
            proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
            overlay: None,
            disks: vec![],
        };
        let args = RunnerArgs::for_world(&world, "/tmp/ak/agent.sock");
        let line = args.to_command_line();
        let at = line
            .iter()
            .position(|w| w == "--relay")
            .expect("a relay flag");
        assert_eq!(line[at + 1], "/tmp/ak/relay.sock");
        assert_eq!(RunnerArgs::parse(&line), Ok(args));

        let without = RunnerArgs::for_world(
            &World {
                relay: None,
                trust: None,
                ..world
            },
            "/s",
        );
        assert!(!without.to_command_line().iter().any(|w| w == "--relay"));
    }
}
