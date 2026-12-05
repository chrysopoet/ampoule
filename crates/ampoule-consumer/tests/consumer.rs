//! ampoule used as another product would use it: through its library crates only, never its
//! command. A product measures a command with a time limit, and starts a server, waits until it is
//! ready, watches its memory and its standard error, and stops it.

use std::time::Duration;

use ampoule::{Program, Start};
use ampoule_process::System;

#[cfg(unix)]
fn scratch() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("ampoule-consumer-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

#[cfg(unix)]
fn shell(script: &str) -> Start {
    Start::new("sh").args(["-c", script])
}

#[cfg(windows)]
fn shell(script: &str) -> Start {
    Start::new("cmd").args(["/C", script])
}

#[test]
fn a_command_runs_with_a_time_limit_and_its_output_is_read() {
    let program = System::default();
    let execution = program
        .execute(&shell("echo measured"), Some(Duration::from_secs(20)))
        .unwrap();
    assert_eq!(execution.code, Some(0));
    assert!(String::from_utf8_lossy(&execution.stdout).contains("measured"));
    assert!(execution.peak_memory > 0);
}

/// A server that says it is starting, then is ready once it has written a file, which the product's
/// own probe looks for.
#[cfg(unix)]
#[test]
fn a_server_is_started_waited_for_watched_and_stopped() {
    use std::time::Instant;

    use ampoule::{wait_ready, Readiness, Stderr};

    let ready = scratch().join("ready");
    let script = format!(
        "echo starting >&2; sleep 0.2; touch {}; while :; do sleep 1; done",
        ready.display()
    );
    let program = System::default();
    let since = Instant::now();
    let mut server = program.start(&shell(&script).stderr(Stderr::Tail)).unwrap();
    let mut probe = |_: Duration| ready.exists();
    let readiness = wait_ready(
        server.as_mut(),
        &mut probe,
        since,
        Duration::from_secs(20),
        Duration::from_millis(20),
        &|| false,
    )
    .unwrap();
    assert!(
        matches!(readiness, Readiness::Ready { .. }),
        "{readiness:?}"
    );
    let now = server.memory().unwrap().expect("it runs");
    assert!(now.resident > 0);
    assert!(String::from_utf8_lossy(&server.tail().unwrap()).contains("starting"));
    let stopped = server.stop().unwrap();
    assert!(stopped.peak_memory > 0);
}

/// What a product does with a workspace: copy the caller's folder, run a command in the copy, read
/// what it changed, and apply it. Here the command runs on the host, in the copy.
#[cfg(unix)]
#[test]
fn a_command_runs_in_a_copy_and_what_it_changed_is_read_and_applied() {
    use ampoule_clone::DiskCloner;
    use ampoule_sandbox::Cloner;

    let scratch = tempfile::tempdir().unwrap();
    let source = scratch.path().join("project");
    std::fs::create_dir(&source).unwrap();
    std::fs::write(source.join("notes.txt"), "before").unwrap();
    std::fs::write(source.join("old.txt"), "old").unwrap();

    let mut workspace = DiskCloner::new(scratch.path().join("copies"))
        .clone_workspace(&source)
        .unwrap();
    let edit =
        shell("echo after > notes.txt; echo new > added.txt; rm old.txt").dir(workspace.root());
    let execution = System::default()
        .execute(&edit, Some(Duration::from_secs(20)))
        .unwrap();
    assert_eq!(execution.code, Some(0));

    let changes = workspace.changes().unwrap();
    assert_eq!(changes.added, [std::path::PathBuf::from("added.txt")]);
    assert_eq!(changes.changed, [std::path::PathBuf::from("notes.txt")]);
    assert_eq!(changes.deleted, [std::path::PathBuf::from("old.txt")]);
    assert_eq!(
        std::fs::read_to_string(source.join("notes.txt")).unwrap(),
        "before"
    );

    workspace.apply().unwrap();
    assert_eq!(
        std::fs::read_to_string(source.join("notes.txt")).unwrap(),
        "after\n"
    );
    assert!(source.join("added.txt").exists() && !source.join("old.txt").exists());
}

/// What a product does with the network of a command: open a relay for its rules, and send a request
/// through it. A host the rules do not allow is refused, and the decision is read back.
#[cfg(unix)]
#[test]
fn a_product_opens_a_relay_and_a_request_to_an_unlisted_host_is_refused() {
    use std::io::{Read, Write};

    use ampoule_relay::RelayEgress;
    use ampoule_sandbox::{Egress, EgressRules, Host};

    let scratch = tempfile::tempdir().unwrap();
    let rules =
        EgressRules::new(vec![Host::new("allowed.example").unwrap()], vec![], vec![]).unwrap();
    let relay = RelayEgress::new(scratch.path().join("relays"))
        .open(&rules)
        .unwrap();

    let mut stream = std::os::unix::net::UnixStream::connect(relay.address()).unwrap();
    stream
        .write_all(b"GET /data HTTP/1.1\r\nHost: unlisted.example\r\n\r\n")
        .unwrap();
    stream.shutdown(std::net::Shutdown::Write).unwrap();
    let mut answer = String::new();
    stream.read_to_string(&mut answer).unwrap();
    assert!(answer.starts_with("HTTP/1.1 403 Forbidden"), "{answer}");

    let decisions = relay.close().unwrap();
    assert_eq!(decisions.len(), 1);
    assert!(!decisions[0].allowed);
    assert_eq!(decisions[0].path, "/data");
}
