//! The runner's work: it packs the world's image, then answers the host on its Unix socket, one
//! connection at a time, until it is stopped (ADR nbn5). Before each command, a turn, it refreshes
//! the image from the folders, so the command sees them as the host has them when it starts. A
//! command it is asked to keep runs with no layer until it waits for its standard input, and the
//! world is kept there for clones; a runner started for a clone runs that one clone when the host
//! sends its input ([`serve_clone`]). The binary `ampoule-belljar-runner` gives it belljar's
//! platform; a test gives it a fake one.
//!
//! belljar's VM belongs to the thread that made it, so every run happens on the thread that calls
//! [`serve`]. A second thread for each run only watches the host's connection: the host closes it at
//! a time limit or an interruption, and the run is then cancelled.

use std::fs;
use std::io::{self, Read};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{SystemTime, UNIX_EPOCH};

use ampoule_sandbox::OUTPUT_LIMIT;
use ampoule_wire::{write_frame, Request, RunRequest};
use belljar::{Cancel, Platform};
use carboy::build::{Previous, Refresh, Sink, SinkError};
use carboy::layer::LayerView;
use carboy::Kind;
use sequester::NotStarted;

use crate::apply::{write_changes, Target};
use crate::command::{find_program, lookup, path_of, shell_line, ErrorStream, SHELL, STDERR_FILE};
use crate::compose::{Composed, ImageBytes, ImageSource, Place};
use crate::protocol::{
    kept_files, read_asked, Answer, Asked, CloneArgs, End, RunnerArgs, ANSWER_LIMIT, EXIT_FAILED,
};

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

impl belljar::boundary::Boundary for Loopback {
    fn decide(&self, crossing: &belljar::boundary::Crossing) -> belljar::boundary::Decision {
        use belljar::boundary::{Address, Crossing, Decision, Link};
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
    /// Each disk's image, mapped once, by its guest path.
    disks: Vec<(String, ImageBytes)>,
    image_path: PathBuf,
    packs: u64,
    mapped: Option<carboy_fs::MappedImage>,
    /// When the image was last known to hold the folders: the start of the pack that made it, or
    /// of a later refresh that found nothing changed. carboy reads a file modified just before it
    /// again, since its time may not show the change.
    checked: (i64, u32),
    /// Whether a run wrote to the folders since the image was packed.
    dirty: bool,
    /// How many worlds were kept for clones.
    kept: u32,
}

/// A command ready to run: the image's shell and the arguments that make it the command.
struct Ready {
    program: Vec<u8>,
    args: Vec<Vec<u8>>,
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

/// A sink that keeps nothing: a refresh only says whether anything changed, since belljar maps
/// one image with no base, which carboy's refreshed image is not.
struct Nowhere;

impl Sink for Nowhere {
    fn set_len(&self, _: u64) -> Result<(), SinkError> {
        Ok(())
    }

    fn write_at(&self, _: u64, _: &[u8]) -> Result<(), SinkError> {
        Ok(())
    }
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

impl WorldState {
    fn new(args: RunnerArgs) -> Result<WorldState, Failure> {
        let mut targets = vec![Target {
            at: vec![],
            host: args.root.clone(),
            writable: true,
        }];
        for grant in &args.grants {
            targets.push(Target {
                at: Place::new(&grant.guest, &grant.host).at,
                host: grant.host.clone(),
                writable: !grant.read_only,
            });
        }
        let mut disks = vec![];
        for disk in &args.disks {
            let bytes = map_disk(&disk.image)?;
            // The image is checked once here, so every later read of it can open it.
            ImageSource::new(bytes.clone())
                .map_err(|e| failed(&format!("the disk {}", disk.image.display()), e.detail))?;
            // A disk takes no write: the world's writes under it are dropped, as a read-only
            // grant's are.
            targets.push(Target {
                at: Place::new(&disk.guest, &disk.image).at,
                host: disk.image.clone(),
                writable: false,
            });
            disks.push((disk.guest.clone(), bytes));
        }
        Ok(WorldState {
            image_path: PathBuf::new(),
            targets,
            disks,
            args,
            packs: 0,
            mapped: None,
            checked: (0, 0),
            dirty: true,
            kept: 0,
        })
    }

    /// The root, the grants and the disks, as one source.
    fn composed(&self) -> Composed {
        let places = self
            .args
            .grants
            .iter()
            .map(|grant| Place::new(&grant.guest, &grant.host))
            .collect();
        self.disks.iter().fold(
            Composed::new(&self.args.root, places),
            |composed, (guest, bytes)| {
                let image = ImageSource::new(bytes.clone()).expect("checked when mapped");
                composed.with_image(guest, image)
            },
        )
    }

    /// Packs the root and the grants into a new image, and drops the one before it.
    fn pack(&mut self) -> Result<(), Failure> {
        self.packs += 1;
        let started = now();
        let path = self.args.scratch.join(format!("world-{}.img", self.packs));
        carboy_fs::snapshot(&self.composed(), &path).map_err(|e| failed("packing the world", e))?;
        // This process wrote the image, so only its header is checked; every read stays bounded.
        let mapped = carboy_fs::MappedImage::open_unchecked(&path)
            .map_err(|e| failed("mapping the world", e))?;
        self.mapped = Some(mapped);
        if !self.image_path.as_os_str().is_empty() {
            let _ = fs::remove_file(&self.image_path);
        }
        self.image_path = path;
        self.checked = started;
        self.dirty = false;
        Ok(())
    }

    /// Brings the image up to date before a command: after a run that wrote it is packed again;
    /// otherwise carboy's refresh against it walks the root and the grants, reading no file whose
    /// size and times are unchanged, and the world is packed again only when anything differs.
    fn refresh(&mut self) -> Result<(), Failure> {
        if self.dirty {
            return self.pack();
        }
        let started = now();
        let composed = self.composed();
        let image = self.mapped().image();
        let previous = Previous {
            image: &image,
            written: self.checked,
        };
        match carboy::build::refresh(previous, &composed, &Nowhere) {
            Ok(Refresh::Unchanged) => {
                self.checked = started;
                Ok(())
            }
            // A change, or a file that changed while it was read: the pack reads it all again,
            // and fails as a pack does.
            Ok(Refresh::Made(_)) | Err(_) => self.pack(),
        }
    }

    fn mapped(&self) -> &carboy_fs::MappedImage {
        self.mapped
            .as_ref()
            .expect("packed before the first answer")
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
                .collect(),
        }
    }

    /// Brings the image up to date and makes `request` ready to run: its shell found, its folder
    /// and its program found in the image, and its shell line made; or the answer of a command
    /// that cannot start.
    fn prepare(
        &mut self,
        request: &RunRequest,
        stderr: ErrorStream,
    ) -> Result<Result<Ready, Answer>, Failure> {
        self.refresh()?;
        let image = self.mapped().image();
        let dir = request.dir.clone().unwrap_or_else(|| b"/".to_vec());
        let Some(name) = request.argv.first() else {
            return Ok(Err(not_run(End::NotStarted(NotStarted::Other))));
        };
        let shell = match lookup(&image, b"/", SHELL) {
            Some(entry) if entry.kind() == Kind::File && entry.mode() & 0o111 != 0 => entry,
            _ => return Ok(Err(not_run(End::NoShell))),
        };
        if !lookup(&image, b"/", &dir).is_some_and(|entry| entry.kind() == Kind::Folder) {
            return Ok(Err(not_run(End::NotStarted(NotStarted::NotFound))));
        }
        if let Err(reason) = find_program(&image, &dir, &path_of(&request.env), name) {
            return Ok(Err(not_run(End::NotStarted(reason))));
        }
        // The network's environment first, as on every tier; the command's own comes after it.
        let ports: Vec<u16> = self.args.ports.iter().map(|(port, _)| *port).collect();
        let mut env: Vec<(Vec<u8>, Vec<u8>)> = ampoule_sandbox::guest_network_env(
            self.args.relay.is_some(),
            self.args.proxy_port,
            &ports,
        )
        .into_iter()
        .map(|(name, value)| (name.into_bytes(), value.into_bytes()))
        .collect();
        env.extend(request.env.iter().cloned());
        let line = match shell_line(&env, &dir, stderr) {
            Ok(line) => line,
            Err(reason) => return Ok(Err(not_run(End::NotStarted(reason)))),
        };
        let program = image
            .content(&shell)
            .map_err(|e| failed("reading the shell", e))?
            .to_vec();
        let mut args = vec![b"sh".to_vec(), b"-c".to_vec(), line, b"sh".to_vec()];
        args.extend(request.argv.iter().cloned());
        Ok(Ok(Ready { program, args }))
    }

    /// Runs one command, and gives its answer; `None` when the host ended the connection first,
    /// which cancels the run.
    fn run(
        &mut self,
        platform: &mut dyn Platform,
        request: &RunRequest,
        connection: &UnixStream,
    ) -> Result<Option<Answer>, Failure> {
        let ran = not_run;
        let Ready { program, args } = match self.prepare(request, ErrorStream::Apart)? {
            Ok(ready) => ready,
            Err(answer) => return Ok(Some(answer)),
        };
        let layer = self.args.scratch.join("run.layer");
        let _ = fs::remove_file(&layer);
        let cancel = Cancel::new();
        watch_connection(connection, &cancel)?;
        let mut world = belljar::World::new(program)
            .args(args)
            .image(&self.image_path)
            .layer(&layer)
            .cancelled_by(&cancel);
        if let Some(port) = Loopback::of(&self.args) {
            world = world.boundary(port);
        }
        let result = platform.run(&world);
        let answer = match result {
            Err(belljar::Error::Cancelled) => None,
            Err(belljar::Error::UnknownCall { nr }) => Some(ran(End::UnknownCall(nr))),
            Err(error) => Some(ran(End::Failed(error.to_string()))),
            Ok(outcome) => {
                let stderr = self.take_layer(&layer)?;
                let mut stdout = outcome.output;
                let truncated = stdout.len() > OUTPUT_LIMIT || stderr.len() > OUTPUT_LIMIT;
                stdout.truncate(OUTPUT_LIMIT);
                let mut stderr = stderr;
                stderr.truncate(OUTPUT_LIMIT);
                Some(Answer::Ran {
                    end: End::Code(outcome.status),
                    stdout,
                    stderr,
                    truncated,
                })
            }
        };
        let _ = fs::remove_file(&layer);
        Ok(answer)
    }

    /// Runs one command with no layer until it waits for its standard input, and keeps the world
    /// there, with a link to the image it saw, so the image stays when the world is packed again.
    /// Gives its answer; `None` when the host ended the connection first.
    fn keep(
        &mut self,
        platform: &mut dyn Platform,
        request: &RunRequest,
        connection: &UnixStream,
    ) -> Result<Option<Answer>, Failure> {
        let Ready { program, args } = match self.prepare(request, ErrorStream::WithOutput)? {
            Ok(ready) => ready,
            Err(answer) => return Ok(Some(answer)),
        };
        self.kept += 1;
        let number = self.kept;
        let (state, image) = kept_files(&self.args.scratch, number);
        fs::hard_link(&self.image_path, &image).map_err(|e| failed("keeping the image", e))?;
        let cancel = Cancel::new();
        watch_connection(connection, &cancel)?;
        let world = belljar::World::new(program)
            .args(args)
            .image(&image)
            .cancelled_by(&cancel);
        let answer = match platform.snapshot(&world, &state) {
            Ok(snapshot) => {
                let mut output = snapshot.output;
                output.truncate(OUTPUT_LIMIT);
                return Ok(Some(Answer::Kept {
                    number,
                    digest: snapshot.digest,
                    memory: snapshot.memory,
                    output,
                }));
            }
            Err(belljar::Error::Cancelled) => None,
            Err(belljar::Error::NotPaused { status }) => Some(not_run(End::Code(status))),
            Err(belljar::Error::SnapshotRefused { .. }) => Some(not_run(End::KeepRefused)),
            Err(belljar::Error::UnknownCall { nr }) => Some(not_run(End::UnknownCall(nr))),
            Err(error) => Some(not_run(End::Failed(error.to_string()))),
        };
        // Nothing was kept, so neither file is left.
        let _ = fs::remove_file(&image);
        let _ = fs::remove_file(&state);
        Ok(answer)
    }

    /// Reads the run's layer: its standard error, and its changes, written to their folders. A run
    /// that left no layer changed nothing.
    fn take_layer(&mut self, layer: &Path) -> Result<Vec<u8>, Failure> {
        let file = match fs::File::open(layer) {
            Ok(file) => file,
            Err(error) if error.kind() == io::ErrorKind::NotFound => return Ok(vec![]),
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
        let stderr = read_stream(&view, STDERR_FILE);
        let written = write_changes(&view, &self.targets, &[STDERR_FILE])
            .map_err(|e| failed("writing the run's changes", e))?;
        self.dirty |= written > 0;
        Ok(stderr)
    }
}

/// The bytes of the file `path` through the layer, at most one past [`OUTPUT_LIMIT`] so a cut shows.
fn read_stream(view: &LayerView<'_, '_, '_>, path: &[u8]) -> Vec<u8> {
    let mut out = vec![];
    let mut buf = vec![0u8; 1 << 16];
    while out.len() <= OUTPUT_LIMIT {
        match view.read_at(path, out.len() as u64, &mut buf) {
            Ok(0) | Err(_) => break,
            Ok(n) => out.extend_from_slice(&buf[..n]),
        }
    }
    out.truncate(OUTPUT_LIMIT + 1);
    out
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

/// Packs the world of `args`, then answers on its socket until the process is stopped. Returns only
/// when it cannot go on.
pub fn serve(args: RunnerArgs, platform: &mut dyn Platform) -> Result<(), Failure> {
    let socket = args.socket.clone();
    let mut world = WorldState::new(args)?;
    world.pack()?;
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
            Ok(Some(Asked::Keep(request))) => world.keep(platform, &request, &connection)?,
            // A terminal, a clone, or anything else, is not this runner's: the host asks for none.
            Ok(Some(_)) | Ok(None) | Err(_) => None,
        };
        if let Some(answer) = answer {
            let _ = write_frame(&mut connection, &answer.encode(), ANSWER_LIMIT);
        }
    }
    Ok(())
}

/// Answers on the socket of `args` as the runner of one clone of a kept command: a ping at once, and
/// the clone's run when the host sends its input, with the output of both streams together. Returns
/// only when it cannot go on.
pub fn serve_clone(args: CloneArgs, platform: &mut dyn Platform) -> Result<(), Failure> {
    let listener = UnixListener::bind(&args.socket).map_err(|e| failed("opening the socket", e))?;
    for connection in listener.incoming() {
        let Ok(mut connection) = connection else {
            continue;
        };
        let answer = match read_asked(&mut connection) {
            Ok(Some(Asked::Wire(Request::Ping))) => Some(Answer::Pong),
            Ok(Some(Asked::Clone(input))) => {
                let cancel = Cancel::new();
                watch_connection(&connection, &cancel)?;
                let world = belljar::World::clone_of(&args.state)
                    .image(&args.image)
                    .input(input)
                    .cancelled_by(&cancel);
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
                    Err(belljar::Error::Cancelled) => None,
                    Err(belljar::Error::UnknownCall { nr }) => Some(not_run(End::UnknownCall(nr))),
                    Err(error) => Some(not_run(End::Failed(error.to_string()))),
                }
            }
            Ok(Some(_)) | Ok(None) | Err(_) => None,
        };
        if let Some(answer) = answer {
            let _ = write_frame(&mut connection, &answer.encode(), ANSWER_LIMIT);
        }
    }
    Ok(())
}
