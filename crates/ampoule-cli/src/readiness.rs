//! File and platform checks only. Run-time checks still belong to the launcher.
use crate::{error::CliError, output::Answer};
use ampoule_data::{DataError, Locations};
use serde_json::{json, Value};
use std::path::Path;

#[cfg(unix)]
fn packs(path: Option<&Path>) -> (&'static str, Value, bool) {
    let (source, policy) = if let Some(file) = path {
        let Some(policy) = std::fs::read_to_string(file)
            .ok()
            .and_then(|s| ampoule_policy::parse(&s).ok())
        else {
            return ("invalid_or_unreadable", Value::Null, false);
        };
        ("file", policy)
    } else {
        ("default", ampoule_policy::default_file(1))
    };
    match ampoule_vm::Vm::here(Default::default()).and_then(|vm| vm.cached_packs(&policy, path)) {
        Ok((cached, required)) => (
            source,
            json!({"cached":cached,"required":required}),
            cached == required,
        ),
        Err(_) => ("pack_lookup_failed", Value::Null, false),
    }
}

#[cfg(not(unix))]
fn packs(_: Option<&Path>) -> (&'static str, Value, bool) {
    ("unsupported", Value::Null, false)
}

pub fn inspect(backend: &str, dir: &Path, policy: Option<&Path>) -> Result<Answer, CliError> {
    let vm = backend == "vm";
    if !vm && policy.is_some() {
        return Err(CliError::Usage("--policy applies only to vm".into()));
    }
    let exe = std::env::current_exe().map_err(DataError::Io)?;
    let (supported, helper) = if vm {
        (
            cfg!(all(target_os = "macos", target_arch = "aarch64")),
            ampoule_data::belljar_runner_beside(&exe),
        )
    } else if cfg!(target_os = "linux") {
        (true, ampoule_data::confine_beside(&exe))
    } else {
        (cfg!(target_os = "macos"), ampoule_data::cell_beside(&exe))
    };
    #[cfg(unix)]
    let installed = helper.metadata().is_ok_and(|m| {
        use std::os::unix::fs::PermissionsExt;
        m.is_file() && m.permissions().mode() & 0o111 != 0
    });
    #[cfg(not(unix))]
    let installed = helper.is_file();
    let component = helper.file_name().unwrap_or_default().to_string_lossy();
    let directory = dir.is_dir();
    let mut workspace = None;
    let mut default_path = None;
    if vm && directory {
        let locations = Locations::here()?;
        match locations.workspace_of(dir) {
            Ok(found) => {
                let path = locations.policy_location(&found)?;
                if path.try_exists().map_err(DataError::Io)? {
                    default_path = Some(path);
                }
                workspace = Some(found.name.to_string());
            }
            Err(DataError::NoWorkspace { .. }) => {}
            Err(e) => return Err(e.into()),
        }
    }
    let (policy, availability, cached) = if vm {
        packs(policy.or(default_path.as_deref()))
    } else {
        ("unused", Value::Null, true)
    };
    let ready = supported && installed && directory && (!vm || workspace.is_some()) && cached;
    let next = if !supported {
        "Use a supported platform. See ampoule --help"
    } else if !installed {
        "Install the helper beside ampoule using the README install commands"
    } else if !directory {
        "Choose an existing folder with --dir"
    } else if vm && workspace.is_none() {
        "In the project run ampoule policy init --init"
    } else if vm && availability.is_null() {
        "Check the policy and lock files with ampoule schema"
    } else if !cached {
        "A first run can install missing packs. See ampoule vm run --help"
    } else if vm {
        "ampoule vm run --help"
    } else {
        "ampoule native run --help"
    };
    let json = json!({"backend":backend,"supported":supported,"component":component,"installed":installed,"directory":directory,
        "workspace":workspace,"policy":policy,"packs":availability,"ready":ready,"next":next});
    let text=format!("{backend}: ready={ready} supported={supported} {component} installed={installed} directory={directory} workspace={} policy={policy} packs={availability}\n{next}\n",workspace.as_deref().unwrap_or("-"));
    Ok(Answer {
        exit: 0,
        text,
        json,
        report: None,
    })
}
