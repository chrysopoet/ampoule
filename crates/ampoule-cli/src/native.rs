//! `ampoule native run` (ADR 0017, ADR 0018, ADR 0021): runs a program in the native sandbox, in the
//! foreground, until it exits or Ctrl-C, and reports how it ended, the memory of its group and its
//! GPU grant. The rules of a request and of the grant are the core's; this module only reads the
//! command line and prints.

use std::ffi::OsString;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

use ampoule::ServiceState;
use ampoule_process::System;
use ampoule_sandbox::{Confiner, GpuGrant, NativeFile, NativeRequest};
use serde_json::json;

use crate::error::CliError;
use crate::output::Answer;

/// What `native run` was given.
pub struct Args {
    pub folder: PathBuf,
    pub files: Vec<String>,
    pub read_only: Vec<PathBuf>,
    pub listen: bool,
    pub gpu: bool,
    pub argv: Vec<OsString>,
}

/// A `--file` value: `NAME=PATH`.
fn file(text: &str) -> Result<NativeFile, CliError> {
    let (name, host) = text
        .split_once('=')
        .filter(|(name, host)| !name.is_empty() && !host.is_empty())
        .ok_or_else(|| CliError::Usage(format!("--file takes NAME=PATH, not '{text}'")))?;
    Ok(NativeFile {
        name: name.to_string(),
        host: PathBuf::from(host),
    })
}

pub fn run(args: Args, interrupted: Arc<AtomicBool>) -> Result<Answer, CliError> {
    let mut argv = args.argv.into_iter();
    let program = PathBuf::from(argv.next().ok_or(ampoule::Error::NoProgram)?);
    let request = NativeRequest {
        folder: args.folder,
        program,
        args: argv.map(|arg| arg.to_string_lossy().into_owned()).collect(),
        files: args
            .files
            .iter()
            .map(|text| file(text))
            .collect::<Result<_, _>>()?,
        read_only: args.read_only,
        listen: args.listen,
        gpu: args.gpu,
    };
    let locations = ampoule_data::Locations::here()?;
    let exe = std::env::current_exe()
        .map_err(|error| CliError::Ampoule(ampoule::Error::Machine(error)))?;
    let program = Box::new(System::new(interrupted.clone()));
    // Each system's own sandbox: Landlock on Linux (ADR 0018), the App Sandbox elsewhere, which
    // refuses every system but macOS (ADR 0017).
    let confiner: Box<dyn Confiner> = if cfg!(target_os = "linux") {
        Box::new(ampoule_landlock::Landlock::new(
            program,
            ampoule_data::confine_beside(&exe),
            locations.native_runs_dir(),
        ))
    } else {
        Box::new(ampoule_appsandbox::AppSandbox::new(
            program,
            ampoule_data::cell_beside(&exe),
            locations.cells_dir(),
            locations.home(),
        ))
    };
    let gpu = GpuGrant::of(&request, confiner.as_ref());
    let mut service = confiner.start(&request)?;
    let code = loop {
        if interrupted.load(Ordering::SeqCst) {
            let _ = service.stop();
            return Err(CliError::Ampoule(ampoule::Error::Interrupted));
        }
        if let ServiceState::Exited(code) = service.state()? {
            break code;
        }
        thread::sleep(Duration::from_millis(100));
    };
    let stopped = service.stop()?;
    let tail = String::from_utf8_lossy(&service.tail()?).into_owned();
    // The helper becomes the program, so the service's own process is the program.
    let own = stopped.peak_footprint.unwrap_or(stopped.peak_memory);
    let mib = |bytes: u64| format!("{:.1} MiB", bytes as f64 / 1048576.0);
    let group = stopped
        .group_peak_footprint
        .or(stopped.group_peak_memory)
        .filter(|bytes| *bytes > 0)
        .map(|bytes| format!(" (its group's at the stop: {})", mib(bytes)))
        .unwrap_or_default();
    let ended = match code {
        Some(code) => format!("exit code {code}"),
        None => "ended by a signal".to_string(),
    };
    Ok(Answer {
        text: String::new(),
        report: Some(format!(
            "{tail}ampoule: the program ended: {ended}, peak memory {}{group}\n{}",
            mib(own),
            gpu_report(gpu)
        )),
        json: json!({
            "exit_code": code,
            "peak_memory_bytes": stopped.peak_memory,
            "peak_footprint_bytes": stopped.peak_footprint,
            "group_peak_footprint_bytes": stopped.group_peak_footprint,
            "group_peak_memory_bytes": stopped.group_peak_memory,
            "stderr_tail": tail,
            "gpu": { "granted": gpu.granted, "enforced": gpu.enforced },
        }),
    })
}

/// The report's line on the GPU, when there is something to say: what was granted, and plainly when
/// the system could not hold the program to it.
fn gpu_report(gpu: GpuGrant) -> &'static str {
    match (gpu.granted, gpu.enforced) {
        (true, _) => "ampoule: the program was granted the GPU\n",
        (false, true) => "",
        (false, false) => "ampoule: the program could use the GPU without --gpu: this system's sandbox cannot withhold it\n",
    }
}

#[cfg(test)]
mod tests {
    use super::{file, gpu_report};
    use ampoule_sandbox::GpuGrant;

    #[test]
    fn the_report_says_plainly_when_the_gpu_could_not_be_withheld() {
        let grant = |granted, enforced| GpuGrant { granted, enforced };
        assert!(gpu_report(grant(false, false)).contains("cannot withhold"));
        assert_eq!(gpu_report(grant(false, true)), "");
        assert!(gpu_report(grant(true, true)).contains("granted the GPU"));
        assert!(gpu_report(grant(true, false)).contains("granted the GPU"));
    }

    #[test]
    fn a_file_is_name_equals_path() {
        let parsed = file("model=/m/q4.gguf").unwrap();
        assert_eq!(parsed.name, "model");
        assert_eq!(parsed.host, std::path::PathBuf::from("/m/q4.gguf"));
        for bad in ["model", "=x", "model=", ""] {
            assert!(file(bad).is_err(), "{bad:?}");
        }
    }
}
