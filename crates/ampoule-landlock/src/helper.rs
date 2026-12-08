//! What the helper `ampoule-confine` does (ADR 0015): reads its command line, confines itself, and
//! becomes the program. In the library, so its rules are tested and documented with it.

use std::io;

/// The helper's command line, read.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Policy {
    /// The lowest Landlock ABI the helper accepts: 6 unless `--require-abi` says more.
    pub abi: u8,
    /// Paths the program may read and execute.
    pub exec: Vec<String>,
    /// Paths the program may read.
    pub read: Vec<String>,
    /// Paths the program may read, write, create in and remove from. A socket is made in them only
    /// with `socket`.
    pub write: Vec<String>,
    /// Devices the program may read, write and control.
    pub devices: Vec<String>,
    /// Whether the program may bind TCP ports.
    pub listen: bool,
    /// Whether the program may make a Unix socket in its `write` paths (ADR 0040).
    pub socket: bool,
    /// The program the helper becomes.
    pub program: String,
    /// Its arguments.
    pub args: Vec<String>,
}

/// The lowest Landlock ABI that confines files, TCP and scopes: Linux 6.12.
pub const LOWEST_ABI: u8 = 6;

impl Policy {
    /// Reads the helper's arguments, or says what is wrong with them.
    pub fn parse(args: &[String]) -> Result<Policy, String> {
        let mut policy = Policy {
            abi: LOWEST_ABI,
            ..Policy::default()
        };
        let mut words = args.iter();
        loop {
            let Some(word) = words.next() else {
                return Err("no program; write it after --".to_string());
            };
            let mut value = |flag: &str| {
                words
                    .next()
                    .cloned()
                    .ok_or_else(|| format!("{flag} needs a value"))
            };
            match word.as_str() {
                "--exec" => policy.exec.push(value("--exec")?),
                "--read" => policy.read.push(value("--read")?),
                "--write" => policy.write.push(value("--write")?),
                "--device" => policy.devices.push(value("--device")?),
                "--listen" => policy.listen = true,
                "--socket" => policy.socket = true,
                "--require-abi" => {
                    let abi = value("--require-abi")?;
                    policy.abi = abi
                        .parse()
                        .ok()
                        .filter(|abi| *abi >= LOWEST_ABI)
                        .ok_or_else(|| {
                            format!("--require-abi takes {LOWEST_ABI} or more, not {abi}")
                        })?;
                }
                "--" => break,
                other => return Err(format!("unknown argument {other}")),
            }
        }
        policy.program = words
            .next()
            .cloned()
            .ok_or_else(|| "no program; write it after --".to_string())?;
        policy.args = words.cloned().collect();
        Ok(policy)
    }

    /// The helper's arguments for this policy: the inverse of [`Policy::parse`].
    pub fn to_args(&self) -> Vec<String> {
        let mut args = Vec::new();
        if self.abi != LOWEST_ABI {
            args.extend(["--require-abi".to_string(), self.abi.to_string()]);
        }
        for (flag, paths) in [
            ("--exec", &self.exec),
            ("--read", &self.read),
            ("--write", &self.write),
            ("--device", &self.devices),
        ] {
            for path in paths {
                args.extend([flag.to_string(), path.clone()]);
            }
        }
        if self.listen {
            args.push("--listen".to_string());
        }
        if self.socket {
            args.push("--socket".to_string());
        }
        args.push("--".to_string());
        args.push(self.program.clone());
        args.extend(self.args.iter().cloned());
        args
    }
}

/// Confines this process: Landlock, as a hard requirement at `policy.abi`, then seccomp. Returns
/// what failed, for the helper's message.
#[cfg(target_os = "linux")]
pub fn confine(policy: &Policy) -> Result<(), String> {
    use landlock::{
        path_beneath_rules, Access, AccessFs, AccessNet, CompatLevel, Compatible, Ruleset,
        RulesetAttr, RulesetCreatedAttr, RulesetStatus, Scope, ABI,
    };
    let abi = match policy.abi {
        6 => ABI::V6,
        7 => ABI::V7,
        _ => ABI::V10,
    };
    let fail = |error: &dyn std::fmt::Display| error.to_string();
    let read = AccessFs::ReadFile | AccessFs::ReadDir;
    let exec = read | AccessFs::Execute;
    let device = AccessFs::ReadFile | AccessFs::WriteFile | AccessFs::IoctlDev;
    // A listening program may bind any port, so binding is not handled; a connect is always refused.
    let net = if policy.listen {
        AccessNet::ConnectTcp.into()
    } else {
        AccessNet::from_all(abi)
    };
    // Without a socket grant, the folders it writes do not let it make one (ADR 0040).
    let write = if policy.socket {
        AccessFs::from_all(abi)
    } else {
        AccessFs::from_all(abi) & !AccessFs::MakeSock
    };
    let status = Ruleset::default()
        .set_compatibility(CompatLevel::HardRequirement)
        .handle_access(AccessFs::from_all(abi))
        .and_then(|ruleset| ruleset.handle_access(net))
        .and_then(|ruleset| ruleset.scope(Scope::from_all(abi)))
        .and_then(|ruleset| ruleset.create())
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&policy.exec, exec)))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&policy.read, read)))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&policy.write, write)))
        .and_then(|ruleset| ruleset.add_rules(path_beneath_rules(&policy.devices, device)))
        .and_then(|ruleset| ruleset.restrict_self())
        .map_err(|error| fail(&error))?;
    if status.ruleset != RulesetStatus::FullyEnforced {
        return Err(format!("Landlock is {:?}", status.ruleset));
    }
    sockets().map_err(|error| fail(&error))
}

/// The seccomp filter: a socket of the internet families that is not a stream, a packet socket,
/// and `io_uring_setup` are refused with `EACCES`, since Landlock does not cover them.
#[cfg(target_os = "linux")]
fn sockets() -> Result<(), Box<dyn std::error::Error>> {
    use seccompiler::{
        apply_filter, BpfProgram, SeccompAction, SeccompCmpArgLen as Len, SeccompCmpOp as Op,
        SeccompCondition as Condition, SeccompFilter, SeccompRule,
    };
    use std::collections::BTreeMap;
    let pair = |family: i32, kind: i32| -> Result<SeccompRule, seccompiler::BackendError> {
        SeccompRule::new(vec![
            Condition::new(0, Len::Dword, Op::Eq, family as u64)?,
            Condition::new(1, Len::Dword, Op::MaskedEq(0xf), kind as u64)?,
        ])
    };
    let socket_rules = vec![
        pair(libc::AF_INET, libc::SOCK_DGRAM)?,
        pair(libc::AF_INET, libc::SOCK_RAW)?,
        pair(libc::AF_INET6, libc::SOCK_DGRAM)?,
        pair(libc::AF_INET6, libc::SOCK_RAW)?,
        SeccompRule::new(vec![Condition::new(
            0,
            Len::Dword,
            Op::Eq,
            libc::AF_PACKET as u64,
        )?])?,
    ];
    let mut rules: BTreeMap<i64, Vec<SeccompRule>> = BTreeMap::new();
    rules.insert(libc::SYS_socket, socket_rules);
    rules.insert(libc::SYS_io_uring_setup, vec![]);
    let arch = std::env::consts::ARCH
        .try_into()
        .map_err(|_| io::Error::other("seccomp knows no filter for this architecture"))?;
    let filter = SeccompFilter::new(
        rules,
        SeccompAction::Allow,
        SeccompAction::Errno(libc::EACCES as u32),
        arch,
    )?;
    let program: BpfProgram = filter.try_into()?;
    apply_filter(&program)?;
    Ok(())
}

/// Linux only: elsewhere the helper is never confined, and so runs nothing.
#[cfg(not(target_os = "linux"))]
pub fn confine(_policy: &Policy) -> Result<(), String> {
    Err("the Linux native sandbox is Linux only".to_string())
}

/// Becomes the program, which keeps the confinement. Returns only when it cannot.
pub fn become_program(policy: &Policy) -> io::Error {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        std::process::Command::new(&policy.program)
            .args(&policy.args)
            .exec()
    }
    #[cfg(not(unix))]
    {
        let _ = policy;
        io::Error::from(io::ErrorKind::Unsupported)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(text: &str) -> Vec<String> {
        text.split_whitespace().map(String::from).collect()
    }

    #[test]
    fn a_command_line_is_read_and_written_back_the_same() {
        let args = words("--exec /e --exec /usr --read /etc --write /run --device /dev/null --listen --socket -- /e/serve --port 1");
        let policy = Policy::parse(&args).unwrap();
        assert_eq!(policy.exec, ["/e", "/usr"]);
        assert_eq!(policy.read, ["/etc"]);
        assert_eq!(policy.write, ["/run"]);
        assert_eq!(policy.devices, ["/dev/null"]);
        assert!(policy.listen);
        assert!(policy.socket);
        assert_eq!(policy.abi, LOWEST_ABI);
        assert_eq!(policy.program, "/e/serve");
        assert_eq!(policy.args, ["--port", "1"]);
        assert_eq!(policy.to_args(), args);
    }

    #[test]
    fn a_wrong_command_line_says_what_is_wrong() {
        for bad in [
            "",
            "--exec",
            "--read /x",
            "--surprise -- /p",
            "--require-abi 5 -- /p",
            "--require-abi x -- /p",
            "--",
        ] {
            assert!(Policy::parse(&words(bad)).is_err(), "{bad:?}");
        }
        let higher = Policy::parse(&words("--require-abi 7 -- /p")).unwrap();
        assert_eq!(higher.abi, 7);
        assert_eq!(Policy::parse(&higher.to_args()).unwrap(), higher);
    }
}
