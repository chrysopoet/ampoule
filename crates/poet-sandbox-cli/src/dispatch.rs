//! Subcommand dispatch for `poet-sandbox`.

use std::io::{self, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
#[cfg(unix)]
use std::time::Duration;

use crate::cli::{
    Command, KeptCommand, NativeCommand, PolicyCommand, ReceiptCommand, SecretCommand, SeedCommand,
    SessionCommand, ToolchainCommand, VmCommand,
};
use crate::error::CliError;
use crate::{exec, native, output, readiness, receipt, schema};
#[cfg(unix)]
use crate::{kept, secret, seed, toolchain, vm};

/// A flag that Ctrl-C sets, so a wait ends and stops what it waits for.
fn interrupt_flag() -> Arc<AtomicBool> {
    let flag = Arc::new(AtomicBool::new(false));
    let set = flag.clone();
    if let Err(error) = ctrlc::set_handler(move || set.store(true, Ordering::SeqCst)) {
        let _ = writeln!(
            io::stderr(),
            "poet-sandbox: warning: Ctrl-C cannot be handled ({error}); an interrupt may leave the program running"
        );
    }
    flag
}

#[cfg(not(unix))]
fn vm_unsupported() -> CliError {
    CliError::Sandbox(poet_sandbox::Error::SandboxUnsupported {
        reason: "the VM sandbox is Unix only so far (ADR p34v)",
    })
}

pub(crate) fn run(command: Command, as_json: bool) -> Result<output::Answer, CliError> {
    match command {
        Command::Run {
            vm,
            apply,
            keep,
            seeds,
            argv,
        } => {
            #[cfg(unix)]
            {
                vm::quick_run(
                    vm::QuickRunArgs {
                        workspace: vm.workspace,
                        policy: vm.policy,
                        allow_hosts: vm.allow_hosts,
                        secrets: vm.secrets,
                        no_detect: vm.no_detect,
                        timeout: vm.timeout,
                        apply,
                        keep,
                        seeds,
                        argv,
                    },
                    interrupt_flag(),
                    as_json,
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (vm, apply, keep, seeds, argv, as_json);
                Err(vm_unsupported())
            }
        }
        Command::Exec {
            dir,
            allow_hosts,
            no_seed,
            no_condense,
            require_policy,
            data_dir,
            command,
        } => exec::run(
            exec::Args {
                dir,
                allow_hosts,
                no_seed,
                no_condense,
                require_policy,
                data_dir,
                command,
            },
            as_json,
        ),
        Command::Diff {
            id,
            workspace,
            stat,
            paths,
        } => {
            #[cfg(unix)]
            {
                kept::diff(id, workspace, stat, paths)
            }
            #[cfg(not(unix))]
            {
                let _ = (id, workspace, stat, paths);
                Err(vm_unsupported())
            }
        }
        Command::Apply {
            review,
            id,
            workspace,
            paths,
        } => {
            #[cfg(unix)]
            {
                kept::quick_apply(id, workspace, paths, review)
            }
            #[cfg(not(unix))]
            {
                let _ = (review, id, workspace, paths);
                Err(vm_unsupported())
            }
        }
        Command::Discard {
            review,
            id,
            workspace,
            paths,
        } => {
            #[cfg(unix)]
            {
                kept::quick_discard(id, workspace, paths, review)
            }
            #[cfg(not(unix))]
            {
                let _ = (review, id, workspace, paths);
                Err(vm_unsupported())
            }
        }
        Command::Session { command } => {
            #[cfg(unix)]
            {
                match command {
                    SessionCommand::Checkpoint {
                        name,
                        id,
                        workspace,
                    } => kept::session_checkpoint(name, id, workspace),
                    SessionCommand::Checkpoints { id, workspace } => {
                        kept::session_checkpoints(id, workspace)
                    }
                    SessionCommand::Rewind {
                        name,
                        id,
                        workspace,
                    } => kept::session_rewind(name, id, workspace),
                    SessionCommand::Run { id, vm, argv } => {
                        vm::session_run(id, vm.into_vm_args(argv), interrupt_flag(), as_json)
                    }
                }
            }
            #[cfg(not(unix))]
            {
                let _ = (command, as_json);
                Err(vm_unsupported())
            }
        }
        Command::Swarm {
            vm,
            writable,
            inputs,
            inputs_file,
            max_in_flight,
            cooldown,
            argv,
        } => {
            #[cfg(unix)]
            {
                let wave = match (max_in_flight, cooldown) {
                    (None, None) => None,
                    (None, Some(_)) => {
                        return Err(CliError::Usage(
                            "--cooldown requires --max-in-flight".to_string(),
                        ));
                    }
                    (Some(cap), cd) => {
                        let Some(wave) =
                            poet_sandbox::SwarmWave::new(cap, cd.unwrap_or(Duration::ZERO))
                        else {
                            return Err(CliError::Usage(
                                "--max-in-flight must be at least 1".to_string(),
                            ));
                        };
                        Some(wave)
                    }
                };
                vm::swarm_cmd(
                    vm.into_vm_args(argv),
                    writable,
                    inputs,
                    inputs_file,
                    wave,
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (
                    vm,
                    writable,
                    inputs,
                    inputs_file,
                    max_in_flight,
                    cooldown,
                    argv,
                );
                Err(vm_unsupported())
            }
        }
        Command::Fork {
            vm,
            writable,
            priority,
            call,
            actual,
            argv,
        } => {
            #[cfg(unix)]
            {
                let priority = if priority == "utility" {
                    poet_sandbox::ClonePriority::Utility
                } else {
                    poet_sandbox::ClonePriority::Background
                };
                vm::fork_cmd(
                    vm.into_vm_args(argv),
                    writable,
                    call,
                    actual,
                    priority,
                    interrupt_flag(),
                )
            }
            #[cfg(not(unix))]
            {
                let _ = (vm, writable, priority, call, actual, argv);
                Err(vm_unsupported())
            }
        }
        Command::Ready {
            backend,
            dir,
            policy,
        } => readiness::inspect(&backend, &dir, policy.as_deref()),
        Command::Schema => {
            let document = schema::document();
            Ok(output::Answer {
                exit: 0,
                text: output::pretty_json_text(&document),
                report: None,
                json: document,
            })
        }
        Command::Vm { command } => dispatch_vm(command, as_json),
        Command::Native {
            command:
                NativeCommand::Run {
                    folder,
                    files,
                    read_only,
                    listen,
                    socket,
                    gpu,
                    argv,
                },
        } => native::run(
            native::Args {
                folder,
                files,
                read_only,
                listen,
                socket,
                gpu,
                argv,
            },
            interrupt_flag(),
        ),
        Command::Receipt {
            command: ReceiptCommand::Verify { file },
        } => receipt::verify(file),
        Command::Receipt {
            command: ReceiptCommand::Key,
        } => receipt::show_key(),
        Command::Kept { command } => dispatch_kept(command),
        Command::Seed { command } => dispatch_seed(command),
        Command::Policy { command } => {
            #[cfg(unix)]
            {
                match command {
                    PolicyCommand::Init { workspace, init } => vm::policy_init(workspace, init),
                    PolicyCommand::Path { workspace } => vm::policy_path(workspace),
                }
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(vm_unsupported())
            }
        }
        Command::Secret { command } => {
            #[cfg(unix)]
            {
                match command {
                    SecretCommand::Set { name, workspace } => secret::set(name, workspace),
                    SecretCommand::Delete {
                        name,
                        workspace,
                        yes,
                    } => secret::delete(name, workspace, yes),
                }
            }
            #[cfg(not(unix))]
            {
                let _ = command;
                Err(vm_unsupported())
            }
        }
        Command::Toolchain {
            command: ToolchainCommand::Lock { policy, refs },
        } => {
            #[cfg(unix)]
            {
                toolchain::lock(toolchain::LockArgs { policy, refs }, interrupt_flag())
            }
            #[cfg(not(unix))]
            {
                let _ = (policy, refs);
                Err(vm_unsupported())
            }
        }
    }
}

fn dispatch_vm(command: VmCommand, as_json: bool) -> Result<output::Answer, CliError> {
    #[cfg(unix)]
    match command {
        VmCommand::Run {
            workspace,
            init,
            policy,
            timeout,
            apply,
            seeds,
            argv,
        } => vm::run(
            vm::Args {
                workspace,
                init,
                policy,
                timeout,
                apply,
                seeds,
                argv,
            },
            interrupt_flag(),
            as_json,
        ),
        VmCommand::Session {
            workspace,
            init,
            policy,
            allow_hosts,
            auto_detect,
            detect_dirs,
            toolchains,
            apply,
            keep,
            kept,
            seeds,
        } => vm::session(
            vm::SessionArgs {
                workspace,
                init,
                policy,
                allow_hosts,
                auto_detect,
                detect_dirs,
                toolchains,
                apply,
                keep,
                kept,
                seeds,
            },
            interrupt_flag(),
        ),
        VmCommand::Shell {
            workspace,
            init,
            policy,
            apply,
            argv,
        } => vm::shell(
            vm::ShellArgs {
                workspace,
                init,
                policy,
                apply,
                argv,
            },
            interrupt_flag(),
        ),
    }
    #[cfg(not(unix))]
    {
        let _ = (command, as_json);
        Err(vm_unsupported())
    }
}

fn dispatch_kept(command: KeptCommand) -> Result<output::Answer, CliError> {
    #[cfg(unix)]
    {
        kept::run(match command {
            KeptCommand::List => kept::Action::List,
            KeptCommand::Show { id } => kept::Action::Show { id },
            KeptCommand::Apply {
                id,
                paths,
                yes,
                review,
            } => kept::Action::Apply {
                id,
                paths,
                yes,
                review,
            },
            KeptCommand::Discard {
                id,
                paths,
                yes,
                review,
            } => kept::Action::Discard {
                id,
                paths,
                yes,
                review,
            },
            KeptCommand::Delete { id, yes, review } => kept::Action::Delete { id, yes, review },
            KeptCommand::Patch { id, paths, out } => kept::Action::Patch { id, paths, out },
            KeptCommand::Branch { id, name } => kept::Action::Branch { id, name },
        })
    }
    #[cfg(not(unix))]
    {
        let _ = command;
        Err(vm_unsupported())
    }
}

fn dispatch_seed(command: SeedCommand) -> Result<output::Answer, CliError> {
    #[cfg(unix)]
    {
        seed::run(match command {
            SeedCommand::Make {
                kept,
                path,
                only,
                label,
            } => seed::Action::Make {
                kept,
                path,
                only,
                label,
            },
            SeedCommand::List { workspace } => seed::Action::List { workspace },
            SeedCommand::Delete {
                digest,
                workspace,
                yes,
            } => seed::Action::Delete {
                digest,
                workspace,
                yes,
            },
        })
    }
    #[cfg(not(unix))]
    {
        let _ = command;
        Err(vm_unsupported())
    }
}
