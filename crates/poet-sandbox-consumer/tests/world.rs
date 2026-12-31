//! The world a sandbox session boots, as another product meets it (ADRs nbn5, kk9u): a fake
//! machine that records the worlds it boots, each over its root image.

#![cfg(unix)]

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use poet_sandbox::{
    Access, EgressRules, Error, Grant, Guest, GuestCommand, GuestExit, Host, HostRule, HostSocket,
    Machine, Request, RootImage, Sandbox, World,
};
use poet_sandbox_clone::DiskCloner;
use poet_sandbox_testkit::{FakeEgress, FakeMachine, FAKE_BUILD};

/// The SHA-256 the request names for its root image.
const ROOT_DIGEST: &str = "abababababababababababababababababababababababababababababababab";

/// A fake machine that keeps every world it is asked to boot.
#[derive(Default)]
struct Recording {
    machine: FakeMachine,
    worlds: RefCell<Vec<World>>,
}

impl Machine for Recording {
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
        self.worlds.borrow_mut().push(world.clone());
        self.machine.boot(world)
    }
}

/// A scratch place: the project, a root image file, a read-only folder, and the copies' folder.
struct Place {
    _dir: tempfile::TempDir,
    project: PathBuf,
    root: PathBuf,
    vendor: PathBuf,
    copies: PathBuf,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    let place = Place {
        project: path("project"),
        root: path("root.img"),
        vendor: path("vendor"),
        copies: path("copies"),
        _dir: dir,
    };
    fs::create_dir_all(&place.project).unwrap();
    fs::write(place.project.join("notes.txt"), "before").unwrap();
    fs::write(&place.root, "a root image").unwrap();
    fs::create_dir_all(&place.vendor).unwrap();
    for n in 0..1000 {
        fs::write(place.vendor.join(format!("{n}.txt")), "x").unwrap();
    }
    place
}

/// A request with no host, port, socket, terminal or layer, and the vendor folder read-only.
fn request(place: &Place) -> Request {
    Request {
        source: place.project.clone(),
        grants: vec![Grant {
            host: place.vendor.clone(),
            guest: "/vendor".into(),
            access: Access::ReadOnly,
        }],
        rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
        memory_mib: 256,
        cpus: 1,
        review: vec![],
        skip: vec![],
        skip_ignored: false,
        toolchains: vec![],
        ports: vec![],
        proxy_port: poet_sandbox::DEFAULT_PROXY_PORT,
        sockets: vec![],
        root_image: RootImage {
            image: place.root.clone(),
            image_digest: ROOT_DIGEST.into(),
        },
        terminal: false,
        layer: false,
        seeds: vec![],
    }
}

fn entries(dir: &Path) -> usize {
    fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

/// A world boots over the request's root image, read in place, with an empty root folder for its
/// changes, the relay, its copy from the sandbox's cloner and every grant a share; the receipt
/// names the root image and the machine's build.
#[test]
fn a_world_boots_over_its_root_image_with_the_relay_and_every_grant_a_share() {
    let place = place();
    let cloner = DiskCloner::new(&place.copies);
    let (machine, egress) = (Recording::default(), FakeEgress::default());
    let sandbox = Sandbox::new(&cloner, &machine, &egress, FAKE_BUILD);
    let mut session = sandbox.open(request(&place)).unwrap();
    let world = machine.worlds.borrow()[0].clone();
    assert_eq!(world.root_image.as_deref(), Some(place.root.as_path()));
    assert_eq!(world.image_digest, ROOT_DIGEST);
    assert_eq!(entries(&world.image), 0, "the root folder starts empty");
    assert!(world.relay.is_some(), "every world gets the relay");
    assert!(world.disks.is_empty(), "a grant is never a disk");
    assert!(world.grants.iter().any(|g| g.guest == "/vendor"));
    assert_eq!(
        entries(&place.copies),
        2,
        "the sandbox's cloner made the copy and the root folder"
    );
    let wrote = session
        .exec(GuestCommand::new(["write", "/work/made.txt", "made"]))
        .unwrap();
    assert_eq!(wrote.exit, GuestExit::Code(0));
    let run = session.finish().unwrap();
    assert_eq!(run.receipt.checks.build, FAKE_BUILD);
    assert_eq!(run.receipt.image_digest, ROOT_DIGEST);
    assert_eq!(
        run.receipt.changeset.added,
        [poet_sandbox::Change::file("made.txt")]
    );
    run.workspace.delete().unwrap();
    assert_eq!(
        fs::read(&place.root).unwrap(),
        b"a root image",
        "the image is read only"
    );
}

/// A world with a host, a host port or a host socket boots with the relay and the ports' links.
#[test]
fn a_world_with_a_host_a_port_or_a_socket_boots_with_the_relay_and_its_links() {
    let place = place();
    let mut cases: Vec<(&str, Request)> = vec![];
    let mut with_host = request(&place);
    with_host.rules = EgressRules::new(
        vec![HostRule::Name(Host::new("allowed.example").unwrap())],
        vec![],
        vec![],
    )
    .unwrap();
    cases.push(("a host", with_host));
    let mut with_port = request(&place);
    with_port.ports = vec![8080];
    cases.push(("a host port", with_port));
    let mut with_socket = request(&place);
    with_socket.sockets = vec![HostSocket {
        path: place.project.join("s.sock"),
        port: 9000,
    }];
    cases.push(("a socket", with_socket));
    for (what, request) in cases {
        let cloner = DiskCloner::new(&place.copies);
        let (machine, egress) = (Recording::default(), FakeEgress::default());
        let sandbox = Sandbox::new(&cloner, &machine, &egress, FAKE_BUILD);
        let session = sandbox.open(request).unwrap();
        let world = machine.worlds.borrow()[0].clone();
        assert!(world.relay.is_some(), "{what}");
        if what != "a host" {
            assert_eq!(world.ports.len(), 1, "{what}");
        }
        let run = session.finish().unwrap();
        run.workspace.delete().unwrap();
    }
}
