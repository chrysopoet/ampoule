//! Agent `PreToolUse` hook installer and uninstaller.
//!
//! Reads and updates an agent's JSON settings file (preserving all unrelated keys and existing
//! hooks) and initializes a default `.poet-sandbox/hook.toml` configuration file when absent. Both
//! `install` and `uninstall` support `--dry-run` so the caller can inspect the resulting files
//! before writing.

use std::path::{Path, PathBuf};

use serde_json::{json, Map, Value};

use crate::{shell_quote, Error};

/// Default command kinds written when `poet-sandbox-hook install` creates a new config file.
pub const DEFAULT_COMMANDS: &[&str] = &[
    "cargo", "go", "npm", "npx", "pnpm", "yarn", "node", "pytest", "python", "python3", "uv",
    "pip", "make",
];

/// What `poet-sandbox-hook install` needs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallPlan {
    /// Path to the agent settings JSON file to update.
    pub settings_path: PathBuf,
    /// Path to the hook TOML config file.
    pub config_path: PathBuf,
    /// Path to the `poet-sandbox-hook` executable written into the hook command.
    pub exe_path: PathBuf,
    /// Optional downstream hook command passed to `--then`.
    pub then_cmd: Vec<String>,
    /// Command kinds written if `config_path` does not exist yet.
    pub commands: Vec<String>,
}

/// The files `install` or `uninstall` would write (or wrote).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InstallOutcome {
    /// Path to the settings JSON file.
    pub settings_path: PathBuf,
    /// Updated settings JSON content (pretty-printed).
    pub settings_content: String,
    /// Whether the settings JSON changed.
    pub settings_changed: bool,
    /// Path to the config TOML file (when applicable).
    pub config_path: Option<PathBuf>,
    /// New config TOML content when created.
    pub config_content: Option<String>,
    /// Whether the hook command was installed (`true`) or removed (`false`).
    pub installed: bool,
    /// The exact hook command string installed (or `None` on uninstall).
    pub hook_command: Option<String>,
}

/// Builds the exact shell command string invoked by the agent's `PreToolUse` hook.
pub fn build_hook_command(exe: &Path, config: &Path, then_cmd: &[String]) -> String {
    let mut parts = vec![
        shell_quote(&exe.to_string_lossy()),
        "hook".into(),
        "--config".into(),
        shell_quote(&config.to_string_lossy()),
    ];
    if !then_cmd.is_empty() {
        parts.push("--then".into());
        for arg in then_cmd {
            parts.push(shell_quote(arg));
        }
    }
    parts.join(" ")
}

/// Renders a default `.poet-sandbox/hook.toml` config file.
pub fn render_default_config(commands: &[String]) -> String {
    let items: Vec<String> = commands
        .iter()
        .map(|c| format!("  {},", serde_json::to_string(c).unwrap_or_default()))
        .collect();
    format!(
        "# Commands routed into poet-sandbox's isolated Linux VM by poet-sandbox-hook.\n\
         # Compound shell pipelines (&&, |, ;, redirects, cd) are supported automatically.\n\
         # Set `commands = [\"*\"]` to sandbox every Bash command.\n\
         commands = [\n{}\n]\n",
        items.join("\n")
    )
}

/// Plans installing `poet-sandbox-hook` into `existing_settings` (or an empty JSON object if `None`)
/// and creating `config_path` if `existing_config` is `None`.
pub fn plan_install(
    plan: &InstallPlan,
    existing_settings: Option<&str>,
    existing_config: Option<&str>,
) -> Result<InstallOutcome, Error> {
    let mut root = parse_settings_object(&plan.settings_path, existing_settings)?;
    let command = build_hook_command(&plan.exe_path, &plan.config_path, &plan.then_cmd);
    let hooks = ensure_object(&mut root, "hooks", &plan.settings_path)?;
    let pre = ensure_array(hooks, "PreToolUse", &plan.settings_path)?;

    // Replace any existing poet-sandbox-hook or legacy ampoule-hook Bash entry idempotently, keeping other hooks.
    let entry = json!({
        "matcher": "Bash",
        "hooks": [
            {
                "type": "command",
                "command": command,
            }
        ]
    });
    let mut replaced = false;
    for item in pre.iter_mut() {
        if is_hook_entry(item) {
            *item = entry.clone();
            replaced = true;
            break;
        }
    }
    if !replaced {
        pre.push(entry);
    }

    let settings_content = format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(root)).expect("settings is JSON")
    );
    let settings_changed = existing_settings != Some(settings_content.as_str());
    let config_content = if existing_config.is_none() {
        let cmds = if plan.commands.is_empty() {
            DEFAULT_COMMANDS.iter().map(|s| (*s).to_string()).collect()
        } else {
            plan.commands.clone()
        };
        Some(render_default_config(&cmds))
    } else {
        None
    };

    Ok(InstallOutcome {
        settings_path: plan.settings_path.clone(),
        settings_content,
        settings_changed,
        config_path: Some(plan.config_path.clone()),
        config_content,
        installed: true,
        hook_command: Some(command),
    })
}

/// Plans removing any `poet-sandbox-hook` (or legacy `ampoule-hook`) entries from
/// `existing_settings`, leaving all other settings and hooks untouched.
pub fn plan_uninstall(
    settings_path: &Path,
    existing_settings: Option<&str>,
) -> Result<InstallOutcome, Error> {
    let mut root = parse_settings_object(settings_path, existing_settings)?;
    if let Some(Value::Object(hooks)) = root.get_mut("hooks") {
        if let Some(Value::Array(pre)) = hooks.get_mut("PreToolUse") {
            pre.retain(|item| !is_hook_entry(item));
        }
    }
    let settings_content = format!(
        "{}\n",
        serde_json::to_string_pretty(&Value::Object(root)).expect("settings is JSON")
    );
    let settings_changed = existing_settings != Some(settings_content.as_str());
    Ok(InstallOutcome {
        settings_path: settings_path.to_path_buf(),
        settings_content,
        settings_changed,
        config_path: None,
        config_content: None,
        installed: false,
        hook_command: None,
    })
}

fn is_hook_entry(entry: &Value) -> bool {
    let Some(hooks) = entry.get("hooks").and_then(Value::as_array) else {
        return false;
    };
    hooks.iter().any(|h| {
        h.get("command").and_then(Value::as_str).is_some_and(|cmd| {
            (cmd.contains("poet-sandbox-hook") || cmd.contains("ampoule-hook"))
                && cmd.contains(" hook")
        })
    })
}

fn parse_settings_object(path: &Path, existing: Option<&str>) -> Result<Map<String, Value>, Error> {
    let Some(text) = existing else {
        return Ok(Map::new());
    };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    let value: Value = serde_json::from_str(text).map_err(|e| Error::ConfigInvalid {
        path: path.display().to_string(),
        detail: format!("settings file is not valid JSON: {e}"),
    })?;
    match value {
        Value::Object(map) => Ok(map),
        _ => Err(Error::ConfigInvalid {
            path: path.display().to_string(),
            detail: "settings file must be a JSON object".into(),
        }),
    }
}

fn ensure_object<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<&'a mut Map<String, Value>, Error> {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| Value::Object(Map::new()));
    entry.as_object_mut().ok_or_else(|| Error::ConfigInvalid {
        path: path.display().to_string(),
        detail: format!("`{key}` in settings is not a JSON object"),
    })
}

fn ensure_array<'a>(
    map: &'a mut Map<String, Value>,
    key: &str,
    path: &Path,
) -> Result<&'a mut Vec<Value>, Error> {
    let entry = map
        .entry(key.to_string())
        .or_insert_with(|| Value::Array(Vec::new()));
    entry.as_array_mut().ok_or_else(|| Error::ConfigInvalid {
        path: path.display().to_string(),
        detail: format!("`{key}` in settings is not a JSON array"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn install_is_idempotent_and_preserves_other_hooks() {
        let plan = InstallPlan {
            settings_path: PathBuf::from("/p/.agent/settings.local.json"),
            config_path: PathBuf::from("/p/.poet-sandbox/hook.toml"),
            exe_path: PathBuf::from("/usr/local/bin/poet-sandbox-hook"),
            then_cmd: vec!["bash".into(), "other-hook.sh".into()],
            commands: vec![],
        };
        let initial = r#"{"other":true,"hooks":{"PreToolUse":[{"matcher":"Read","hooks":[{"type":"command","command":"audit-read"}]}]}}"#;
        let first = plan_install(&plan, Some(initial), None).unwrap();
        assert!(first.settings_changed);
        assert!(first.config_content.is_some());
        let parsed: Value = serde_json::from_str(&first.settings_content).unwrap();
        assert_eq!(parsed["other"], true);
        let pre = parsed["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre.len(), 2);
        assert_eq!(pre[0]["matcher"], "Read");
        assert_eq!(pre[1]["matcher"], "Bash");
        assert!(pre[1]["hooks"][0]["command"]
            .as_str()
            .unwrap()
            .contains("--then 'bash' 'other-hook.sh'"));

        // Re-running install updates in place without duplicating entries.
        let second = plan_install(
            &plan,
            Some(&first.settings_content),
            Some("commands = []\n"),
        )
        .unwrap();
        assert!(!second.settings_changed);
        assert!(second.config_content.is_none());

        // Uninstall removes only the poet-sandbox-hook entry.
        let removed = plan_uninstall(&plan.settings_path, Some(&first.settings_content)).unwrap();
        assert!(removed.settings_changed);
        let after: Value = serde_json::from_str(&removed.settings_content).unwrap();
        let pre_after = after["hooks"]["PreToolUse"].as_array().unwrap();
        assert_eq!(pre_after.len(), 1);
        assert_eq!(pre_after[0]["matcher"], "Read");
    }

    #[test]
    fn uninstall_also_removes_legacy_ampoule_hook_entries() {
        let settings_path = PathBuf::from("/p/.agent/settings.local.json");
        let legacy = r#"{"hooks":{"PreToolUse":[{"matcher":"Bash","hooks":[{"type":"command","command":"'/usr/local/bin/ampoule-hook' hook --config '/p/.ampoule/hook.toml'"}]}]}}"#;
        let removed = plan_uninstall(&settings_path, Some(legacy)).unwrap();
        assert!(removed.settings_changed);
        let after: Value = serde_json::from_str(&removed.settings_content).unwrap();
        assert!(after["hooks"]["PreToolUse"].as_array().unwrap().is_empty());
    }
}
