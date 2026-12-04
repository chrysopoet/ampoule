//! The command's errors. Each has a stable code, for `--json`, and an exit code: 2 when the request
//! was wrong, 1 when the program could not be started or the machine failed, 130 when interrupted.

use std::fmt;
#[cfg(test)]
use std::io;

use ampoule::{Error, NotStarted};

/// The table of error codes: one row per outcome a caller can match. It generates `code()`, the
/// list `CODES` and the examples the tests use. Its match is exhaustive, so a variant without a row
/// does not compile, and a row cannot be added without its example.
macro_rules! error_codes {
    ($( $($pat:pat_param)|+ => $code:literal, $example:expr; )*) => {
        impl CliError {
            /// The error's identity, as `--json` reports it. Scripts match it; it does not change.
            pub fn code(&self) -> &'static str {
                match self {
                    $( $($pat)|+ => $code, )*
                }
            }
        }

        /// Every code `code()` returns. `ampoule schema` lists them.
        pub const CODES: &[&str] = &[$($code),*];

        #[cfg(test)]
        fn examples() -> Vec<(CliError, &'static str)> {
            vec![$( ($example, $code) ),*]
        }
    };
}

#[derive(Debug)]
pub enum CliError {
    Usage(String),
    Ampoule(Error),
}

#[cfg(test)]
fn not_started(kind: io::ErrorKind) -> CliError {
    CliError::Ampoule(Error::not_started(io::Error::from(kind)))
}

error_codes! {
    CliError::Usage(_) | CliError::Ampoule(Error::NoProgram) => "usage", CliError::Usage("x".into());
    CliError::Ampoule(Error::NotStarted { reason: NotStarted::NotFound, .. }) => "program_not_found", not_started(io::ErrorKind::NotFound);
    CliError::Ampoule(Error::NotStarted { reason: NotStarted::NotAllowed, .. }) => "program_not_allowed", not_started(io::ErrorKind::PermissionDenied);
    CliError::Ampoule(Error::NotStarted { reason: NotStarted::Other, .. }) => "program_not_started", not_started(io::ErrorKind::OutOfMemory);
    CliError::Ampoule(Error::Interrupted) => "interrupted", CliError::Ampoule(Error::Interrupted);
    CliError::Ampoule(Error::Machine(_)) => "machine", CliError::Ampoule(Error::Machine(io::Error::other("x")));
}

impl CliError {
    pub fn exit_code(&self) -> u8 {
        match self {
            Self::Usage(_) | Self::Ampoule(Error::NoProgram) => 2,
            Self::Ampoule(Error::NotStarted { .. } | Error::Machine(_)) => 1,
            // Interrupted (Ctrl-C), as every product's command reports it.
            Self::Ampoule(Error::Interrupted) => 130,
        }
    }
}

impl fmt::Display for CliError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Usage(detail) => write!(f, "{detail}"),
            Self::Ampoule(Error::NoProgram) => write!(f, "no program given; write it after --"),
            Self::Ampoule(
                error @ Error::NotStarted {
                    reason: NotStarted::NotFound,
                    ..
                },
            ) => {
                write!(f, "{error}; check its name, or give its path")
            }
            Self::Ampoule(error) => write!(f, "{error}"),
        }
    }
}

impl From<Error> for CliError {
    fn from(error: Error) -> Self {
        Self::Ampoule(error)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_example_returns_its_row_code() {
        for (error, code) in examples() {
            assert_eq!(error.code(), code);
        }
    }

    #[test]
    fn the_listed_codes_are_unique_lower_snake_case_and_are_the_rows() {
        let mut sorted = CODES.to_vec();
        sorted.sort_unstable();
        sorted.dedup();
        assert_eq!(sorted.len(), CODES.len(), "a code appears twice");
        assert_eq!(examples().len(), CODES.len());
        for code in CODES {
            assert!(
                !code.is_empty() && code.chars().all(|c| c.is_ascii_lowercase() || c == '_'),
                "{code}"
            );
        }
    }

    #[test]
    fn each_error_has_the_exit_code_of_its_kind() {
        assert_eq!(CliError::Usage("x".into()).exit_code(), 2);
        assert_eq!(not_started(io::ErrorKind::NotFound).exit_code(), 1);
        assert_eq!(
            CliError::Ampoule(Error::Machine(io::Error::other("x"))).exit_code(),
            1
        );
        assert_eq!(CliError::Ampoule(Error::Interrupted).exit_code(), 130);
    }

    #[test]
    fn the_command_adds_what_to_do_next() {
        let message = not_started(io::ErrorKind::NotFound).to_string();
        assert!(
            message.ends_with("check its name, or give its path"),
            "{message}"
        );
    }
}
