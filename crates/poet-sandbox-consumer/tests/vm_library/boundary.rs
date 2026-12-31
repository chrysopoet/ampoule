//! Stop the actual listener while the signed guest still holds a prediction.
use std::cell::RefCell;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use poet_sandbox::{
    Decision, Egress, EgressRules, Error, ErrorCode, ForkRequest, GuestCommand, KeepOutcome,
    PortLink, Relay, Sandbox,
};
use poet_sandbox_relay::RelayEgress;

type Listener = Rc<RefCell<Option<Box<dyn Relay>>>>;

struct Switch(RelayEgress, Listener);
struct Endpoint(PathBuf, Listener);

impl Egress for Switch {
    fn open(&self, rules: &EgressRules) -> Result<Box<dyn Relay>, Error> {
        let listener = self.0.open(rules)?;
        let address = listener.address().to_owned();
        self.1.replace(Some(listener));
        Ok(Box::new(Endpoint(address, self.1.clone())))
    }

    fn open_port(&self, port: u16) -> Result<Box<dyn PortLink>, Error> {
        self.0.open_port(port)
    }

    fn open_socket(&self, path: &Path) -> Result<Box<dyn PortLink>, Error> {
        self.0.open_socket(path)
    }
}

impl Relay for Endpoint {
    fn available(&self) -> bool {
        self.1
            .borrow()
            .as_ref()
            .is_some_and(|relay| relay.available())
    }

    fn address(&self) -> &Path {
        &self.0
    }

    fn decisions(&self) -> Vec<Decision> {
        self.1
            .borrow()
            .as_ref()
            .map(|relay| relay.decisions())
            .unwrap_or_default()
    }

    fn close(self: Box<Self>) -> Result<Vec<Decision>, Error> {
        self.1
            .take()
            .map_or_else(|| Ok(Vec::new()), |relay| relay.close())
    }
}

#[test]
#[ignore = "needs the userland pack and signed VM runner"]
fn stopped_relay_invalidates_pending_results_and_later_commands() {
    let dir = tempfile::tempdir().unwrap();
    let sockets = tempfile::tempdir_in("/private/tmp").unwrap();
    let scratch = dir.path();
    let (vm, project, _) = super::composed(scratch);
    let prepared = vm
        .prepare(
            &project.canonicalize().unwrap(),
            poet_sandbox_policy::default_file(2),
            &super::Source::Default,
            &|_| {},
        )
        .unwrap();
    let switch = Switch(RelayEgress::new(sockets.path()), Listener::default());
    let cloner = poet_sandbox_clone::DiskCloner::new(scratch.join("copies"));
    let machine = poet_sandbox_engine::BelljarMachine::new(
        Box::<poet_proc_process::System>::default(),
        scratch.join("poet-sandbox-vm-runner"),
    );
    let sandbox = Sandbox::new(&cloner, &machine, &switch, poet_sandbox_engine::build());
    let mut session = sandbox.open(prepared.request().clone()).unwrap();
    let KeepOutcome::Kept(source) = session
        .keep(GuestCommand::new(["sh", "-c", "read call; echo private"]))
        .unwrap()
    else {
        panic!("no snapshot")
    };
    let id = session.fork(&source, ForkRequest::new("private")).unwrap();
    let listener = switch.1.take().unwrap();
    assert!(listener.available());
    let socket = listener.address().to_owned();
    listener.close().unwrap();
    assert!(std::os::unix::net::UnixStream::connect(socket).is_err());
    let lost = session.adopt(id, b"private").unwrap_err();
    assert!(session.forks().is_empty());
    let later = session
        .exec(GuestCommand::new(["sh", "-c", "echo private > unexpected"]))
        .unwrap_err();
    let trace = [(1, lost.code()), (2, later.code())];
    assert_eq!(
        trace,
        [(1, ErrorCode::EgressFailed), (2, ErrorCode::GuestLost)]
    );
    assert!(!project.join("unexpected").exists());
}
