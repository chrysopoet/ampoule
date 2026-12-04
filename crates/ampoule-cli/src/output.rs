//! What each command prints: text for people, and JSON for scripts. The JSON shapes are described by
//! `ampoule schema` (see `schema.rs`), and the tests check real output against them.

use std::time::Duration;

use ampoule::Execution;
use serde_json::{json, Value as Json};

/// A command's answer: text for standard output, an optional report for people on standard error,
/// and the JSON that replaces both with `--json`.
pub struct Answer {
    pub text: String,
    pub report: Option<String>,
    pub json: Json,
}

pub fn json_text(value: &Json) -> String {
    format!(
        "{}\n",
        serde_json::to_string_pretty(value).unwrap_or_default()
    )
}

/// A byte count in the largest binary unit that keeps it at one or more.
fn bytes(count: u64) -> String {
    const UNITS: [&str; 4] = ["bytes", "KiB", "MiB", "GiB"];
    let mut value = count as f64;
    let mut unit = 0;
    while value >= 1024.0 && unit + 1 < UNITS.len() {
        value /= 1024.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{count} bytes")
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// How a program run by `run` ended. The text is a report on standard error: the program's own
/// output is on standard output.
pub fn ran(execution: &Execution, timeout: Option<Duration>) -> Answer {
    let ended = match (execution.timed_out, execution.code) {
        (true, _) => format!(
            "stopped at its time limit of {:.3} s",
            timeout.unwrap_or_default().as_secs_f64()
        ),
        (false, Some(code)) => format!("exit code {code}"),
        (false, None) => "killed by a signal".to_string(),
    };
    Answer {
        text: String::new(),
        report: Some(format!(
            "ampoule: {ended}, {:.3} s, peak memory {}\n",
            execution.elapsed.as_secs_f64(),
            bytes(execution.peak_memory)
        )),
        json: json!({
            "exit_code": execution.code,
            "timed_out": execution.timed_out,
            "elapsed_ms": execution.elapsed.as_secs_f64() * 1000.0,
            "peak_memory_bytes": execution.peak_memory,
        }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_byte_count_is_shown_in_its_largest_unit() {
        assert_eq!(bytes(512), "512 bytes");
        assert_eq!(bytes(1536), "1.5 KiB");
        assert_eq!(bytes(40 << 20), "40.0 MiB");
        assert_eq!(bytes(3 << 30), "3.0 GiB");
    }

    fn execution(code: Option<i32>, timed_out: bool) -> Execution {
        Execution {
            stdout: Vec::new(),
            stderr_tail: Vec::new(),
            code,
            elapsed: Duration::from_millis(1500),
            timed_out,
            peak_memory: 2 << 20,
        }
    }

    #[test]
    fn the_report_says_how_the_program_ended() {
        let report = |e| ran(&e, Some(Duration::from_secs(2))).report.unwrap();
        assert!(report(execution(Some(3), false)).contains("exit code 3"));
        assert!(report(execution(None, false)).contains("killed by a signal"));
        assert!(report(execution(None, true)).contains("time limit of 2.000 s"));
        assert!(report(execution(Some(0), false)).contains("peak memory 2.0 MiB"));
    }
}
