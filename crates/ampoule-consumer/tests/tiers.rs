//! The tier of a sandbox session, chosen by the core (ADR kk9u), as another product meets it: a
//! sandbox with both tiers, each a fake machine that records the worlds it boots.

#![cfg(unix)]

use std::cell::RefCell;
use std::fs;
use std::path::{Path, PathBuf};

use ampoule_clone::DiskCloner;
use ampoule_image::{tree_digest, TreeImages};
use ampoule_sandbox::{
    Access, BelljarPorts, EgressRules, Error, ErrorCode, Grant, GrantTransport, Guest,
    GuestCommand, GuestExit, Host, HostRule, HostSocket, Machine, Request, Sandbox, Tier,
    TierChoice, World,
};
use ampoule_testkit::{FakeDiskWriter, FakeEgress, FakeMachine, FAKE_BUILD};

/// The build the belljar tier's fake guests report.
const BELLJAR_BUILD: &str = "fake-belljar 1";

/// A fake machine that keeps every world it is asked to boot.
struct Recording {
    machine: FakeMachine,
    worlds: RefCell<Vec<World>>,
}

impl Recording {
    fn new(build: &str) -> Recording {
        Recording {
            machine: FakeMachine {
                build: Some(build.to_string()),
                ..FakeMachine::default()
            },
            worlds: RefCell::new(vec![]),
        }
    }

    fn booted(&self) -> usize {
        self.worlds.borrow().len()
    }
}

impl Machine for Recording {
    fn boot(&self, world: &World) -> Result<Box<dyn Guest>, Error> {
        self.worlds.borrow_mut().push(world.clone());
        self.machine.boot(world)
    }
}

/// A scratch place: the project, an image, a read-only folder of many small files, and the
/// folders each tier's copies and the disks go in.
struct Place {
    _dir: tempfile::TempDir,
    project: PathBuf,
    image: PathBuf,
    vendor: PathBuf,
    copies: PathBuf,
    disks: PathBuf,
}

fn place() -> Place {
    let dir = tempfile::tempdir().unwrap();
    let path = |name: &str| dir.path().join(name);
    let place = Place {
        project: path("project"),
        image: path("image"),
        vendor: path("vendor"),
        copies: path("copies"),
        disks: path("disks"),
        _dir: dir,
    };
    fs::create_dir_all(&place.project).unwrap();
    fs::write(place.project.join("notes.txt"), "before").unwrap();
    fs::create_dir_all(place.image.join("etc")).unwrap();
    fs::write(place.image.join("etc/os-release"), "a test image").unwrap();
    fs::create_dir_all(&place.disks).unwrap();
    // Enough small files that the microVM would get the folder as a disk.
    fs::create_dir_all(&place.vendor).unwrap();
    for n in 0..ampoule_sandbox::DISK_MIN_FILES {
        fs::write(place.vendor.join(format!("{n}.txt")), "x").unwrap();
    }
    place
}

/// A request with no host, port, socket, terminal or layer, and the vendor folder read-only.
fn request(place: &Place) -> Request {
    Request {
        source: place.project.clone(),
        image: place.image.clone(),
        image_digest: tree_digest(&place.image).unwrap(),
        grants: vec![Grant {
            host: place.vendor.clone(),
            guest: "/vendor".into(),
            access: Access::ReadOnly,
        }],
        rules: EgressRules::new(vec![], vec![], vec![]).unwrap(),
        memory_mib: 256,
        cpus: 1,
        review: vec![],
        toolchains: vec![],
        ports: vec![],
        proxy_port: ampoule_sandbox::DEFAULT_PROXY_PORT,
        sockets: vec![],
        tier: TierChoice::Auto,
        root_image: None,
        terminal: false,
        layer: false,
    }
}

fn entries(dir: &Path) -> usize {
    fs::read_dir(dir).map(|d| d.count()).unwrap_or(0)
}

/// Opens a sandbox with both tiers, or only the microVM when `belljar` is false, and hands it to
/// `test` with the two machines.
fn with_tiers<T>(
    place: &Place,
    belljar: bool,
    test: impl FnOnce(&Sandbox, &Recording, &Recording) -> T,
) -> T {
    let cloner = DiskCloner::new(&place.copies);
    let (microvm_machine, belljar_machine) =
        (Recording::new(FAKE_BUILD), Recording::new(BELLJAR_BUILD));
    let (egress, writer) = (FakeEgress::default(), FakeDiskWriter::default());
    let sandbox = Sandbox::new(&cloner, &microvm_machine, &egress, &TreeImages, FAKE_BUILD)
        .with_disks(&writer, &place.disks);
    let sandbox = if belljar {
        sandbox.with_belljar(BelljarPorts {
            machine: &belljar_machine,
            expected_build: BELLJAR_BUILD.to_string(),
        })
    } else {
        sandbox
    };
    test(&sandbox, &microvm_machine, &belljar_machine)
}

/// A world runs on the belljar tier when the sandbox has it: the relay, its copy from the sandbox's
/// cloner, every grant a share for the tier to pack, and the start checks of its build.
#[test]
fn a_world_runs_on_the_belljar_tier_with_the_sandboxs_cloner() {
    let place = place();
    with_tiers(&place, true, |sandbox, microvm, belljar| {
        let mut session = sandbox.open(request(&place)).unwrap();
        assert_eq!((microvm.booted(), belljar.booted()), (0, 1));
        let world = belljar.worlds.borrow()[0].clone();
        assert!(world.relay.is_some(), "every world gets the relay");
        assert!(
            world.disks.is_empty(),
            "a disk was written for the belljar tier"
        );
        assert!(world.overlay.is_none());
        assert_eq!(
            entries(&place.copies),
            2,
            "the sandbox's cloner made the copy and the image's clone"
        );
        assert_eq!(entries(&place.disks), 0);
        let wrote = session
            .exec(GuestCommand::new(["write", "/work/made.txt", "on belljar"]))
            .unwrap();
        assert_eq!(wrote.exit, GuestExit::Code(0));
        assert!(session.decisions().is_empty());
        let run = session.finish().unwrap();
        assert_eq!(run.receipt.checks.build, BELLJAR_BUILD);
        assert_eq!(
            run.receipt.changeset.added,
            [ampoule_sandbox::Change::file("made.txt")]
        );
        let vendor = run
            .receipt
            .grants
            .iter()
            .find(|g| g.guest == "/vendor")
            .unwrap();
        assert_eq!(vendor.transport, GrantTransport::Share);
        run.workspace.delete().unwrap();
    });
}

/// A request that names the microVM runs there, and so does every world when the sandbox has no
/// belljar tier; a layer runs on the belljar tier, which shows its overlay.
#[test]
fn a_world_runs_on_the_microvm_when_named_or_when_there_is_no_belljar_tier() {
    let place = place();
    let mut named = request(&place);
    named.tier = TierChoice::Only(Tier::MicroVm);
    with_tiers(&place, true, |sandbox, microvm, belljar| {
        let session = sandbox.open(named).unwrap();
        assert_eq!((microvm.booted(), belljar.booted()), (1, 0));
        let run = session.finish().unwrap();
        assert_eq!(run.receipt.checks.build, FAKE_BUILD);
        run.workspace.delete().unwrap();
    });
    let mut layer = request(&place);
    layer.layer = true;
    with_tiers(&place, true, |sandbox, microvm, belljar| {
        let session = sandbox.open(layer).unwrap();
        assert_eq!((microvm.booted(), belljar.booted()), (0, 1), "a layer");
        session.finish().unwrap().workspace.delete().unwrap();
    });
    with_tiers(&place, false, |sandbox, microvm, _| {
        sandbox
            .open(request(&place))
            .unwrap()
            .finish()
            .unwrap()
            .workspace
            .delete()
            .unwrap();
        assert_eq!(microvm.booted(), 1, "no belljar tier");
    });
}

/// A world with a host, a host port or a host socket runs on the belljar tier, with the relay or the
/// ports in the world it boots.
#[test]
fn a_world_with_a_host_a_port_or_a_socket_runs_on_the_belljar_tier() {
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
        with_tiers(&place, true, |sandbox, microvm, belljar| {
            let session = sandbox.open(request).unwrap();
            assert_eq!((microvm.booted(), belljar.booted()), (0, 1), "{what}");
            let world = belljar.worlds.borrow()[0].clone();
            assert!(world.relay.is_some(), "{what}");
            if what != "a host" {
                assert_eq!(world.ports.len(), 1, "{what}");
            }
            let run = session.finish().unwrap();
            assert_eq!(run.receipt.checks.build, BELLJAR_BUILD, "{what}");
            run.workspace.delete().unwrap();
        });
    }
}

/// A world with a terminal runs on the belljar tier, whose runner gives the command a terminal of its
/// own.
#[test]
fn a_world_with_a_terminal_runs_on_the_belljar_tier() {
    let place = place();
    let mut request = request(&place);
    request.terminal = true;
    with_tiers(&place, true, |sandbox, microvm, belljar| {
        let run = sandbox.open(request).unwrap().finish().unwrap();
        assert_eq!((microvm.booted(), belljar.booted()), (0, 1));
        assert_eq!(run.receipt.checks.build, BELLJAR_BUILD);
        run.workspace.delete().unwrap();
    });
}

/// A request that names the belljar tier is refused before anything is copied or started when the
/// sandbox has no belljar tier.
#[test]
fn a_request_that_names_the_belljar_tier_is_refused_when_the_sandbox_has_none() {
    let place = place();
    let named = |change: &dyn Fn(&mut Request)| {
        let mut request = request(&place);
        request.tier = TierChoice::Only(Tier::Belljar);
        change(&mut request);
        request
    };
    with_tiers(&place, false, |sandbox, microvm, _| {
        let error = sandbox.open(named(&|_| {})).err().expect("opened");
        assert_eq!(error.code(), ErrorCode::SandboxUnavailable);
        assert_eq!(microvm.booted(), 0);
        assert_eq!(entries(&place.copies) + entries(&place.disks), 0);
    });
    with_tiers(&place, true, |sandbox, _, belljar| {
        let run = sandbox.open(named(&|_| {})).unwrap().finish().unwrap();
        assert_eq!(belljar.booted(), 1);
        run.workspace.delete().unwrap();
    });
}

/// The choice is one rule: the tier the request names, else the belljar tier when the sandbox has
/// it, whatever the world asks for.
#[test]
fn the_core_takes_the_named_tier_or_else_the_belljar_tier() {
    use ampoule_sandbox::choose_tier;
    let place = place();
    let mut request = request(&place);
    request.ports = vec![8080];
    request.terminal = true;
    request.layer = true;
    assert_eq!(choose_tier(&request, true).unwrap(), Tier::Belljar);
    assert_eq!(choose_tier(&request, false).unwrap(), Tier::MicroVm);
    request.tier = TierChoice::Only(Tier::MicroVm);
    assert_eq!(choose_tier(&request, true).unwrap(), Tier::MicroVm);
    request.tier = TierChoice::Only(Tier::Belljar);
    assert_eq!(choose_tier(&request, true).unwrap(), Tier::Belljar);
    assert_eq!(
        choose_tier(&request, false).unwrap_err().code(),
        ErrorCode::SandboxUnavailable
    );
    assert_eq!(Tier::parse("belljar"), Some(Tier::Belljar));
    assert_eq!(Tier::parse(Tier::MicroVm.name()), Some(Tier::MicroVm));
    assert_eq!(Tier::parse("auto"), None);
}
