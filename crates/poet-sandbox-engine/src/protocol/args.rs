//! Runner command-line types, serialization, and parsing for world and clone processes.

use std::ffi::OsString;
use std::path::PathBuf;

use poet_sandbox::{Access, ClonePriority, Hide, World};

use super::PROTOCOL;

/// A grant as the runner takes it: a host folder at a guest path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrantArg {
    /// The host folder.
    pub host: PathBuf,
    /// Its guest path.
    pub guest: String,
    /// Whether the guest's writes to it are refused.
    pub read_only: bool,
}

/// A layer's overlay as the runner takes it: three guest paths, each a grant's or under one.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlayArg {
    /// Where the world sees it.
    pub target: String,
    /// The guest path of the read-only folder under it.
    pub lower: String,
    /// The guest path of the folder its changes are written to.
    pub upper: String,
    /// What the world is not shown of the lower folder.
    pub hide: Hide,
    /// The seeds the world sees under the target.
    pub seeds: Vec<SeedArg>,
}

/// A seed as the runner takes it: a layer image the world sees, read-only, at a path under the
/// overlay's target, its changes going to the upper folder at the same path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedArg {
    /// The layer image on the host.
    pub image: PathBuf,
    /// Its path under the target, as [`poet_sandbox::is_seed_path`] accepts.
    pub path: String,
}

/// A disk as the runner takes it: a layer image whose contents the world sees, read-only, at a
/// guest path.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskArg {
    /// The layer image on the host.
    pub image: PathBuf,
    /// Its guest path.
    pub guest: String,
}

/// The runner's command line.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunnerArgs {
    /// Where it answers the host.
    pub socket: PathBuf,
    /// A folder of the guest's own, for the image and the layers.
    pub scratch: PathBuf,
    /// The world's root folder: the caller's clone, which the commands' writes outside the grants
    /// go to.
    pub root: PathBuf,
    /// The layer image the root folder lies over, when the world's root is an image: the root
    /// folder is then its upper folder, in overlayfs's form.
    pub root_image: Option<PathBuf>,
    /// The grants.
    pub grants: Vec<GrantArg>,
    /// The disks.
    pub disks: Vec<DiskArg>,
    /// The relay's Unix socket, which the guest reaches at its proxy port.
    pub relay: Option<PathBuf>,
    /// The loopback port in the guest where the relay is reached.
    pub proxy_port: u16,
    /// The host ports the guest reaches at its loopback, each with its link's Unix socket.
    pub ports: Vec<(u16, PathBuf)>,
    /// The overlay of a layer, if the world has one.
    pub overlay: Option<OverlayArg>,
    /// The most memory the world may use, in MiB; the machine's when `None`.
    pub memory_mib: Option<u32>,
    /// The most processors the world is told of, 1 or more; poet-vm's count when `None`.
    pub cpus: Option<u8>,
    /// Optional path to a file of caller-supplied image byte ranges to prefetch once on cold start.
    pub read_ahead: Option<PathBuf>,
}

impl RunnerArgs {
    /// The command line for `world`, its socket and its scratch folder.
    pub fn for_world(world: &World, socket: PathBuf, scratch: PathBuf) -> RunnerArgs {
        RunnerArgs {
            socket,
            scratch,
            root: world.image.clone(),
            root_image: world.root_image.clone(),
            grants: world
                .grants
                .iter()
                .map(|grant| GrantArg {
                    host: grant.host.clone(),
                    guest: grant.guest.clone(),
                    read_only: grant.access == Access::ReadOnly,
                })
                .collect(),
            disks: world
                .disks
                .iter()
                .map(|disk| DiskArg {
                    image: disk.image.clone(),
                    guest: disk.guest.clone(),
                })
                .collect(),
            relay: world.relay.clone(),
            proxy_port: world.proxy_port,
            ports: world.ports.clone(),
            overlay: world.overlay.as_ref().map(|overlay| OverlayArg {
                target: overlay.target.clone(),
                lower: overlay.lower.clone(),
                upper: overlay.upper.clone(),
                hide: overlay.hide.clone(),
                seeds: overlay
                    .seeds
                    .iter()
                    .map(|seed| SeedArg {
                        image: seed.image.clone(),
                        path: seed.path.clone(),
                    })
                    .collect(),
            }),
            memory_mib: Some(world.memory_mib),
            cpus: Some(world.cpus),
            read_ahead: None,
        }
    }

    /// The shared images a world's image takes files from, in their order: the root image, then
    /// each disk's, then each seed's.
    pub fn shared_paths(&self) -> Vec<PathBuf> {
        self.root_image
            .iter()
            .chain(self.disks.iter().map(|disk| &disk.image))
            .chain(
                self.overlay
                    .iter()
                    .flat_map(|overlay| overlay.seeds.iter().map(|seed| &seed.image)),
            )
            .cloned()
            .collect()
    }

    /// The words of the command line, `--protocol` first.
    pub fn to_command_line(&self) -> Vec<OsString> {
        let mut words: Vec<OsString> = vec![
            "--protocol".into(),
            PROTOCOL.to_string().into(),
            "--socket".into(),
            self.socket.clone().into(),
            "--scratch".into(),
            self.scratch.clone().into(),
            "--root".into(),
            self.root.clone().into(),
        ];
        if let Some(image) = &self.root_image {
            words.push("--root-image".into());
            words.push(image.clone().into());
        }
        for grant in &self.grants {
            words.push("--grant".into());
            words.push(grant.host.clone().into());
            words.push(grant.guest.clone().into());
            words.push(if grant.read_only { "ro" } else { "rw" }.into());
        }
        for disk in &self.disks {
            words.push("--disk".into());
            words.push(disk.image.clone().into());
            words.push(disk.guest.clone().into());
        }
        if let Some(relay) = &self.relay {
            words.push("--relay".into());
            words.push(relay.clone().into());
        }
        words.push("--proxy-port".into());
        words.push(self.proxy_port.to_string().into());
        for (port, link) in &self.ports {
            words.push("--port".into());
            words.push(port.to_string().into());
            words.push(link.clone().into());
        }
        if let Some(overlay) = &self.overlay {
            words.push("--overlay".into());
            for path in [&overlay.target, &overlay.lower, &overlay.upper] {
                words.push(path.clone().into());
            }
            for pattern in &overlay.hide.review {
                words.push("--review".into());
                words.push(pattern.clone().into());
            }
            if overlay.hide.skip_ignored {
                words.push("--skip-ignored".into());
            }
            for pattern in &overlay.hide.skip {
                words.push("--skip".into());
                words.push(pattern.clone().into());
            }
            for seed in &overlay.seeds {
                words.push("--seed".into());
                words.push(seed.image.clone().into());
                words.push(seed.path.clone().into());
            }
        }
        if let Some(mib) = self.memory_mib {
            words.push("--memory-mib".into());
            words.push(mib.to_string().into());
        }
        if let Some(cpus) = self.cpus {
            words.push("--cpus".into());
            words.push(cpus.to_string().into());
        }
        if let Some(read_ahead) = &self.read_ahead {
            words.push("--read-ahead".into());
            words.push(read_ahead.clone().into());
        }
        words
    }

    /// Reads a command line, `--protocol` already taken off. Every flag but `--grant`, `--disk`
    /// and `--port` once.
    pub fn parse(words: &[OsString]) -> Result<RunnerArgs, String> {
        let (mut socket, mut scratch, mut root, mut relay) = (None, None, None, None);
        let mut root_image = None;
        let mut read_ahead = None;
        let mut proxy_port: Option<u16> = None;
        let (mut memory_mib, mut cpus): (Option<u32>, Option<u8>) = (None, None);
        let mut grants = vec![];
        let mut disks = vec![];
        let mut ports = vec![];
        let mut overlay: Option<OverlayArg> = None;
        let mut hide = Hide::default();
        let mut seeds: Vec<SeedArg> = vec![];
        let port_of = |v: OsString| {
            v.to_str()
                .and_then(|t| t.parse::<u16>().ok())
                .filter(|p| *p != 0)
                .ok_or_else(|| "a port is a number from 1 to 65535".to_string())
        };
        let mut at = 0;
        let value = |at: usize| {
            words
                .get(at)
                .cloned()
                .ok_or_else(|| "a flag without its value".to_string())
        };
        while at < words.len() {
            let flag = words[at].to_string_lossy().into_owned();
            let once = |slot: &mut Option<PathBuf>, v: OsString| {
                if slot.replace(PathBuf::from(v)).is_some() {
                    Err(format!("{flag} twice"))
                } else {
                    Ok(())
                }
            };
            match flag.as_str() {
                "--socket" => once(&mut socket, value(at + 1)?)?,
                "--scratch" => once(&mut scratch, value(at + 1)?)?,
                "--root" => once(&mut root, value(at + 1)?)?,
                "--root-image" => once(&mut root_image, value(at + 1)?)?,
                "--read-ahead" => once(&mut read_ahead, value(at + 1)?)?,
                "--relay" => once(&mut relay, value(at + 1)?)?,
                "--proxy-port" => {
                    if proxy_port.replace(port_of(value(at + 1)?)?).is_some() {
                        return Err("--proxy-port twice".to_string());
                    }
                }
                "--memory-mib" => {
                    let mib = value(at + 1)?
                        .to_str()
                        .and_then(|t| t.parse::<u32>().ok())
                        .filter(|m| *m != 0)
                        .ok_or("the memory is a number of MiB from 1")?;
                    if memory_mib.replace(mib).is_some() {
                        return Err("--memory-mib twice".to_string());
                    }
                }
                "--cpus" => {
                    let n = value(at + 1)?
                        .to_str()
                        .and_then(|t| t.parse::<u8>().ok())
                        .filter(|n| *n != 0)
                        .ok_or("the processors are a number from 1 to 255")?;
                    if cpus.replace(n).is_some() {
                        return Err("--cpus twice".to_string());
                    }
                }
                "--port" => {
                    ports.push((port_of(value(at + 1)?)?, PathBuf::from(value(at + 2)?)));
                    at += 1;
                }
                "--grant" => {
                    let access = value(at + 3)?;
                    let read_only = match access.to_str() {
                        Some("ro") => true,
                        Some("rw") => false,
                        _ => return Err("a grant's access is ro or rw".to_string()),
                    };
                    let guest = value(at + 2)?
                        .into_string()
                        .map_err(|_| "a guest path is text".to_string())?;
                    grants.push(GrantArg {
                        host: PathBuf::from(value(at + 1)?),
                        guest,
                        read_only,
                    });
                    at += 2;
                }
                "--overlay" => {
                    let path = |n: usize| {
                        value(at + n)?
                            .into_string()
                            .map_err(|_| "a guest path is text".to_string())
                    };
                    let given = OverlayArg {
                        target: path(1)?,
                        lower: path(2)?,
                        upper: path(3)?,
                        hide: Hide::default(),
                        seeds: vec![],
                    };
                    if overlay.replace(given).is_some() {
                        return Err("--overlay twice".to_string());
                    }
                    at += 2;
                }
                "--skip-ignored" => {
                    if hide.skip_ignored {
                        return Err("--skip-ignored twice".to_string());
                    }
                    hide.skip_ignored = true;
                    at += 1;
                    continue;
                }
                "--review" | "--skip" => {
                    let pattern = value(at + 1)?
                        .into_string()
                        .map_err(|_| "a pattern is text".to_string())?;
                    if flag == "--skip" {
                        hide.skip.push(pattern);
                    } else {
                        hide.review.push(pattern);
                    }
                }
                "--seed" => {
                    let path = value(at + 2)?
                        .into_string()
                        .ok()
                        .filter(|path| poet_sandbox::is_seed_path(path))
                        .ok_or("a seed's path is relative, without . or ..")?;
                    seeds.push(SeedArg {
                        image: PathBuf::from(value(at + 1)?),
                        path,
                    });
                    at += 1;
                }
                "--disk" => {
                    let guest = value(at + 2)?
                        .into_string()
                        .map_err(|_| "a guest path is text".to_string())?;
                    disks.push(DiskArg {
                        image: PathBuf::from(value(at + 1)?),
                        guest,
                    });
                    at += 1;
                }
                other => return Err(format!("unknown argument {other}")),
            }
            at += 2;
        }
        match overlay.as_mut() {
            Some(overlay) => {
                overlay.hide = hide;
                overlay.seeds = seeds;
            }
            None if hide == Hide::default() && seeds.is_empty() => {}
            None => {
                return Err("--review, --skip, --skip-ignored and --seed need --overlay".to_string())
            }
        }
        Ok(RunnerArgs {
            socket: socket.ok_or("no --socket")?,
            scratch: scratch.ok_or("no --scratch")?,
            root: root.ok_or("no --root")?,
            root_image,
            grants,
            disks,
            relay,
            proxy_port: proxy_port.unwrap_or(poet_sandbox::DEFAULT_PROXY_PORT),
            ports,
            overlay,
            memory_mib,
            cpus,
            read_ahead,
        })
    }
}

/// The command line of a runner that holds one clone of a kept command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CloneArgs {
    /// Where it answers the host.
    pub socket: PathBuf,
    /// The file of the kept world's state.
    pub state: PathBuf,
    /// The layer image the world was kept with.
    pub image: PathBuf,
    /// Shared pack/root/seed images referenced by `image`, in its order.
    pub shared: Vec<PathBuf>,
    /// How the clone's processors stand against other work on the machine.
    pub priority: ClonePriority,
    /// Optional path to caller-supplied image byte ranges to prefetch once before clone runs.
    pub read_ahead: Option<PathBuf>,
}

impl CloneArgs {
    /// The words of the command line, `--protocol` first.
    pub fn to_command_line(&self) -> Vec<OsString> {
        let mut words: Vec<OsString> = vec![
            "--protocol".into(),
            PROTOCOL.to_string().into(),
            "--socket".into(),
            self.socket.clone().into(),
            "--clone".into(),
            self.state.clone().into(),
            "--image".into(),
            self.image.clone().into(),
            "--priority".into(),
            self.priority.as_str().into(),
        ];
        for path in &self.shared {
            words.push("--shared".into());
            words.push(path.clone().into());
        }
        if let Some(read_ahead) = &self.read_ahead {
            words.push("--read-ahead".into());
            words.push(read_ahead.clone().into());
        }
        words
    }
}

/// What a runner's command line asks it to hold.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RunnerLine {
    /// A world of a root folder and grants.
    World(Box<RunnerArgs>),
    /// One clone of a kept command.
    Clone(CloneArgs),
}

impl RunnerLine {
    /// Reads a command line, `--protocol` already taken off: a clone's when it has `--clone`.
    pub fn parse(words: &[OsString]) -> Result<RunnerLine, String> {
        if !words.iter().any(|word| word == "--clone") {
            return RunnerArgs::parse(words).map(|args| RunnerLine::World(Box::new(args)));
        }
        let (mut socket, mut state, mut image, mut read_ahead) = (None, None, None, None);
        let mut shared = Vec::new();
        let mut priority = None;
        let mut pairs = words.chunks(2);
        for pair in &mut pairs {
            let [flag, value] = pair else {
                return Err("a flag without its value".to_string());
            };
            if flag == "--shared" {
                shared.push(PathBuf::from(value));
                continue;
            }
            if flag == "--priority" {
                let named = value
                    .to_str()
                    .and_then(ClonePriority::from_name)
                    .ok_or_else(|| {
                        format!(
                            "--priority is normal, utility or background, not {}",
                            value.to_string_lossy()
                        )
                    })?;
                if priority.replace(named).is_some() {
                    return Err("--priority twice".to_string());
                }
                continue;
            }
            let slot = match flag.to_str() {
                Some("--socket") => &mut socket,
                Some("--clone") => &mut state,
                Some("--image") => &mut image,
                Some("--read-ahead") => &mut read_ahead,
                _ => return Err(format!("unknown argument {}", flag.to_string_lossy())),
            };
            if slot.replace(PathBuf::from(value)).is_some() {
                return Err(format!("{} twice", flag.to_string_lossy()));
            }
        }
        Ok(RunnerLine::Clone(CloneArgs {
            socket: socket.ok_or("no --socket")?,
            state: state.ok_or("no --clone")?,
            image: image.ok_or("no --image")?,
            shared,
            priority: priority.unwrap_or_default(),
            read_ahead,
        }))
    }
}
