//! One run of ADR 0068's measurement: a typed channel between the host and a program in a real
//! guest, over a granted host socket. Boots one sandbox session through `ampoule-vm`, runs the
//! channel's `echo` example in it, and times 200 round trips of one 16-byte message, and 50
//! exchanges of two small messages in a row (the case Nagle's algorithm delays). For scale, it also
//! times 200 round trips over a Unix socket pair on the host alone. Prints JSON, medians in µs.
//! Usage: channel-round-trip RUNNER IMAGE_ROOTFS GUEST_ECHO
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Instant;

use ampoule_vm::channel::{Channel, Listener};

fn median(mut times: Vec<f64>) -> f64 {
    times.sort_by(|a, b| a.partial_cmp(b).expect("measurement step failed"));
    times[times.len() / 2]
}

fn p90(mut times: Vec<f64>) -> f64 {
    times.sort_by(|a, b| a.partial_cmp(b).expect("measurement step failed"));
    times[times.len() * 9 / 10]
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let (runner, image_source, guest) = (&args[1], PathBuf::from(&args[2]), &args[3]);
    let scratch = tempfile::tempdir().expect("measurement step failed");
    let scratch = scratch.path();
    let (home, project, tools) = (scratch.join("home"), scratch.join("project"), scratch.join("tools"));
    for dir in [&home, &project, &tools] {
        std::fs::create_dir_all(dir).expect("measurement step failed");
    }
    std::fs::copy(guest, tools.join("echo")).expect("measurement step failed");
    let digest = image_source.parent().expect("measurement step failed").file_name().expect("measurement step failed").to_string_lossy().into_owned();
    let image = home.join(".chrysopoet/ampoule/images").join(&digest).join("rootfs");
    std::fs::create_dir_all(image.parent().expect("measurement step failed")).expect("measurement step failed");
    assert!(Command::new("cp").args(["-c", "-R", "-p"]).arg(&image_source).arg(&image).status().expect("measurement step failed").success());
    let locations = ampoule_data::Locations::at(home.clone(), home.clone());
    locations.locate_or_create_workspace(&project).expect("measurement step failed");
    let secrets = ampoule_vm::Secrets::new(locations, Arc::new(ampoule_testkit::FakeSecretStore::default()));
    let vm = ampoule_vm::Vm::new(secrets, Path::new(runner).to_path_buf(), Arc::default());
    let file = ampoule_policy::PolicyFile {
        image_digest: digest,
        memory_mib: 512,
        cpus: 2,
        ..ampoule_policy::default_file(std::env::consts::ARCH, 2).expect("measurement step failed")
    };
    let sockets = tempfile::Builder::new().prefix("c").tempdir_in("/tmp").expect("measurement step failed");
    let listener = Listener::bind(sockets.path().join("channel.sock")).expect("measurement step failed");
    let mut prepared = vm.prepare(&project, file, &ampoule_policy::Source::Default, &|_| {}).expect("measurement step failed");
    prepared.add_read_only(&tools, "/tools");
    prepared.add_channel(&listener, 7100);
    let mut session = vm.open(prepared).expect("measurement step failed");
    let host = std::thread::spawn(move || {
        let mut channel = listener.accept().expect("measurement step failed");
        let message = [7u8; 16];
        let mut one = Vec::new();
        for _ in 0..200 {
            let started = Instant::now();
            channel.send(&message).expect("measurement step failed");
            assert_eq!(channel.receive().expect("measurement step failed").expect("measurement step failed"), message);
            one.push(started.elapsed().as_secs_f64() * 1e6);
        }
        let mut two = Vec::new();
        for _ in 0..50 {
            let started = Instant::now();
            channel.send(b"first").expect("measurement step failed");
            channel.send(b"second").expect("measurement step failed");
            assert_eq!(channel.receive().expect("measurement step failed").expect("measurement step failed"), b"first");
            assert_eq!(channel.receive().expect("measurement step failed").expect("measurement step failed"), b"second");
            two.push(started.elapsed().as_secs_f64() * 1e6);
        }
        channel.end().expect("measurement step failed");
        assert_eq!(channel.receive().expect("measurement step failed"), None);
        (one, two)
    });
    let outcome = session.session().exec(ampoule_sandbox::GuestCommand::new(["/tools/echo", "7100"])).expect("measurement step failed");
    assert_eq!(outcome.exit, ampoule_sandbox::GuestExit::Code(0), "{}", String::from_utf8_lossy(&outcome.stderr));
    let (one, two) = host.join().expect("measurement step failed");
    session.finish().expect("measurement step failed");

    let (a, b) = std::os::unix::net::UnixStream::pair().expect("measurement step failed");
    let (mut a, mut b) = (Channel::new(a).expect("measurement step failed"), Channel::new(b).expect("measurement step failed"));
    let echo = std::thread::spawn(move || {
        while let Some(message) = b.receive().expect("measurement step failed") {
            b.send(&message).expect("measurement step failed");
        }
    });
    let mut pair = Vec::new();
    for _ in 0..200 {
        let started = Instant::now();
        a.send(&[7u8; 16]).expect("measurement step failed");
        a.receive().expect("measurement step failed").expect("measurement step failed");
        pair.push(started.elapsed().as_secs_f64() * 1e6);
    }
    a.end().expect("measurement step failed");
    echo.join().expect("measurement step failed");
    println!(
        "{{\"round_trip_us\": {:.1}, \"round_trip_p90_us\": {:.1}, \"two_messages_us\": {:.1}, \"pair_round_trip_us\": {:.1}}}",
        median(one.clone()), p90(one), median(two), median(pair)
    );
}
