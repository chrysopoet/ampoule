//! One Ledgerbook trial. The runner is the only service child in this fixture.
use super::{real, Real};
use serde_json::{json, Value};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdout, Command, Stdio};
use std::time::{Duration, Instant};

struct World {
    child: Child,
    lines: BufReader<ChildStdout>,
}

impl World {
    fn open(real: &Real) -> Self {
        let mut child = Command::new(env!("CARGO_BIN_EXE_poet-sandbox"))
            .args(["vm", "session", "--workspace"])
            .arg(&real.project)
            .arg("--policy")
            .arg(&real.policy)
            .env("HOME", &real.home)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let lines = BufReader::new(child.stdout.take().unwrap());
        Self { child, lines }
    }

    fn event(&mut self) -> Value {
        let mut line = String::new();
        assert_ne!(self.lines.read_line(&mut line).unwrap(), 0, "missing event");
        serde_json::from_str(&line).unwrap()
    }

    fn run(&mut self, script: &str) -> String {
        let request = json!({"argv": ["sh", "-c", script]});
        writeln!(self.child.stdin.as_mut().unwrap(), "{request}").unwrap();
        let mut text = String::new();
        loop {
            let event = self.event();
            match event["event"].as_str().unwrap() {
                "output" => text.push_str(event["text"].as_str().unwrap()),
                "exited" => {
                    assert_eq!(event["exit"]["code"], 0);
                    return text;
                }
                "refused" | "finished" => panic!("unexpected event {event}"),
                _ => (),
            }
        }
    }

    fn runner(&self) -> u32 {
        let out = Command::new("pgrep")
            .args(["-P", &self.child.id().to_string()])
            .output()
            .unwrap();
        assert!(out.status.success());
        String::from_utf8(out.stdout)
            .unwrap()
            .trim()
            .parse()
            .unwrap()
    }

    fn close(mut self) {
        drop(self.child.stdin.take());
        let last = self.event();
        assert_eq!(last["event"], "finished");
        assert!(self.child.wait().unwrap().success());
    }
}

fn rss(pid: u32) -> u64 {
    let output = Command::new("ps")
        .args(["-p", &pid.to_string(), "-o", "rss=,comm="])
        .output()
        .unwrap();
    let line = String::from_utf8(output.stdout).unwrap();
    assert!(
        line.trim_end().ends_with("ampoule-belljar-runner"),
        "{line}"
    );
    line.split_whitespace()
        .next()
        .unwrap()
        .parse::<u64>()
        .unwrap()
        * 1024
}

#[test]
#[ignore = "signed release runner, local userland and Ledgerbook"]
fn idle_wake() {
    let fresh = match std::env::var("IDLE_MODE").unwrap().as_str() {
        "fresh" => true,
        "reuse" => false,
        _ => panic!("unknown mode"),
    };
    let real = real();
    let mut world = World::open(&real);
    assert_eq!(
        world.run("head -c 33554432 /dev/zero > /tmp/load && rm /tmp/load && cat /work/notes.txt"),
        "before"
    );
    let pid = world.runner();
    let active = rss(pid);
    let mut kept = if fresh {
        world.close();
        None
    } else {
        Some(world)
    };
    // Two bounded CPU peers during idle and wake. No allocation growth or I/O.
    let workers = match std::env::var("IDLE_LOAD").unwrap().as_str() {
        "quiet" => 0,
        "busy" => 2,
        _ => panic!("unknown load"),
    };
    let ready = std::sync::Arc::new(std::sync::Barrier::new(workers + 1));
    let peers: Vec<_> = (0..workers)
        .map(|_| {
            let ready = ready.clone();
            std::thread::spawn(move || {
                let end = Instant::now() + Duration::from_secs(2);
                ready.wait();
                let mut word = 1u64;
                while Instant::now() < end {
                    for _ in 0..1024 {
                        word = std::hint::black_box(word.wrapping_mul(31).wrapping_add(1));
                    }
                }
                end
            })
        })
        .collect();
    ready.wait();
    std::thread::sleep(Duration::from_secs(1));
    let idle = if let Some(session) = &kept {
        assert_eq!(session.runner(), pid);
        rss(pid)
    } else {
        assert!(!Command::new("ps")
            .args(["-p", &pid.to_string()])
            .output()
            .unwrap()
            .status
            .success());
        0
    };
    std::fs::write(real.project.join("notes.txt"), "after idle").unwrap();
    let start = Instant::now();
    let mut resumed = kept.take().unwrap_or_else(|| World::open(&real));
    let reply = resumed.run("cat /work/notes.txt");
    let finished = Instant::now();
    let wake = finished.duration_since(start).as_micros();
    assert_eq!(reply, "after idle");
    resumed.close();
    for peer in peers {
        assert!(peer.join().unwrap() >= finished, "load ended before reply");
    }
    println!("IDLE {}", json!({"wake":wake,"idle":idle,"active":active}));
}
