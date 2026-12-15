//! The runner of one belljar guest: see `ampoule_belljar::runner`, and `--help`.

#[cfg(unix)]
fn main() {
    use ampoule_belljar::protocol::{
        help, protocol_of_line, RunnerLine, EXIT_FAILED, EXIT_NO_PLATFORM, EXIT_PROTOCOL,
        EXIT_USAGE, PROTOCOL,
    };

    let words: Vec<std::ffi::OsString> = std::env::args_os().skip(1).collect();
    let text: Vec<String> = words
        .iter()
        .map(|word| word.to_string_lossy().into_owned())
        .collect();
    if matches!(text.as_slice(), [flag] if flag == "--help" || flag == "-h") {
        print!("{}", help());
        return;
    }
    // Before the rest of the line: a host with another protocol may send flags this runner lacks.
    match protocol_of_line(&text) {
        Some(sent) if sent == PROTOCOL => {}
        Some(_) => {
            eprintln!("{PROTOCOL}");
            std::process::exit(EXIT_PROTOCOL)
        }
        None => {
            eprintln!("ampoule-belljar-runner: the command line starts with --protocol {PROTOCOL}");
            std::process::exit(EXIT_USAGE)
        }
    }
    let line = RunnerLine::parse(&words[2..]).unwrap_or_else(|message| {
        eprintln!("ampoule-belljar-runner: {message}");
        std::process::exit(EXIT_USAGE)
    });
    let mut platform = match belljar_hvf::HvfPlatform::new() {
        Ok(platform) => platform,
        Err(belljar::Error::NoPlatform) => {
            eprintln!("ampoule-belljar-runner: this system has no belljar platform");
            std::process::exit(EXIT_NO_PLATFORM)
        }
        Err(error) => {
            eprintln!("ampoule-belljar-runner: the platform cannot start: {error}");
            std::process::exit(EXIT_FAILED)
        }
    };
    let served = match line {
        RunnerLine::World(args) => ampoule_belljar::runner::serve(*args, &mut platform),
        RunnerLine::Clone(args) => ampoule_belljar::runner::serve_clone(args, &mut platform),
    };
    if let Err(failure) = served {
        eprintln!("ampoule-belljar-runner: {}", failure.message);
        std::process::exit(failure.code)
    }
}

#[cfg(not(unix))]
fn main() {
    eprintln!("ampoule-belljar-runner: this system has no belljar platform");
    std::process::exit(ampoule_belljar::protocol::EXIT_NO_PLATFORM);
}
