#[cfg(test)]
mod suite {
    use std::ffi::OsString;

    use poet_sandbox::{ClonePriority, Hide};
    #[cfg(unix)]
    use poet_sandbox_wire::{write_frame, Request, RunRequest};

    #[cfg(unix)]
    use super::super::wire::{ASK_CHECKED_CLONE, CHECKED_LIMIT};
    use super::super::*;

    #[test]
    fn a_command_line_reads_back_as_it_was_made() {
        let args = RunnerArgs {
            socket: "/tmp/a.sock".into(),
            scratch: "/tmp/s".into(),
            root: "/tmp/root".into(),
            root_image: Some("/packs/userland.img".into()),
            grants: vec![
                GrantArg {
                    host: "/p".into(),
                    guest: "/work".into(),
                    read_only: false,
                },
                GrantArg {
                    host: "/v".into(),
                    guest: "/vendor".into(),
                    read_only: true,
                },
            ],
            disks: vec![DiskArg {
                image: "/packs/rust.img".into(),
                guest: "/toolchains/rust".into(),
            }],
            relay: None,
            proxy_port: 27631,
            ports: vec![],
            overlay: Some(OverlayArg {
                target: "/work".into(),
                lower: "/.poet-sandbox/lower".into(),
                upper: "/.poet-sandbox/layer/upper".into(),
                hide: Hide {
                    review: vec!["target".into()],
                    skip: vec!["repos/".into(), "a b".into()],
                    skip_ignored: true,
                },
                seeds: vec![
                    SeedArg {
                        image: "/seeds/a.img".into(),
                        path: "target".into(),
                    },
                    SeedArg {
                        image: "/seeds/b c.img".into(),
                        path: "web/node_modules".into(),
                    },
                ],
            }),
            memory_mib: Some(2048),
            cpus: Some(4),
            read_ahead: Some("/tmp/read-ahead.txt".into()),
        };
        let words = args.to_command_line();
        let text: Vec<String> = words
            .iter()
            .map(|w| w.to_string_lossy().into_owned())
            .collect();
        assert_eq!(protocol_of_line(&text), Some(PROTOCOL));
        assert_eq!(RunnerArgs::parse(&words[2..]), Ok(args));
    }

    #[test]
    fn a_wrong_command_line_says_what_is_wrong() {
        let parse = |words: &[&str]| {
            RunnerArgs::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert!(parse(&["--socket", "s", "--scratch", "d"])
            .unwrap_err()
            .contains("--root"));
        assert!(parse(&["--root", "r", "--root", "r"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--grant", "/h", "/g", "rx"])
            .unwrap_err()
            .contains("ro or rw"));
        assert!(parse(&["--memory-mib", "0"]).unwrap_err().contains("MiB"));
        assert!(parse(&["--cpus", "0"]).unwrap_err().contains("processors"));
        assert!(parse(&["--cpus", "1", "--cpus", "2"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--overlay", "/w", "/l"])
            .unwrap_err()
            .contains("value"));
        assert!(
            parse(&["--overlay", "/w", "/l", "/u", "--overlay", "/w", "/l", "/u"])
                .unwrap_err()
                .contains("twice")
        );
        assert!(parse(&["--skip", "x"]).unwrap_err().contains("--overlay"));
        assert!(parse(&["--skip-ignored"])
            .unwrap_err()
            .contains("--overlay"));
        assert!(parse(&["--skip-ignored", "--skip-ignored"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--seed", "/i", "target"])
            .unwrap_err()
            .contains("--overlay"));
        for bad in ["/etc", "../x", "a/../b", "", "a//b", "a/."] {
            assert!(
                parse(&["--overlay", "/w", "/l", "/u", "--seed", "/i", bad])
                    .unwrap_err()
                    .contains("seed"),
                "{bad}"
            );
        }
        assert!(parse(&["--other"]).unwrap_err().contains("unknown"));
        assert!(parse(&["--socket"]).unwrap_err().contains("value"));
    }

    #[test]
    fn a_worlds_relay_and_ports_read_back_and_a_bad_port_is_refused() {
        let args = RunnerArgs {
            socket: "/tmp/a.sock".into(),
            scratch: "/tmp/s".into(),
            root: "/tmp/r".into(),
            root_image: None,
            grants: vec![],
            disks: vec![],
            relay: Some("/tmp/relay.sock".into()),
            proxy_port: 3128,
            ports: vec![
                (8080, "/tmp/p8080.sock".into()),
                (9000, "/tmp/p9000.sock".into()),
            ],
            overlay: None,
            memory_mib: None,
            cpus: None,
            read_ahead: None,
        };
        let words = args.to_command_line();
        assert_eq!(
            RunnerLine::parse(&words[2..]),
            Ok(RunnerLine::World(Box::new(args)))
        );
        let parse = |words: &[&str]| {
            RunnerLine::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        let base = ["--socket", "a", "--scratch", "s", "--root", "r"];
        let with = |more: &[&str]| parse(&[&base[..], more].concat());
        assert!(with(&["--port", "0", "/p"]).unwrap_err().contains("port"));
        assert!(with(&["--proxy-port", "70000"])
            .unwrap_err()
            .contains("port"));
        assert!(with(&["--proxy-port", "1", "--proxy-port", "2"])
            .unwrap_err()
            .contains("twice"));
        assert!(matches!(
            with(&[]),
            Ok(RunnerLine::World(args)) if args.proxy_port == poet_sandbox::DEFAULT_PROXY_PORT
        ));
    }

    #[test]
    fn a_clones_command_line_reads_back_and_a_worlds_stays_a_worlds() {
        let args = CloneArgs {
            socket: "/tmp/c.sock".into(),
            state: "/tmp/s/kept-1.state".into(),
            image: "/tmp/s/kept-1.img".into(),
            shared: vec!["/packs/root.img".into(), "/packs/rust.img".into()],
            priority: ClonePriority::Background,
            read_ahead: Some("/tmp/clone-ra.txt".into()),
        };
        let words = args.to_command_line();
        assert_eq!(RunnerLine::parse(&words[2..]), Ok(RunnerLine::Clone(args)));
        let parse = |words: &[&str]| {
            RunnerLine::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert!(matches!(
            parse(&["--clone", "s", "--socket", "a", "--image", "i"]),
            Ok(RunnerLine::Clone(args)) if args.priority == ClonePriority::Normal
        ));
        assert!(matches!(
            parse(&["--clone", "s", "--socket", "a", "--image", "i", "--priority", "utility"]),
            Ok(RunnerLine::Clone(args)) if args.priority == ClonePriority::Utility
        ));
        assert!(parse(&["--clone", "s", "--priority", "idle"])
            .unwrap_err()
            .contains("--priority"));
        assert!(parse(&[
            "--clone",
            "s",
            "--priority",
            "normal",
            "--priority",
            "utility"
        ])
        .unwrap_err()
        .contains("twice"));
        assert!(parse(&["--clone", "s", "--socket", "a"])
            .unwrap_err()
            .contains("--image"));
        assert!(parse(&["--clone", "s", "--clone", "t"])
            .unwrap_err()
            .contains("twice"));
        assert!(parse(&["--clone", "s", "--root", "r"])
            .unwrap_err()
            .contains("unknown"));
        assert!(parse(&["--clone"]).unwrap_err().contains("value"));
        assert!(matches!(
            parse(&["--socket", "a", "--scratch", "s", "--root", "r"]),
            Ok(RunnerLine::World(_))
        ));
    }

    #[cfg(unix)]
    #[test]
    fn the_runners_own_requests_and_the_wires_read_back_as_written() {
        let run = RunRequest {
            argv: vec![b"cat".to_vec()],
            dir: Some(b"/work".to_vec()),
            env: vec![(b"A".to_vec(), b"b".to_vec())],
        };
        for asked in [
            Asked::Wire(Request::Ping),
            Asked::Wire(Request::Run(run.clone())),
            Asked::WritableKeep(run.clone()),
            Asked::WritableClone([1; 7], vec![0, 255]),
            Asked::Keep(run),
            Asked::Clone(b"task 1\n".to_vec()),
            Asked::Clone(vec![]),
            Asked::CheckedClone([0, 1, 2, 3, 4, 5, u64::MAX], vec![0, 255]),
        ] {
            let mut bytes = vec![];
            write_asked(&mut bytes, &asked).unwrap();
            assert_eq!(read_asked(&mut bytes.as_slice()).unwrap(), Some(asked));
        }
        let mut too_much = vec![];
        let big = Asked::Clone(vec![0; INPUT_LIMIT + 1]);
        assert!(write_asked(&mut too_much, &big).is_err());
        let big = Asked::CheckedClone([0; 7], vec![0; INPUT_LIMIT + 1]);
        assert!(write_asked(&mut too_much, &big).is_err());
        let mut short = vec![];
        write_frame(&mut short, &[ASK_CHECKED_CLONE, 0], CHECKED_LIMIT).unwrap();
        assert!(read_asked(&mut short.as_slice()).is_err());
    }

    #[test]
    fn the_help_names_every_exit_code() {
        let help = help();
        for code in [
            EXIT_USAGE,
            EXIT_NO_PLATFORM,
            EXIT_FAILED,
            EXIT_PROTOCOL,
            EXIT_ENTITLEMENT,
        ] {
            assert!(help.contains(&code.to_string()), "{code}");
        }
        assert!(help.contains(&format!("--protocol {PROTOCOL}")));
        assert!(help.contains("--read-ahead"));
    }

    #[test]
    fn read_ahead_ranges_round_trip_and_reject_malformed_lines() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("ra.txt");
        let ranges = vec![
            ReadAheadRange::new(ReadAheadTarget::Image, 4096, 16384),
            ReadAheadRange::new(ReadAheadTarget::Base, 0, 65536),
            ReadAheadRange::shared(0, 8192, 32768),
            ReadAheadRange::from_holder(poet_vm_image::Holder::Shared(2), 16384, 4096),
        ];
        write_read_ahead_file(&file, &ranges).unwrap();
        assert_eq!(read_read_ahead_file(&file), Ok(ranges));

        let bad = dir.path().join("bad.txt");
        std::fs::write(&bad, "unknown 0 10\n").unwrap();
        assert!(read_read_ahead_file(&bad)
            .unwrap_err()
            .contains("unknown read-ahead target"));
        std::fs::write(&bad, "shared:abc 0 10\n").unwrap();
        assert!(read_read_ahead_file(&bad)
            .unwrap_err()
            .contains("shared image index"));
        std::fs::write(&bad, "image 0\n").unwrap();
        assert!(read_read_ahead_file(&bad).unwrap_err().contains("expected"));

        let parse = |words: &[&str]| {
            RunnerLine::parse(&words.iter().map(OsString::from).collect::<Vec<_>>())
        };
        assert!(parse(&[
            "--socket",
            "a",
            "--scratch",
            "s",
            "--root",
            "r",
            "--read-ahead",
            "a",
            "--read-ahead",
            "b"
        ])
        .unwrap_err()
        .contains("twice"));
        assert!(parse(&[
            "--clone",
            "s",
            "--socket",
            "a",
            "--image",
            "i",
            "--read-ahead",
            "a",
            "--read-ahead",
            "b"
        ])
        .unwrap_err()
        .contains("twice"));
    }
}
