//! The runner's work: it packs the world's image, then answers the host on its Unix socket, one
//! connection at a time, until it is stopped (ADR nbn5). Before each command, a turn, it refreshes
//! the image from the folders, so the command sees them as the host has them when it starts. A
//! command it is asked to keep runs with no layer until it waits for its standard input, and the
//! world is kept there for clones; a runner started for a clone runs that one clone when the host
//! sends its input ([`serve_clone`]). The binary `ampoule-belljar-runner` gives it belljar's
//! platform; a test gives it a fake one.
//!
//! belljar's VM belongs to the thread that made it, so every run happens on the thread that calls
//! [`serve`]. A command's standard output and error are pipes of the runner's, and a thread for each
//! sends what the command writes to the host as it comes. A thread for each run watches the host's
//! connection: the host closes it at a time limit or an interruption, and the run is then
//! cancelled, its output so far already sent.

use std::fs;
use std::io::{self, Read};
use std::num::NonZeroU32;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use poet_proc::NotStarted;
use poet_sandbox::{ClonePriority, Stream, Unseen, OUTPUT_LIMIT};
use poet_sandbox_wire::{read_request, write_frame, Request, RunRequest};
use poet_vm::{Cancel, Platform, Signaller, Streams, TerminalSignal};
use poet_vm_image::build::{Previous, Refresh};
use poet_vm_image::layer::LayerView;
use poet_vm_image::Kind;

use crate::apply::{check_seed_folder, seed_folder, write_changes, Lower, Target};
use crate::command::{environment, find_program, lookup, path_of};
use crate::compose::{Composed, ImageBytes, ImageSource, OverlaySource, Place};
use crate::protocol::{
    kept_files, read_asked, read_read_ahead_file, Answer, Asked, CloneArgs, End, GrantArg,
    OverlayArg, RunnerArgs, ANSWER_LIMIT, EXIT_FAILED, OUTPUT_PIECE,
};
use crate::terminal::{signal_of, Controller, Pty};

#[cfg(all(test, target_os = "macos", target_arch = "aarch64"))]
mod canary;

/// Why the runner stopped: the exit code it ends with, and its words for standard error.
#[derive(Debug)]
pub struct Failure {
    /// One of the runner's exit codes.
    pub code: i32,
    /// What failed, for a person.
    pub message: String,
}

fn failed(what: &str, detail: impl std::fmt::Display) -> Failure {
    Failure {
        code: EXIT_FAILED,
        message: format!("{what}: {detail}"),
    }
}

/// The world as the runner keeps it: the folders it is made of, and its image as packed last.
/// The world's boundary port: the guest's loopback reaches the relay at the proxy port and each
/// host port's link at its own port, over the Unix sockets the host opened; nothing else is
/// reached (ADR nbn5).
#[derive(Clone)]
struct Loopback {
    links: Vec<(u16, PathBuf)>,
}

/// `ECONNREFUSED`, `ENETUNREACH` and `ENOENT`, as a guest with no such link gets them.
const REFUSED: i32 = 111;
const UNREACHABLE: i32 = 101;
const NO_SUCH_PATH: i32 = 2;

impl Loopback {
    /// The port of `args`, or `None` when the world reaches nothing: then no socket is made.
    fn of(args: &RunnerArgs) -> Option<Loopback> {
        let mut links = args.ports.clone();
        if let Some(relay) = &args.relay {
            links.push((args.proxy_port, relay.clone()));
        }
        (!links.is_empty()).then_some(Loopback { links })
    }
}

impl poet_vm::boundary::Boundary for Loopback {
    fn decide(&self, crossing: &poet_vm::boundary::Crossing) -> poet_vm::boundary::Decision {
        use poet_vm::boundary::{Address, Crossing, Decision, Link};
        let Crossing::Connect { address } = crossing;
        let refuse = |errno| Decision::Refuse { errno };
        match address {
            Address::Inet { ip, port } if ip.is_loopback() => {
                match self.links.iter().find(|(p, _)| p == port) {
                    Some((_, path)) => match std::os::unix::net::UnixStream::connect(path) {
                        Ok(stream) => Decision::Link(Link::from(stream)),
                        Err(_) => refuse(REFUSED),
                    },
                    None => refuse(REFUSED),
                }
            }
            Address::Inet { .. } => refuse(UNREACHABLE),
            Address::Unix { .. } => refuse(NO_SUCH_PATH),
        }
    }
}

struct WorldState {
    args: RunnerArgs,
    targets: Vec<Target>,
    /// The layer's overlay: its target, and its lower and upper folders on the host.
    overlay: Option<(String, PathBuf, PathBuf)>,
    /// What the world is not shown of the overlay's lower folder.
    unseen: Option<Arc<Unseen>>,
    /// Each disk's image, mapped once, by its guest path.
    disks: Vec<(String, ImageBytes)>,
    /// Each seed of the overlay, its image mapped once.
    seeds: Vec<Seeded>,
    /// The root image, mapped once, when the root folder lies over one.
    root_image: Option<ImageBytes>,
    /// Whether the image now mapped takes files from the shared images: not when it was packed
    /// with every file's bytes, for a kept world.
    image_shares: bool,
    image_path: PathBuf,
    /// The base the image keeps its unchanged files' data in, when a refresh made it: the image
    /// that was packed whole, which every later refresh of the line keeps as its base until carboy
    /// writes the line's next image whole again.
    base_path: Option<PathBuf>,
    packs: u64,
    mapped: Option<poet_vm_layer::MappedImage>,
    /// When the image was last known to hold the folders: the start of the pack that made it, or
    /// of a later refresh that found nothing changed. carboy reads a file modified just before it
    /// again, since its time may not show the change.
    checked: (i64, u32),
    /// How many worlds were kept for clones.
    kept: u32,
}

/// A seed as the runner keeps it: its image under its folder in the overlay's upper folder, which
/// takes the guest's writes there.
struct Seeded {
    /// The seed's path under the overlay's target, relative.
    path: String,
    /// Its guest path: the overlay's target and `path`.
    guest: String,
    /// Its folder in the overlay's upper folder.
    folder: PathBuf,
    /// Its image's file, and its bytes, mapped once.
    image: PathBuf,
    bytes: ImageBytes,
}

/// A command ready to run: its program's path in the image, its arguments, its environment and its
/// folder.
struct Ready {
    path: Vec<u8>,
    args: Vec<Vec<u8>>,
    env: Vec<Vec<u8>>,
    dir: Vec<u8>,
    /// The world's paths that take no write: its read-only grants and its disks.
    read_only: Vec<Vec<u8>>,
    /// The most memory the world may use, in MiB, and the processors it is told of.
    memory_mib: Option<u32>,
    cpus: Option<NonZeroU32>,
}

impl Ready {
    /// The world that runs the command over the image at `image`, on its base if it has one, with
    /// the shared images it takes files from, in their order.
    fn world(self, image: &Path, base: Option<&Path>, shared: &[PathBuf]) -> poet_vm::World {
        let world = poet_vm::World::at(self.path)
            .args(self.args)
            .env(self.env)
            .dir(self.dir)
            .read_only(self.read_only);
        let world = match self.memory_mib {
            Some(mib) => world.memory(u64::from(mib) << 20),
            None => world,
        };
        let world = match self.cpus {
            Some(cpus) => world.cpus(cpus),
            None => world,
        };
        let world = shared
            .iter()
            .fold(world.image(image), |world, path| world.shared(path));
        match base {
            Some(base) => world.base(base),
            None => world,
        }
    }
}

/// The end of a run that belljar ended with `error`.
fn end_of(error: poet_vm::Error) -> End {
    match error {
        poet_vm::Error::UnknownCall { nr } => End::UnknownCall(nr),
        poet_vm::Error::OutOfMemory { .. } => End::OutOfMemory,
        error => End::Failed(error.to_string()),
    }
}

/// What a run gives when nothing ran.
fn not_run(end: End) -> Answer {
    Answer::Ran {
        end,
        stdout: vec![],
        stderr: vec![],
        truncated: false,
    }
}

/// Now, in seconds and nanoseconds since the Unix epoch.
fn now() -> (i64, u32) {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_secs() as i64, d.subsec_nanos()))
        .unwrap_or((0, 0))
}

/// The carboy image at `path`, mapped read-only.
fn map_disk(path: &Path) -> Result<ImageBytes, Failure> {
    let what = || format!("mapping the disk {}", path.display());
    let file = fs::File::open(path).map_err(|e| failed(&what(), e))?;
    // SAFETY: the mapping is read-only, and a disk's image is never written in place: the host
    // writes a new one and renames it into place.
    let map = unsafe { memmap2::Mmap::map(&file) }.map_err(|e| failed(&what(), e))?;
    Ok(std::sync::Arc::new(map))
}

/// Adds `at`, the world's path of the host folder `host`, and the world's path of every folder
/// under it, to `found`. A folder that cannot be read is still added, and not entered. A folder
/// that `unseen` hides, which is the view of the folder `root`, is neither added nor entered.
fn folders_under(
    host: &Path,
    at: Vec<u8>,
    found: &mut Vec<Vec<u8>>,
    unseen: Option<(&Unseen, &Path)>,
) {
    let entries = fs::read_dir(host);
    found.push(at.clone());
    for entry in entries.into_iter().flatten().flatten() {
        if !entry.file_type().is_ok_and(|kind| kind.is_dir()) {
            continue;
        }
        let hidden = unseen.is_some_and(|(unseen, root)| {
            entry
                .path()
                .strip_prefix(root)
                .is_ok_and(|relative| unseen.hides_itself(relative, poet_sandbox::Kind::Directory))
        });
        if hidden {
            continue;
        }
        let name = entry.file_name();
        let name = name.as_encoded_bytes();
        let path = if at.is_empty() {
            name.to_vec()
        } else {
            [at.as_slice(), b"/", name].concat()
        };
        folders_under(&entry.path(), path, found, unseen);
    }
}

/// Whether the guest path `path` is `at` or under it.
fn is_under(path: &str, at: &str) -> bool {
    path == at
        || path
            .strip_prefix(at)
            .is_some_and(|rest| rest.starts_with('/'))
}

/// The grants the world shows: all but those that hold an overlay's lower and upper folders, which
/// the world sees only through the overlay.
fn shown<'g>(
    grants: &'g [GrantArg],
    overlay: Option<&'g OverlayArg>,
) -> impl Iterator<Item = &'g GrantArg> {
    grants.iter().filter(move |grant| {
        overlay.is_none_or(|overlay| {
            !is_under(&overlay.lower, &grant.guest) && !is_under(&overlay.upper, &grant.guest)
        })
    })
}

/// The host folder at the guest path `guest`: under the deepest grant that holds it.
fn host_of<'g>(grants: &'g [GrantArg], guest: &str) -> Option<&'g GrantArg> {
    grants
        .iter()
        .filter(|grant| is_under(guest, &grant.guest))
        .max_by_key(|grant| grant.guest.len())
}

/// An overlay's target, and its lower and upper folders on the host, found under the grants; the
/// upper folder is made if it is not there yet.
fn overlay_folders(
    grants: &[GrantArg],
    overlay: &OverlayArg,
) -> Result<(String, PathBuf, PathBuf), Failure> {
    let folder = |guest: &str| -> Result<(PathBuf, bool), Failure> {
        let grant = host_of(grants, guest).ok_or_else(|| {
            failed(
                "finding the overlay's folders",
                format!("no grant holds {guest}"),
            )
        })?;
        let rest = &guest[grant.guest.len()..];
        Ok((
            grant.host.join(rest.trim_start_matches('/')),
            grant.read_only,
        ))
    };
    let (lower, _) = folder(&overlay.lower)?;
    let (upper, read_only) = folder(&overlay.upper)?;
    if read_only {
        return Err(failed(
            "finding the overlay's folders",
            format!("{} is under a read-only grant", overlay.upper),
        ));
    }
    fs::create_dir_all(&upper).map_err(|e| failed("making the overlay's upper folder", e))?;
    Ok((overlay.target.clone(), lower, upper))
}

impl WorldState {
    fn new(args: RunnerArgs) -> Result<WorldState, Failure> {
        let root_image = match &args.root_image {
            Some(path) => {
                let bytes = map_disk(path)?;
                ImageSource::new(bytes.clone())
                    .map_err(|e| failed(&format!("the root image {}", path.display()), e.detail))?;
                Some(bytes)
            }
            None => None,
        };
        // Over a root image, the root folder is its upper folder.
        let mut targets = vec![Target {
            at: vec![],
            host: args.root.clone(),
            writable: true,
            lower: root_image.clone().map(Lower::Image),
        }];
        let overlay = match &args.overlay {
            Some(overlay) => Some(overlay_folders(&args.grants, overlay)?),
            None => None,
        };
        for grant in shown(&args.grants, args.overlay.as_ref()) {
            targets.push(Target {
                at: Place::new(&grant.guest, &grant.host).at,
                host: grant.host.clone(),
                writable: !grant.read_only,
                lower: None,
            });
        }
        if let Some((guest, lower, upper)) = &overlay {
            targets.push(Target {
                at: Place::new(guest, upper).at,
                host: upper.clone(),
                writable: true,
                lower: Some(Lower::Folder(lower.clone())),
            });
        }
        // Each seed lies over its folder in the upper folder, which takes the guest's writes under
        // it; the image takes none.
        let mut seeds = vec![];
        if let (Some((guest, lower, upper)), Some(arg)) = (&overlay, &args.overlay) {
            for seed in &arg.seeds {
                let bytes = map_disk(&seed.image)?;
                ImageSource::new(bytes.clone())
                    .map_err(|e| failed(&format!("the seed {}", seed.image.display()), e.detail))?;
                let folder = seed_folder(upper, lower, &seed.path)
                    .map_err(|e| failed(&format!("making the seed's folder {}", seed.path), e))?;
                let at = format!("{}/{}", guest.trim_end_matches('/'), seed.path);
                targets.push(Target {
                    at: Place::new(&at, &folder).at,
                    host: folder.clone(),
                    writable: true,
                    lower: Some(Lower::Image(bytes.clone())),
                });
                seeds.push(Seeded {
                    path: seed.path.clone(),
                    guest: at,
                    folder,
                    image: seed.image.clone(),
                    bytes,
                });
            }
        }
        let mut disks = vec![];
        for disk in &args.disks {
            let bytes = map_disk(&disk.image)?;
            // The image is checked once here, so every later read of it can open it.
            ImageSource::new(bytes.clone())
                .map_err(|e| failed(&format!("the disk {}", disk.image.display()), e.detail))?;
            // A disk takes no write: the world refuses a write under it, as under a read-only
            // grant.
            targets.push(Target {
                at: Place::new(&disk.guest, &disk.image).at,
                host: disk.image.clone(),
                writable: false,
                lower: None,
            });
            disks.push((disk.guest.clone(), bytes));
        }
        Ok(WorldState {
            image_path: PathBuf::new(),
            base_path: None,
            targets,
            unseen: match (&overlay, &args.overlay) {
                (Some((_, lower, _)), Some(arg)) => Some(Arc::new(Unseen::new(lower, &arg.hide))),
                _ => None,
            },
            overlay,
            disks,
            seeds,
            root_image,
            image_shares: false,
            args,
            packs: 0,
            mapped: None,
            checked: (0, 0),
            kept: 0,
        })
    }

    /// The root, the grants, the disks, the overlay and its seeds, as one source. The root image
    /// is shared image 0 when there is one, and the disks' images, then the seeds', are the shared
    /// images after it, in order ([`WorldState::shared_paths`]).
    fn composed(&self) -> Composed {
        let places = shown(&self.args.grants, self.args.overlay.as_ref())
            .map(|grant| Place::new(&grant.guest, &grant.host))
            .collect();
        let root = match &self.root_image {
            Some(bytes) => Composed::over_image(
                &self.args.root,
                ImageSource::new(bytes.clone())
                    .expect("checked when mapped")
                    .shared_as(0),
                places,
            ),
            None => Composed::new(&self.args.root, places),
        };
        let first = u16::from(self.root_image.is_some());
        let composed =
            self.disks
                .iter()
                .zip(first..)
                .fold(root, |composed, ((guest, bytes), index)| {
                    let image = ImageSource::new(bytes.clone())
                        .expect("checked when mapped")
                        .shared_as(index);
                    composed.with_image(guest, image)
                });
        let composed = match &self.overlay {
            Some((guest, lower, upper)) => {
                let mut source = OverlaySource::new(lower, upper);
                if let Some(unseen) = &self.unseen {
                    source = source.hiding(unseen.clone());
                }
                composed.with_overlay(guest, lower, source)
            }
            None => composed,
        };
        let first = first + self.disks.len() as u16;
        self.seeds
            .iter()
            .zip(first..)
            .fold(composed, |composed, (seed, index)| {
                let image = ImageSource::new(seed.bytes.clone())
                    .expect("checked when mapped")
                    .shared_as(index);
                let source = OverlaySource::over(Box::new(image), &seed.folder);
                composed.with_seed(&seed.guest, &seed.folder, source)
            })
    }

    /// Checks that each seed's folder, and every folder on the way to it in the upper folder, is
    /// still a folder: the world's image is never packed through a link there, nor its changes
    /// written through one.
    fn check_seeds(&self) -> Result<(), Failure> {
        let Some((_, _, upper)) = &self.overlay else {
            return Ok(());
        };
        for seed in &self.seeds {
            check_seed_folder(upper, &seed.path)
                .map_err(|e| failed(&format!("the seed's folder {}", seed.path), e))?;
        }
        Ok(())
    }

    /// What a refresh may trust of the image before: over a root image, every folder but those that
    /// lie in a host folder (the root folder, the grants, a layer's folders), since an image never
    /// changes, so a turn lists the root image's folders only where the root folder has one too.
    /// With no root image, nothing: the walk lists every folder, as before.
    fn hint(&self) -> poet_vm_image::journal::Hint {
        use poet_vm_image::journal::{Dirty, Hint, WalkReason};
        if self.root_image.is_none() {
            return Hint::Everything(WalkReason::NoToken);
        }
        let mut dirty = vec![];
        let folders = self
            .targets
            .iter()
            .filter(|target| {
                target.writable || !self.args.disks.iter().any(|d| d.image == target.host)
            })
            .flat_map(|target| {
                let lower = match &target.lower {
                    Some(Lower::Folder(lower)) => Some(lower.clone()),
                    _ => None,
                };
                std::iter::once(target.host.clone())
                    .chain(lower)
                    .map(move |host| (target.at.clone(), host))
            });
        for (at, host) in folders {
            let unseen = self
                .unseen
                .as_deref()
                .filter(|_| {
                    self.overlay
                        .as_ref()
                        .is_some_and(|(_, lower, _)| *lower == host)
                })
                .map(|unseen| (unseen, host.as_path()));
            folders_under(&host, at, &mut dirty, unseen);
        }
        dirty.sort();
        dirty.dedup();
        Hint::Folders(
            dirty
                .into_iter()
                .map(|path| Dirty {
                    path,
                    subtree: false,
                })
                .collect(),
        )
    }

    /// The shared images the mapped image takes files from, in their order: the root image, then
    /// each disk's; none for an image packed with every file's bytes.
    fn mapped_shared(&self) -> Vec<PathBuf> {
        if self.image_shares {
            self.shared_paths()
        } else {
            vec![]
        }
    }

    /// The shared images a world's image takes files from, in their order: the root image, then
    /// each disk's, then each seed's.
    fn shared_paths(&self) -> Vec<PathBuf> {
        self.args
            .root_image
            .iter()
            .chain(self.args.disks.iter().map(|disk| &disk.image))
            .chain(self.seeds.iter().map(|seed| &seed.image))
            .cloned()
            .collect()
    }

    /// The shared images, opened over their mapped bytes, in their order.
    fn shared_images(&self) -> Vec<poet_vm_image::Image<'_>> {
        self.root_image
            .iter()
            .chain(self.disks.iter().map(|(_, bytes)| bytes))
            .chain(self.seeds.iter().map(|seed| &seed.bytes))
            .map(|bytes| {
                poet_vm_image::Image::open((**bytes).as_ref()).expect("checked when mapped")
            })
            .collect()
    }

    /// Packs the root and the grants into a new image, whole but for the files it keeps in the
    /// shared images, and drops the one before it and its base.
    fn pack(&mut self) -> Result<(), Failure> {
        self.pack_with(true)
    }

    /// [`WorldState::pack`]; with `shared` false, every file's bytes are copied in, for a runner
    /// that maps one image.
    fn pack_with(&mut self, shared: bool) -> Result<(), Failure> {
        self.check_seeds()?;
        self.packs += 1;
        let started = now();
        let path = self.args.scratch.join(format!("world-{}.img", self.packs));
        let shared_paths = if shared { self.shared_paths() } else { vec![] };
        {
            let images = if shared { self.shared_images() } else { vec![] };
            poet_vm_layer::snapshot_shared(
                &self.composed(),
                &images,
                &path,
                poet_vm_image::build::default_threads(),
            )
            .map_err(|e| failed("packing the world", e))?;
        }
        // This process wrote the image, so only its header is checked; every read stays bounded.
        let shared_refs: Vec<&Path> = shared_paths.iter().map(PathBuf::as_path).collect();
        let mapped = poet_vm_layer::MappedImage::open_with_unchecked(&path, None, &shared_refs)
            .map_err(|e| failed("mapping the world", e))?;
        self.image_shares = shared;
        self.mapped = Some(mapped);
        if !self.image_path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.image_path);
        }
        if let Some(base) = self.base_path.take() {
            let _ = fs::remove_file(base);
        }
        self.image_path = path;
        self.checked = started;
        Ok(())
    }

    /// Brings the image up to date before a command, with carboy's refresh against it: a walk of
    /// the root and the grants that reads no file whose size and times are unchanged. When nothing
    /// differs the image stays. When anything does, a host's edit or the last run's write, the new
    /// image holds only what changed and keeps the rest in the line's base, which the world maps
    /// with it, so a turn costs in proportion to the change, not to the world.
    fn refresh(&mut self) -> Result<(), Failure> {
        self.check_seeds()?;
        let started = now();
        let composed = self.composed();
        self.packs += 1;
        let path = self.args.scratch.join(format!("world-{}.img", self.packs));
        let made = {
            let file = fs::File::create(&path).map_err(|e| failed("refreshing the world", e))?;
            let image = self.mapped().image();
            let previous = Previous {
                image: &image,
                written: self.checked,
            };
            poet_vm_image::build::refresh_shared(
                previous,
                &self.hint(),
                &self.shared_images(),
                &composed,
                &poet_vm_layer::FileSink::new(file),
                poet_vm_image::build::default_threads(),
            )
        };
        match made {
            Ok(Refresh::Unchanged) => {
                let _ = fs::remove_file(&path);
                self.checked = started;
                Ok(())
            }
            Ok(Refresh::Made(snapshot)) => {
                self.take_refreshed(path, snapshot.base.is_some(), started)
            }
            // A file that changed while it was read: the pack reads it all again, and fails as a
            // pack does.
            Err(_) => {
                let _ = fs::remove_file(&path);
                self.pack()
            }
        }
    }

    /// Maps the image a refresh wrote at `path`. Its base, when it has one, is the line's: the
    /// previous image's base, or the previous image itself when that one was whole. The previous
    /// image, and a base no longer used, are removed.
    fn take_refreshed(
        &mut self,
        path: PathBuf,
        has_base: bool,
        started: (i64, u32),
    ) -> Result<(), Failure> {
        let base = has_base.then(|| {
            self.base_path
                .clone()
                .unwrap_or_else(|| self.image_path.clone())
        });
        // This process wrote the image from its base, so only their headers are checked.
        let shared = self.shared_paths();
        let shared: Vec<&Path> = shared.iter().map(PathBuf::as_path).collect();
        let mapped =
            poet_vm_layer::MappedImage::open_with_unchecked(&path, base.as_deref(), &shared)
                .map_err(|e| failed("mapping the world", e))?;
        self.image_shares = true;
        self.mapped = Some(mapped);
        if base.as_ref() != Some(&self.image_path) {
            let _ = fs::remove_file(&self.image_path);
        }
        if let Some(old) = self.base_path.take() {
            if base.as_ref() != Some(&old) {
                let _ = fs::remove_file(old);
            }
        }
        self.base_path = base;
        self.image_path = path;
        self.checked = started;
        Ok(())
    }

    fn mapped(&self) -> &poet_vm_layer::MappedImage {
        self.mapped
            .as_ref()
            .expect("packed before the first answer")
    }

    /// The world's paths that take no write, absolute: a write under a read-only grant or a disk
    /// is refused in the world, as under a folder mounted read-only.
    fn read_only(&self) -> Vec<Vec<u8>> {
        self.targets
            .iter()
            .filter(|target| !target.writable)
            .map(|target| [b"/".as_slice(), &target.at].concat())
            .collect()
    }

    fn checked(&self) -> Answer {
        Answer::Checked {
            build: crate::build(),
            mounts: self
                .args
                .grants
                .iter()
                .map(|grant| (grant.guest.clone(), grant.read_only))
                .chain(
                    self.args
                        .disks
                        .iter()
                        .map(|disk| (disk.guest.clone(), true)),
                )
                .chain(
                    self.args
                        .overlay
                        .iter()
                        .map(|overlay| (overlay.target.clone(), false)),
                )
                .collect(),
        }
    }

    /// Brings the image up to date and makes `request` ready to run: its folder and its program
    /// found in the image, and its environment made; or the answer of a command that cannot start.
    fn prepare(&mut self, request: &RunRequest) -> Result<Result<Ready, Answer>, Failure> {
        self.refresh()?;
        let image = self.mapped().image();
        let dir = request.dir.clone().unwrap_or_else(|| b"/".to_vec());
        let Some(name) = request.argv.first() else {
            return Ok(Err(not_run(End::NotStarted(NotStarted::Other))));
        };
        if !lookup(&image, b"/", &dir).is_some_and(|entry| entry.kind() == Kind::Folder) {
            return Ok(Err(not_run(End::NotStarted(NotStarted::NotFound))));
        }
        let path = match find_program(&image, &dir, &path_of(&request.env), name) {
            Ok(path) => path,
            Err(reason) => return Ok(Err(not_run(End::NotStarted(reason)))),
        };
        // The network's environment first, as on every tier; the command's own comes after it.
        let ports: Vec<u16> = self.args.ports.iter().map(|(port, _)| *port).collect();
        let network: Vec<(Vec<u8>, Vec<u8>)> = poet_sandbox::guest_network_env(
            self.args.relay.is_some(),
            self.args.proxy_port,
            &ports,
        )
        .into_iter()
        .map(|(name, value)| (name.into_bytes(), value.into_bytes()))
        .collect();
        let env = match environment(&network, &request.env) {
            Ok(env) => env,
            Err(reason) => return Ok(Err(not_run(End::NotStarted(reason)))),
        };
        // A folder that is not absolute is the root's, as the folder was looked up.
        let dir = if dir.first() == Some(&b'/') {
            dir
        } else {
            [b"/", dir.as_slice()].concat()
        };
        Ok(Ok(Ready {
            path,
            args: request.argv.clone(),
            env,
            dir,
            read_only: self.read_only(),
            memory_mib: self.args.memory_mib,
            cpus: self.args.cpus.map(u32::from).and_then(NonZeroU32::new),
        }))
    }

    /// Runs one command, its output sent to the host as it comes, and gives its end; `None` when
    /// the host ended the connection first, which cancels the run.
    fn run(
        &mut self,
        platform: &mut dyn Platform,
        request: &RunRequest,
        connection: &UnixStream,
    ) -> Result<Option<Answer>, Failure> {
        let ready = match self.prepare(request)? {
            Ok(ready) => ready,
            Err(answer) => return Ok(Some(answer)),
        };
        let layer = self.args.scratch.join("run.layer");
        let _ = fs::remove_file(&layer);
        let cancel = Cancel::new();
        watch_connection(connection, &cancel)?;
        let (out_reader, out_writer) = io::pipe().map_err(|e| failed("making a pipe", e))?;
        let (err_reader, err_writer) = io::pipe().map_err(|e| failed("making a pipe", e))?;
        let sender = Arc::new(Mutex::new(
            connection
                .try_clone()
                .map_err(|e| failed("sending the output", e))?,
        ));
        let senders = [
            send_output(out_reader, Stream::Stdout, &sender),
            send_output(err_reader, Stream::Stderr, &sender),
        ];
        let mut world = ready
            .world(
                &self.image_path,
                self.base_path.as_deref(),
                &self.mapped_shared(),
            )
            .layer(&layer)
            .cancelled_by(&cancel)
            .streams(Streams::new(
                std::os::fd::OwnedFd::from(out_writer),
                std::os::fd::OwnedFd::from(err_writer),
            ));
        if let Some(port) = Loopback::of(&self.args) {
            world = world.boundary(port);
        }
        let result = platform.run(&world);
        // The pipes end once the world's ends of them are gone, and every piece is sent before the
        // answer.
        drop(world);
        for sender in senders {
            let _ = sender.join();
        }
        let answer = match result {
            Err(poet_vm::Error::Cancelled) => None,
            Err(error) => Some(not_run(end_of(error))),
            Ok(outcome) => {
                self.take_layer(&layer)?;
                send_peak(&sender, outcome.peak_memory);
                Some(not_run(End::Code(outcome.status)))
            }
        };
        let _ = fs::remove_file(&layer);
        Ok(answer)
    }

    /// Runs one command on a terminal of `rows` and `cols`: its output sent to the host as it
    /// comes, the host's keys and sizes, which follow its request on the connection, given to the
    /// terminal, and the interrupt and quit keys sent as signals while the terminal sends them.
    /// Gives its end; `None` when the host ended the connection first, which cancels the run.
    fn terminal(
        &mut self,
        platform: &mut dyn Platform,
        request: &RunRequest,
        (rows, cols): (u16, u16),
        connection: &UnixStream,
    ) -> Result<Option<Answer>, Failure> {
        let ready = match self.prepare(request)? {
            Ok(ready) => ready,
            Err(answer) => return Ok(Some(answer)),
        };
        let pty = Pty::open(rows, cols).map_err(|e| failed("making a terminal", e))?;
        let layer = self.args.scratch.join("run.layer");
        let _ = fs::remove_file(&layer);
        let cancel = Cancel::new();
        let signaller = Signaller::new();
        let sender = Arc::new(Mutex::new(
            connection
                .try_clone()
                .map_err(|e| failed("sending the output", e))?,
        ));
        let output = pty
            .master
            .try_clone()
            .map_err(|e| failed("reading the terminal", e))?;
        let shown = send_output(output, Stream::Stdout, &sender);
        let streams = {
            let copy = || {
                pty.slave
                    .try_clone()
                    .map_err(|e| failed("giving the terminal", e))
            };
            Streams::new(copy()?, copy()?).with_input(copy()?)
        };
        let keys = connection
            .try_clone()
            .map_err(|e| failed("reading the keys", e))?;
        let controller = pty
            .controller()
            .map_err(|e| failed("giving the terminal", e))?;
        forward_keys(keys, controller, signaller.clone(), cancel.clone());
        let mut world = ready
            .world(
                &self.image_path,
                self.base_path.as_deref(),
                &self.mapped_shared(),
            )
            .layer(&layer)
            .cancelled_by(&cancel)
            .streams(streams)
            .signalled_by(&signaller);
        if let Some(port) = Loopback::of(&self.args) {
            world = world.boundary(port);
        }
        let result = platform.run(&world);
        // The terminal's output ends once no copy of the terminal is left: the world's are gone
        // with it, and the key forwarder holds only the controlling side.
        drop(world);
        drop(pty);
        let _ = shown.join();
        let answer = match result {
            Err(poet_vm::Error::Cancelled) => None,
            Err(error) => Some(not_run(end_of(error))),
            Ok(outcome) => {
                self.take_layer(&layer)?;
                send_peak(&sender, outcome.peak_memory);
                Some(not_run(End::Code(outcome.status)))
            }
        };
        let _ = fs::remove_file(&layer);
        Ok(answer)
    }

    /// Runs one command until it waits for its standard input, and keeps the world
    /// there, with a link to the image it saw, so the image stays when the world is packed again.
    /// Gives its answer; `None` when the host ended the connection first.
    fn keep(
        &mut self,
        platform: &mut dyn Platform,
        request: &RunRequest,
        connection: &UnixStream,
        writable: bool,
    ) -> Result<Option<Answer>, Failure> {
        let ready = match self.prepare(request)? {
            Ok(ready) => ready,
            Err(answer) => return Ok(Some(answer)),
        };
        // Keep shared references to root/toolchain/seed pack images so kept worlds and clones
        // map pack bytes directly from the host page cache instead of duplicating them on disk.
        self.pack_with(true)?;
        self.kept += 1;
        let number = self.kept;
        let (state, image) = kept_files(&self.args.scratch, number);
        fs::hard_link(&self.image_path, &image).map_err(|e| failed("keeping the image", e))?;
        let cancel = Cancel::new();
        watch_connection(connection, &cancel)?;
        let shared = self.mapped_shared();
        let mut world = ready.world(&image, None, &shared).cancelled_by(&cancel);
        let layer = state.with_extension("layer");
        if writable {
            world = world.layer(&layer);
        }
        let result = platform.snapshot(&world, &state);
        if writable && result.is_ok() {
            // The snapshot includes the layer. The session never applies its writes.
            fs::remove_file(layer).map_err(|e| failed("removing the captured layer", e))?;
        }
        let answer = match result {
            Ok(snapshot) => {
                let mut output = snapshot.output;
                output.truncate(OUTPUT_LIMIT);
                return Ok(Some(Answer::Kept {
                    number,
                    digest: snapshot.digest,
                    checked: snapshot.checked.words(),
                    memory: snapshot.memory,
                    output,
                }));
            }
            Err(poet_vm::Error::Cancelled) => None,
            Err(poet_vm::Error::NotPaused { status }) => Some(not_run(End::Code(status))),
            Err(poet_vm::Error::SnapshotRefused { .. }) => Some(not_run(End::KeepRefused)),
            Err(error) => Some(not_run(end_of(error))),
        };
        // Nothing was kept, so neither file is left.
        let _ = fs::remove_file(&image);
        let _ = fs::remove_file(&state);
        Ok(answer)
    }

    /// Writes the run's changes, read from its layer, to their folders. A run that left no layer
    /// changed nothing.
    fn take_layer(&mut self, layer: &Path) -> Result<(), Failure> {
        self.check_seeds()?;
        let file = match fs::File::open(layer) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(()),
            Err(error) => return Err(failed("opening the run's layer", error)),
        };
        // SAFETY: the layer file is this runner's own, in its scratch folder, and the run that
        // wrote it has ended, so nothing changes it while it is mapped. Its bytes came from the
        // guest's side, so they are checked in full before anything is read from them.
        let map = unsafe { memmap2::Mmap::map(&file) }
            .map_err(|e| failed("mapping the run's layer", e))?;
        let image = self.mapped().image();
        let view =
            LayerView::open(&map, &image).map_err(|e| failed("reading the run's layer", e))?;
        view.verify()
            .map_err(|e| failed("checking the run's layer", e))?;
        write_changes(&view, &self.targets).map_err(|e| failed("writing the run's changes", e))?;
        Ok(())
    }
}

/// Sends the most memory the world held to the host, before the run's end. A host gone already
/// is the connection's watcher's to see.
fn send_peak(sender: &Mutex<UnixStream>, memory: u64) {
    let frame = Answer::Peak { memory }.encode();
    if let Ok(mut connection) = sender.lock() {
        let _ = write_frame(&mut *connection, &frame, ANSWER_LIMIT);
    }
}

/// Sends what the command writes on `stream` to the host, a piece at a time, until the pipe ends.
/// Once the host is gone, the rest is read and dropped, so the command never waits on a full pipe.
fn send_output(
    mut reader: impl Read + Send + 'static,
    stream: Stream,
    sender: &Arc<Mutex<UnixStream>>,
) -> thread::JoinHandle<()> {
    let sender = Arc::clone(sender);
    thread::spawn(move || {
        let mut buf = vec![0u8; OUTPUT_PIECE];
        let mut gone = false;
        loop {
            let n = match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(n) => n,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            };
            if gone {
                continue;
            }
            let piece = Answer::Output {
                stream,
                data: buf[..n].to_vec(),
            };
            let mut connection = sender.lock().unwrap_or_else(|e| e.into_inner());
            gone = write_frame(&mut *connection, &piece.encode(), ANSWER_LIMIT).is_err();
        }
    })
}

/// Gives the host's keys and sizes, read from `connection`, to the terminal: each key written to
/// it, unless it sends a signal (an interrupt or quit key while the terminal sends signals), and
/// each size set on it with `SIGWINCH`. Cancels the run when the host ends the connection.
fn forward_keys(mut connection: UnixStream, pty: Controller, signaller: Signaller, cancel: Cancel) {
    use std::io::Write;
    thread::spawn(move || {
        let mut master = &pty.master;
        loop {
            match read_request(&mut connection) {
                Ok(Some(Request::Input(data))) => {
                    let keys = pty.keys();
                    let mut start = 0;
                    for (at, byte) in data.iter().enumerate() {
                        if let Some(signal) = signal_of(*byte, keys) {
                            let _ = master.write_all(&data[start..at]);
                            signaller.send(signal);
                            start = at + 1;
                        }
                    }
                    let _ = master.write_all(&data[start..]);
                }
                Ok(Some(Request::Resize { rows, cols })) => {
                    if pty.resize(rows, cols).is_ok() {
                        signaller.send(TerminalSignal::WindowChanged);
                    }
                }
                Ok(Some(_)) => continue,
                Ok(None) | Err(_) => break,
            }
        }
        cancel.cancel();
    });
}

/// Cancels `cancel` when the host ends `connection`: the host sends nothing after its request, so
/// the end of the connection is the only thing a read sees.
fn watch_connection(connection: &UnixStream, cancel: &Cancel) -> Result<(), Failure> {
    let mut reader = connection
        .try_clone()
        .map_err(|e| failed("watching the connection", e))?;
    let cancel = cancel.clone();
    thread::spawn(move || {
        let mut buf = [0u8; 64];
        loop {
            match reader.read(&mut buf) {
                Ok(0) => break,
                Ok(_) => continue,
                Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        cancel.cancel();
    });
    Ok(())
}

/// One-shot file-descriptor image read-ahead implemented by platforms that support it.
///
/// Callers pass read-set byte ranges once on cold startup; implementations advise the host page
/// cache (`F_RDADVISE`) and retain no read-set state between runs.
pub trait ReadAhead {
    /// Advises the host page cache to prefetch `ranges` of `world`'s image files, returning the
    /// number of advisory calls issued.
    fn read_ahead_image(
        &self,
        _world: &poet_vm::World,
        _ranges: &[(poet_vm_image::Holder, u64, u64)],
    ) -> Result<usize, poet_vm::Error> {
        Ok(0)
    }
}

impl ReadAhead for poet_vm_hvf::HvfPlatform {
    #[cfg(all(target_os = "macos", target_arch = "aarch64"))]
    fn read_ahead_image(
        &self,
        world: &poet_vm::World,
        ranges: &[(poet_vm_image::Holder, u64, u64)],
    ) -> Result<usize, poet_vm::Error> {
        poet_vm_hvf::HvfPlatform::read_ahead_image(self, world, ranges)
    }
}

fn load_read_ahead(
    read_ahead: Option<&Path>,
) -> Result<Vec<(poet_vm_image::Holder, u64, u64)>, Failure> {
    let Some(path) = read_ahead else {
        return Ok(Vec::new());
    };
    let ranges = read_read_ahead_file(path).map_err(|e| failed("reading read-ahead ranges", e))?;
    Ok(ranges
        .into_iter()
        .filter(|range| range.len > 0)
        .map(|range| range.into_holder_tuple())
        .collect())
}

fn prefetch_ranges<P: ReadAhead + ?Sized>(
    platform: &P,
    image: Option<&Path>,
    base: Option<&Path>,
    shared: &[PathBuf],
    tuples: &[(poet_vm_image::Holder, u64, u64)],
) -> Result<(), Failure> {
    if tuples.is_empty() {
        return Ok(());
    }
    let mut prefetch_world = poet_vm::World::at(Vec::new());
    if let Some(image) = image {
        prefetch_world = prefetch_world.image(image);
    }
    if let Some(base) = base {
        prefetch_world = prefetch_world.base(base);
    }
    for shared_path in shared {
        prefetch_world = prefetch_world.shared(shared_path);
    }
    platform
        .read_ahead_image(&prefetch_world, tuples)
        .map_err(|e| failed("prefetching image read-ahead ranges", e))?;
    Ok(())
}

/// Packs the world of `args`, then answers on its socket until the process is stopped. Returns
/// only when it cannot go on.
pub fn serve(args: RunnerArgs, platform: &mut dyn Platform) -> Result<(), Failure> {
    let socket = args.socket.clone();
    let _ = load_read_ahead(args.read_ahead.as_deref())?;
    let mut world = WorldState::new(args)?;
    world.pack()?;
    serve_world(socket, &mut world, platform)
}

/// Like [`serve`], issuing any one-shot cold read-ahead hints through `platform` (shared images
/// before packing so metadata and data prefetch overlap with startup; packed/base ranges once the
/// image exists).
pub fn serve_with_read_ahead<P: Platform + ReadAhead>(
    args: RunnerArgs,
    platform: &mut P,
) -> Result<(), Failure> {
    let socket = args.socket.clone();
    let shared_paths = args.shared_paths();
    let ranges = load_read_ahead(args.read_ahead.as_deref())?;
    let (shared_ranges, packed_ranges): (Vec<_>, Vec<_>) = ranges
        .into_iter()
        .partition(|(holder, _, _)| matches!(holder, poet_vm_image::Holder::Shared(_)));
    // Issue shared-image F_RDADVISE hints before WorldState::new and world.pack() touch the
    // cold root/disk/seed images, so async NVMe read-ahead overlaps with startup and packing.
    prefetch_ranges(platform, None, None, &shared_paths, &shared_ranges)?;
    let mut world = WorldState::new(args)?;
    world.pack()?;
    prefetch_ranges(
        platform,
        Some(&world.image_path),
        world.base_path.as_deref(),
        &[],
        &packed_ranges,
    )?;
    serve_world(socket, &mut world, platform)
}

fn serve_world(
    socket: PathBuf,
    world: &mut WorldState,
    platform: &mut dyn Platform,
) -> Result<(), Failure> {
    let listener = UnixListener::bind(&socket).map_err(|e| failed("opening the socket", e))?;
    for connection in listener.incoming() {
        let Ok(mut connection) = connection else {
            continue;
        };
        let answer = match read_asked(&mut connection) {
            Ok(Some(Asked::Wire(Request::Ping))) => Some(Answer::Pong),
            Ok(Some(Asked::Wire(Request::Check))) => Some(world.checked()),
            Ok(Some(Asked::Wire(Request::Run(request)))) => {
                world.run(platform, &request, &connection)?
            }
            Ok(Some(Asked::Wire(Request::Terminal { run, rows, cols }))) => {
                world.terminal(platform, &run, (rows, cols), &connection)?
            }
            Ok(Some(Asked::Keep(request))) => world.keep(platform, &request, &connection, false)?,
            Ok(Some(Asked::WritableKeep(request))) => {
                world.keep(platform, &request, &connection, true)?
            }
            // A clone, or anything else, is not this runner's: the host asks for none.
            Ok(Some(_)) | Ok(None) | Err(_) => None,
        };
        if let Some(answer) = answer {
            let _ = write_frame(&mut connection, &answer.encode(), ANSWER_LIMIT);
        }
    }
    Ok(())
}

/// belljar's priority of a clone's.
pub fn priority_of(priority: ClonePriority) -> poet_vm::Priority {
    match priority {
        ClonePriority::Normal => poet_vm::Priority::Normal,
        ClonePriority::Utility => poet_vm::Priority::Utility,
        ClonePriority::Background => poet_vm::Priority::Background,
    }
}

/// Answers on the socket of `args` as the runner of one clone of a kept command: answers a ping at
/// once, and runs the clone when the host sends its input, with the output of both streams
/// together. Returns only when it cannot go on.
pub fn serve_clone(args: CloneArgs, platform: &mut dyn Platform) -> Result<(), Failure> {
    let _ = load_read_ahead(args.read_ahead.as_deref())?;
    serve_clone_loop(args, platform)
}

/// Like [`serve_clone`], issuing any one-shot cold read-ahead hints through `platform` before
/// advertising readiness on the clone socket.
pub fn serve_clone_with_read_ahead<P: Platform + ReadAhead>(
    args: CloneArgs,
    platform: &mut P,
) -> Result<(), Failure> {
    let ranges = load_read_ahead(args.read_ahead.as_deref())?;
    prefetch_ranges(platform, Some(&args.image), None, &args.shared, &ranges)?;
    serve_clone_loop(args, platform)
}

fn serve_clone_loop(args: CloneArgs, platform: &mut dyn Platform) -> Result<(), Failure> {
    let listener = UnixListener::bind(&args.socket).map_err(|e| failed("opening the socket", e))?;
    for connection in listener.incoming() {
        let Ok(mut connection) = connection else {
            continue;
        };
        let answer = match read_asked(&mut connection) {
            Ok(Some(Asked::Wire(Request::Ping))) => Some(Answer::Pong),
            Ok(Some(request)) => {
                let mut world = poet_vm::World::clone_of(&args.state);
                let input = match request {
                    Asked::Clone(input) => input,
                    Asked::WritableClone(words, input) => {
                        world = world
                            .checked(poet_vm::Checked::from_words(words))
                            .layer(args.socket.with_file_name("clone.layer"));
                        input
                    }
                    Asked::CheckedClone(words, input) => {
                        world = world.checked(poet_vm::Checked::from_words(words));
                        input
                    }
                    _ => continue,
                };
                let cancel = Cancel::new();
                watch_connection(&connection, &cancel)?;
                let mut world = world
                    .image(&args.image)
                    .input(input)
                    .cancelled_by(&cancel)
                    .priority(priority_of(args.priority));
                for path in &args.shared {
                    world = world.shared(path);
                }
                match platform.run(&world) {
                    Ok(outcome) => {
                        let mut stdout = outcome.output;
                        let truncated = stdout.len() > OUTPUT_LIMIT;
                        stdout.truncate(OUTPUT_LIMIT);
                        Some(Answer::Ran {
                            end: End::Code(outcome.status),
                            stdout,
                            stderr: vec![],
                            truncated,
                        })
                    }
                    Err(poet_vm::Error::Cancelled) => None,
                    Err(error) => Some(not_run(end_of(error))),
                }
            }
            Ok(None) | Err(_) => None,
        };
        if let Some(answer) = answer {
            let _ = write_frame(&mut connection, &answer.encode(), ANSWER_LIMIT);
        }
    }
    Ok(())
}
