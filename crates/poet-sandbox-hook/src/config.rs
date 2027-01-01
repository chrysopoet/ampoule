//! Hook configuration file (`.poet-sandbox/hook.toml`) parsing and prefix matching.

use crate::error::Error;

/// Default configuration file path relative to a project root.
pub const CONFIG_FILE: &str = ".poet-sandbox/hook.toml";

/// The owner's hook configuration (`.poet-sandbox/hook.toml`).
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct Config {
    kinds: Vec<Vec<String>>,
    excludes: Vec<Vec<String>>,
    /// When `true`, only repositories whose workspace already has a policy file are claimed.
    /// When `false` (default), uninitialized Git repositories are claimed in offline zero-config
    /// mode.
    pub require_policy: bool,
}

impl Config {
    /// Parses a hook TOML config file.
    ///
    /// Accepted keys:
    /// - `commands`: list of non-empty command prefix strings (or `"*"` to claim all commands)
    /// - `exclude`: optional list of command prefixes never claimed
    /// - `require_policy`: optional boolean (default `false`)
    pub fn parse(path: &str, text: &str) -> Result<Config, Error> {
        let invalid = |detail: String| Error::ConfigInvalid {
            path: path.to_string(),
            detail,
        };
        let table: toml::Table = text
            .parse()
            .map_err(|e: toml::de::Error| invalid(e.message().to_string()))?;
        let mut kinds = Vec::new();
        let mut excludes = Vec::new();
        let mut require_policy = false;
        for (key, value) in &table {
            match key.as_str() {
                "commands" => {
                    kinds = parse_command_list(value, "commands", &invalid)?;
                }
                "exclude" => {
                    excludes = parse_command_list(value, "exclude", &invalid)?;
                }
                "require_policy" => {
                    require_policy = value
                        .as_bool()
                        .ok_or_else(|| invalid("`require_policy` must be a boolean".into()))?;
                }
                other => {
                    return Err(invalid(format!(
                        "unknown key `{other}`; accepted keys are `commands`, `exclude` and `require_policy`"
                    )));
                }
            }
        }
        Ok(Config {
            kinds,
            excludes,
            require_policy,
        })
    }

    /// Whether `commands` includes the `"*"` wildcard.
    pub fn matches_any(&self) -> bool {
        self.kinds.iter().any(|k| k.len() == 1 && k[0] == "*")
    }

    /// Longest configured command kind matching `words`.
    pub fn kind_of(&self, words: &[&str]) -> Option<String> {
        longest_prefix(&self.kinds, words)
    }

    /// Longest configured exclude prefix matching `words`.
    pub fn excluded_of(&self, words: &[&str]) -> Option<String> {
        longest_prefix(&self.excludes, words)
    }
}

fn parse_command_list(
    value: &toml::Value,
    key: &str,
    invalid: &impl Fn(String) -> Error,
) -> Result<Vec<Vec<String>>, Error> {
    let list = value
        .as_array()
        .ok_or_else(|| invalid(format!("`{key}` is not a list of strings")))?;
    let mut out = Vec::with_capacity(list.len());
    for item in list {
        let text = item
            .as_str()
            .ok_or_else(|| invalid(format!("`{key}` is not a list of strings")))?;
        let words: Vec<String> = text.split_whitespace().map(str::to_string).collect();
        if words.is_empty() {
            return Err(invalid(format!("an entry of `{key}` is empty")));
        }
        out.push(words);
    }
    Ok(out)
}

fn longest_prefix(prefixes: &[Vec<String>], words: &[&str]) -> Option<String> {
    let first_base = words.first().map(|w| w.rsplit('/').next().unwrap_or(w));
    prefixes
        .iter()
        .filter(|kind| {
            if kind.len() == 1 && kind[0] == "*" {
                return false;
            }
            if kind.len() > words.len() {
                return false;
            }
            kind.iter().enumerate().all(|(idx, k)| {
                if idx == 0 {
                    words[0] == k || first_base == Some(k.as_str())
                } else {
                    words[idx] == k
                }
            })
        })
        .max_by_key(|kind| kind.len())
        .map(|kind| kind.join(" "))
}
