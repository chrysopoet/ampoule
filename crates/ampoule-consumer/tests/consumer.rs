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
