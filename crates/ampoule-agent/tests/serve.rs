//! The agent's logic over a pair of sockets, as the host would drive it over vsock. Unix only.
#![cfg(unix)]

use std::os::unix::net::UnixStream;
use std::thread;
use std::time::{Duration, Instant};

use ampoule_wire::{
    read_response, write_request, Exit, Refusal, Request, Response, RunRequest, Stream,
};

/// A client of one served connection. Dropping it ends the connection, and the server with it.
struct Client {
    stream: UnixStream,
    server: Option<thread::JoinHandle<Result<(), ampoule_wire::WireError>>>,
}

fn connect() -> Client {
    let (client, server) = UnixStream::pair().unwrap();
    let mut to = server.try_clone().unwrap();
    let mut from = server;
    let server = thread::spawn(move || ampoule_agent::serve(&mut from, &mut to));
    Client {
        stream: client,
        server: Some(server),
    }
}

impl Client {
    fn send(&mut self, request: &Request) {
        write_request(&mut self.stream, request).unwrap();
    }

    fn next(&mut self) -> Response {
        read_response(&mut self.stream).unwrap().expect("an answer")
    }

    /// Everything a `Run` answers: its output by stream, and its last response.
    fn run(&mut self, request: RunRequest) -> (Vec<u8>, Vec<u8>, Response) {
        self.send(&Request::Run(request));
        let (mut out, mut err) = (vec![], vec![]);
        loop {
            match self.next() {
                Response::Output {
                    stream: Stream::Stdout,
                    data,
                } => out.extend(data),
                Response::Output {
                    stream: Stream::Stderr,
                    data,
                } => err.extend(data),
                last => return (out, err, last),
            }
        }
    }

    fn finish(mut self) -> Result<(), ampoule_wire::WireError> {
        // A server that ended the connection itself has closed its end, and on macOS a shutdown
        // of a socket whose peer is closed fails with "not connected": the connection is over
        // either way.
        if let Err(error) = self.stream.shutdown(std::net::Shutdown::Both) {
            assert_eq!(error.kind(), std::io::ErrorKind::NotConnected, "{error}");
        }
        self.server.take().unwrap().join().unwrap()
    }

    /// Waits until the server has returned, without touching the connection.
    fn wait_until_the_server_ends(&self) {
        let server = self.server.as_ref().unwrap();
        let started = Instant::now();
        while !server.is_finished() {
            assert!(
                started.elapsed() < Duration::from_secs(10),
                "the server went on"
            );
            thread::sleep(Duration::from_millis(5));
        }
    }
}

fn argv(words: &[&str]) -> Vec<Vec<u8>> {
    words.iter().map(|w| w.as_bytes().to_vec()).collect()
}

fn sh(script: &str) -> RunRequest {
    RunRequest {
        argv: argv(&["sh", "-c", script]),
        dir: None,
        env: vec![],
    }
}

#[test]
fn it_answers_a_ping_and_ends_when_the_connection_does() {
    let mut client = connect();
    client.send(&Request::Ping);
    assert_eq!(client.next(), Response::Pong);
    client.send(&Request::Ping);
    assert_eq!(client.next(), Response::Pong);
    client.finish().unwrap();
}

#[test]
fn a_command_streams_each_stream_and_exits_with_its_code() {
    let mut client = connect();
    let (out, err, last) = client.run(sh("echo out; echo err >&2; exit 3"));
    assert_eq!((out, err), (b"out\n".to_vec(), b"err\n".to_vec()));
    assert_eq!(last, Response::Exited(Exit::Code(3)));
    client.finish().unwrap();
}

#[test]
fn a_command_ended_by_a_signal_says_which() {
    let mut client = connect();
    let (_, _, last) = client.run(sh("kill -9 $$"));
    assert_eq!(last, Response::Exited(Exit::Signal(9)));
}

#[test]
fn a_large_output_arrives_whole_and_in_order() {
    let mut client = connect();
    let (out, _, last) = client.run(sh(
        "i=0; while [ $i -lt 20000 ]; do echo line$i; i=$((i+1)); done",
    ));
    assert_eq!(last, Response::Exited(Exit::Code(0)));
    let text = String::from_utf8(out).unwrap();
    let expected: String = (0..20000).map(|i| format!("line{i}\n")).collect();
    assert_eq!(text, expected);
}

#[test]
fn the_folder_and_the_variables_of_the_request_are_used() {
    let dir = std::env::temp_dir();
    let mut client = connect();
    let mut request = sh("pwd -P; echo $AMPOULE_TEST_VALUE");
    request.dir = Some(dir.as_os_str().as_encoded_bytes().to_vec());
    request.env = vec![(b"AMPOULE_TEST_VALUE".to_vec(), b"set".to_vec())];
    let (out, _, last) = client.run(request);
    let text = String::from_utf8(out).unwrap();
    let real = std::fs::canonicalize(&dir).unwrap();
    assert_eq!(text, format!("{}\nset\n", real.display()));
    assert_eq!(last, Response::Exited(Exit::Code(0)));
}

#[test]
fn a_command_that_cannot_start_is_refused_with_its_reason() {
    let mut client = connect();
    let run = |client: &mut Client, words: &[&str]| {
        client
            .run(RunRequest {
                argv: argv(words),
                dir: None,
                env: vec![],
            })
            .2
    };
    assert_eq!(run(&mut client, &[]), Response::Refused(Refusal::NoProgram));
    assert_eq!(
        run(&mut client, &["/nonexistent/program"]),
        Response::Refused(Refusal::NotFound)
    );
    let file = std::env::temp_dir().join(format!("ampoule-agent-{}", std::process::id()));
    std::fs::write(&file, "not a program").unwrap();
    let denied = run(&mut client, &[file.to_str().unwrap()]);
    std::fs::remove_file(&file).unwrap();
    assert_eq!(denied, Response::Refused(Refusal::NotAllowed));
    // The connection still works after a refusal.
    client.send(&Request::Ping);
    assert_eq!(client.next(), Response::Pong);
}

#[test]
fn what_a_command_leaves_running_ends_with_it() {
    let mut client = connect();
    let started = Instant::now();
    // The background process holds the output pipes open for half a minute unless it is killed.
    let (out, _, last) = client.run(sh("sleep 30 & echo started"));
    assert_eq!(out, b"started\n");
    assert_eq!(last, Response::Exited(Exit::Code(0)));
    assert!(
        started.elapsed() < Duration::from_secs(20),
        "the orphan was waited for"
    );
}

#[test]
fn a_command_whose_connection_ends_is_stopped() {
    let dir = tempfile::tempdir().unwrap();
    let late = dir.path().join("late.txt");
    let mut client = connect();
    client.send(&Request::Run(sh(&format!(
        "sleep 1; echo late > '{}'",
        late.display()
    ))));
    // The host closes the connection at a time limit, before the command ends.
    thread::sleep(Duration::from_millis(200));
    client.stream.shutdown(std::net::Shutdown::Both).unwrap();
    let _ = client.server.take().unwrap().join().unwrap();
    thread::sleep(Duration::from_millis(1500));
    assert!(
        !late.exists(),
        "the command went on after its connection ended"
    );
}

/// A command on a terminal (ADR 0029): it has the size it was given and a terminal of its own, the
/// input sent reaches it, and what it writes comes back as standard output.
#[test]
fn a_command_on_a_terminal_reads_input_and_has_its_size() {
    let mut client = connect();
    client.send(&Request::Terminal {
        run: sh("stty size; read line; echo got:$line; tty"),
        rows: 33,
        cols: 77,
    });
    client.send(&Request::Input(b"hi\n".to_vec()));
    let mut out = Vec::new();
    let last = loop {
        match client.next() {
            Response::Output { data, .. } => out.extend(data),
            last => break last,
        }
    };
    assert_eq!(last, Response::Exited(Exit::Code(0)));
    let text = String::from_utf8_lossy(&out);
    assert!(text.contains("33 77"), "{text}");
    assert!(text.contains("got:hi"), "{text}");
    assert!(text.contains("/dev/"), "it has a terminal: {text}");
    assert!(client.finish().is_ok());
}

#[test]
fn commands_run_one_after_another_on_one_connection() {
    let mut client = connect();
    for n in 0..3 {
        let (out, _, last) = client.run(sh(&format!("echo {n}")));
        assert_eq!(out, format!("{n}\n").into_bytes());
        assert_eq!(last, Response::Exited(Exit::Code(0)));
    }
}

#[test]
fn a_garbled_request_ends_the_connection_with_its_error() {
    use std::io::Write;
    let mut client = connect();
    client.stream.write_all(&[0, 0, 0, 1, 99]).unwrap();
    // The server ends the connection before the client closes it, as it may on a loaded machine.
    client.wait_until_the_server_ends();
    assert!(matches!(
        client.finish(),
        Err(ampoule_wire::WireError::UnknownTag(99))
    ));
}

#[cfg(target_os = "linux")]
#[test]
fn a_check_reports_the_build_and_what_this_machine_has() {
    let mut client = connect();
    client.send(&Request::Check);
    match client.next() {
        Response::Checked(checks) => {
            assert_eq!(checks.build, ampoule_agent::BUILD);
            assert!(!checks.interfaces.contains(&"lo".to_string()));
        }
        other => panic!("{other:?}"),
    }
}
