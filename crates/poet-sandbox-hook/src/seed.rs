//! Multi-language automatic read-only build seeds for Rust, Go, Node and Python.
//!
//! Each sandbox run starts from a fresh copy of the repository, so without seeds every run would
//! re-download and re-compile dependencies from scratch. For each language invoked by a command
//! (including compound shell commands that invoke several toolchains), this module plans a
//! deterministic, read-only seed keyed by the project's lockfile, manifests, toolchain pin files
//! and `policy.lock`:
//!
//! - **Rust (`Cargo.lock`)**: fills a skeleton with empty `.rs` stubs (zero project code or
//!   `build.rs` executed), populates `CARGO_HOME` (`.poet-sandbox-seed/cargo`) and external compiled
//!   crate units in `target/debug/build/<crate>`. Warm runs export `CARGO_HOME` and
//!   `CARGO_NET_OFFLINE=true` for zero network traffic.
//! - **Go (`go.mod` + `go.sum`)**: copies only module/workspace manifests (zero `.go` files),
//!   runs `go mod download -mod=readonly` into `.poet-sandbox-seed/go`. Warm runs export `GOMODCACHE`,
//!   `GOCACHE`, `GOPATH` and `GOPROXY=off`.
//! - **Node (`package.json` + lockfile)**: copies only `package.json` and the lockfile (zero
//!   project JS/TS), installs dependencies with `--ignore-scripts` into `.poet-sandbox-seed/npm` and
//!   `node_modules`. Warm runs export `npm_config_cache`, `npm_config_offline=true` and
//!   `npm_config_update_notifier=false`.
//! - **Python (`uv.lock` / `requirements.txt` / `pyproject.toml`)**: copies only dependency
//!   manifests (zero `.py` or `setup.py` files), builds a wheelhouse and venv under
//!   `.poet-sandbox-seed/python` using binary wheels (`--only-binary=:all:`). Warm runs export
//!   `VIRTUAL_ENV`, prepend the venv `bin` to `PATH`, and set `PIP_NO_INDEX=1` / `UV_OFFLINE=1`.
//!
//! Seeds are read-only images mounted under a per-run copy-on-write overlay, so a run can never
//! poison a seed for a later run, and poet-sandbox excludes seed mount paths from the reviewed changeset
//! and patch.

use std::collections::BTreeSet;
use std::path::Path;

use crate::shell::{parse_segments, shell_quote};

/// A toolchain ecosystem that supports automatic read-only build seeds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Language {
    /// Rust / Cargo (`Cargo.lock`).
    Rust,
    /// Go (`go.mod` + `go.sum`).
    Go,
    /// Node.js (`package.json` + `package-lock.json` / `npm-shrinkwrap.json` / `pnpm-lock.yaml` / `yarn.lock`).
    Node,
    /// Python (`uv.lock`, `requirements.txt`, `requirements-dev.txt`, `pyproject.toml`).
    Python,
}

impl Language {
    /// Stable lowercase identifier for labels, reports and schemas.
    pub fn name(self) -> &'static str {
        match self {
            Language::Rust => "rust",
            Language::Go => "go",
            Language::Node => "node",
            Language::Python => "python",
        }
    }

    /// Recipe version for this language. Changing the fill script or layout bumps this so stale
    /// seeds are never reused.
    pub fn recipe(self) -> &'static str {
        match self {
            Language::Rust => "rust-seed-2",
            Language::Go => "go-seed-2",
            Language::Node => "node-seed-2",
            Language::Python => "python-seed-1",
        }
    }

    /// Official read-only package registry hosts granted ONLY during isolated manifest-only
    /// zero-config seed fill sessions (never granted to the user's command session).
    pub fn registry_hosts(self) -> &'static [&'static str] {
        match self {
            Language::Rust => &["index.crates.io", "static.crates.io"],
            Language::Go => &[
                "proxy.golang.org",
                "sum.golang.org",
                "storage.googleapis.com",
            ],
            Language::Node => &["registry.npmjs.org"],
            Language::Python => &["pypi.org", "files.pythonhosted.org"],
        }
    }
}

/// Guest path where Cargo's fetched crate cache is seeded.
pub const RUST_CARGO_HOME_PATH: &str = ".poet-sandbox-seed/cargo";
/// Guest path where Cargo's compiled external crate units are seeded.
pub const RUST_TARGET_PATH: &str = "target";
/// Guest path where Go's module and build caches are seeded.
pub const GO_SEED_PATH: &str = ".poet-sandbox-seed/go";
/// Guest path where npm's package cache is seeded.
pub const NODE_CACHE_PATH: &str = ".poet-sandbox-seed/npm";
/// Guest path where Node's `node_modules` is seeded.
pub const NODE_MODULES_PATH: &str = "node_modules";
/// Guest path where Python's wheelhouse, uv cache and venv are seeded.
pub const PYTHON_SEED_PATH: &str = ".poet-sandbox-seed/python";

/// One seed image produced by a language's fill session and mounted into warm runs.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedArtifact {
    /// Relative path inside `/work` where the seed is extracted and mounted.
    pub path: String,
    /// Subpaths to keep inside `path` (`--only`); empty keeps the entire directory.
    pub only: Vec<String>,
    /// Deterministic seed label stored in poet-sandbox's seed store.
    pub label: String,
    /// Prefix shared by all versions of this artifact for this repository, used to prune old seeds.
    pub label_prefix: String,
}

/// A complete seed plan for one language in one repository.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SeedPlan {
    /// The language this plan seeds.
    pub language: Language,
    /// Deterministic 128-bit hex key for this lock + manifest + toolchain state.
    pub key: String,
    /// Failure marker filename stem (`<language>-<repo>-<key>`).
    pub mark_key: String,
    /// Guest shell script executed during a cold fill session.
    pub fill_script: String,
    /// Hosts granted ONLY during isolated manifest-only zero-config seed fill sessions
    /// (official registries plus any pinned `git+https://` hosts from `Cargo.lock`).
    pub fill_hosts: Vec<String>,
    /// Seed images created from the fill session and mounted on warm runs.
    pub artifacts: Vec<SeedArtifact>,
    /// Environment variables exported with `${VAR:-default}` on warm runs.
    pub env_defaults: Vec<(String, String)>,
    /// Directories prepended to `PATH` on warm runs.
    pub prepend_paths: Vec<String>,
}

/// POSIX shell snippet capping `CARGO_BUILD_JOBS` from `/proc/meminfo` (1 job per 768 MiB,
/// minimum 1) when unset so multi-vCPU guests with modest memory do not trigger Linux OOM kills.
pub const RUST_JOBS_GUARD: &str = "if [ -z \"${CARGO_BUILD_JOBS:-}\" ] && [ -r /proc/meminfo ]; then while read -r _k _v _; do if [ \"$_k\" = \"MemTotal:\" ]; then case $_v in ''|*[!0-9]*) ;; *) _j=$((_v / 786432)); [ \"$_j\" -lt 1 ] && _j=1; export CARGO_BUILD_JOBS=\"$_j\" ;; esac; break; fi; done </proc/meminfo; fi";

/// The guest fill script for Rust (`Cargo.lock`).
///
/// Copies only manifests, `Cargo.lock` and toolchain files into a skeleton outside `/work`,
/// replaces every `.rs` file with an empty stub so zero project code or `build.rs` executes,
/// fetches all locked crates into `/work/.poet-sandbox-seed/cargo`, and builds external dependencies
/// into `/work/target`.
pub const RUST_FILL_SCRIPT: &str = r#"set -u
skel=/tmp/poet-sandbox-seed-rust
rm -rf "$skel" && mkdir -p "$skel" || exit 1
cd /work || exit 1
find . \( -name target -o -name '.?*' \) -prune -o -type f \( -name Cargo.toml -o -name Cargo.lock -o -name rust-toolchain -o -name rust-toolchain.toml -o -name '*.rs' \) -exec sh -c '
skel=$1; shift
for f do
  mkdir -p "$skel/${f%/*}" || exit 1
  case $f in
  *.rs) printf "fn main() {\n}\n" >"$skel/$f" ;;
  *) cp "$f" "$skel/$f" ;;
  esac || exit 1
done' sh "$skel" {} + || exit 1
cd "$skel" || exit 1
mkdir -p /work/.poet-sandbox-seed/cargo /work/target || exit 1
export CARGO_HOME=/work/.poet-sandbox-seed/cargo
export CARGO_TARGET_DIR=/work/target
if [ -z "${CARGO_BUILD_JOBS:-}" ] && [ -r /proc/meminfo ]; then
  while read -r _k _v _; do
    if [ "$_k" = "MemTotal:" ]; then
      case $_v in ''|*[!0-9]*) ;; *)
        _j=$((_v / 786432))
        [ "$_j" -lt 1 ] && _j=1
        export CARGO_BUILD_JOBS="$_j"
        ;;
      esac
      break
    fi
  done </proc/meminfo
fi
cargo fetch --locked --quiet || exit 1
cargo build --tests --locked --keep-going --quiet
cargo build --locked --keep-going --quiet
cargo check --all-targets --locked --keep-going --quiet
exit 0
"#;

/// The guest fill script for Go (`go.mod` + `go.sum`).
///
/// Copies only `go.mod`, `go.sum`, `go.work` and `go.work.sum` into a skeleton outside `/work`
/// (never copying `.go` sources), downloads locked modules into `/work/.poet-sandbox-seed/go/pkg/mod`,
/// and verifies checksums with `go mod verify`.
pub const GO_FILL_SCRIPT: &str = r#"set -u
skel=/tmp/poet-sandbox-seed-go
rm -rf "$skel" && mkdir -p "$skel" || exit 1
cd /work || exit 1
find . \( -name vendor -o -name '.?*' \) -prune -o -type f \( -name go.mod -o -name go.sum -o -name go.work -o -name go.work.sum \) -exec sh -c '
skel=$1; shift
for f do
  mkdir -p "$skel/${f%/*}" || exit 1
  cp "$f" "$skel/$f" || exit 1
done' sh "$skel" {} + || exit 1
cd "$skel" || exit 1
mkdir -p /work/.poet-sandbox-seed/go/pkg/mod /work/.poet-sandbox-seed/go/cache || exit 1
export GOPATH=/work/.poet-sandbox-seed/go
export GOMODCACHE=/work/.poet-sandbox-seed/go/pkg/mod
export GOCACHE=/work/.poet-sandbox-seed/go/cache
go mod download || exit 1
go mod verify || exit 1
exit 0
"#;

/// The guest fill script for Node (`package-lock.json` / `npm-shrinkwrap.json`).
///
/// Copies only `package.json` and the lockfile into a skeleton outside `/work` (never copying
/// project JS/TS sources) and installs with `--ignore-scripts` so no untrusted lifecycle script
/// runs during seed creation.
pub const NODE_NPM_FILL_SCRIPT: &str = r#"set -u
skel=/tmp/poet-sandbox-seed-node
rm -rf "$skel" && mkdir -p "$skel" || exit 1
cd /work || exit 1
find . \( -name node_modules -o -name '.?*' \) -prune -o -type f \( -name package.json -o -name package-lock.json -o -name npm-shrinkwrap.json \) -exec sh -c '
skel=$1; shift
for f do
  mkdir -p "$skel/${f%/*}" || exit 1
  cp "$f" "$skel/$f" || exit 1
done' sh "$skel" {} + || exit 1
cd "$skel" || exit 1
mkdir -p /work/.poet-sandbox-seed/npm || exit 1
export npm_config_cache=/work/.poet-sandbox-seed/npm
export npm_config_update_notifier=false
npm ci --ignore-scripts --no-audit --no-fund || exit 1
if [ -d "$skel/node_modules" ]; then
  rm -rf /work/node_modules && mv "$skel/node_modules" /work/node_modules || exit 1
else
  mkdir -p /work/node_modules || exit 1
fi
exit 0
"#;

/// The guest fill script for Node with `pnpm-lock.yaml` (`--frozen-lockfile --ignore-scripts`).
pub const NODE_PNPM_FILL_SCRIPT: &str = r#"set -u
skel=/tmp/poet-sandbox-seed-node
rm -rf "$skel" && mkdir -p "$skel" || exit 1
cd /work || exit 1
find . \( -name node_modules -o -name '.?*' \) -prune -o -type f \( -name package.json -o -name pnpm-lock.yaml -o -name pnpm-workspace.yaml \) -exec sh -c '
skel=$1; shift
for f do
  mkdir -p "$skel/${f%/*}" || exit 1
  cp "$f" "$skel/$f" || exit 1
done' sh "$skel" {} + || exit 1
cd "$skel" || exit 1
mkdir -p /work/.poet-sandbox-seed/npm || exit 1
export npm_config_cache=/work/.poet-sandbox-seed/npm
export PNPM_HOME=/work/.poet-sandbox-seed/npm/pnpm
export npm_config_store_dir=/work/.poet-sandbox-seed/npm/store
pnpm install --frozen-lockfile --ignore-scripts || exit 1
if [ -d "$skel/node_modules" ]; then
  rm -rf /work/node_modules && mv "$skel/node_modules" /work/node_modules || exit 1
else
  mkdir -p /work/node_modules || exit 1
fi
exit 0
"#;

/// The guest fill script for Node with `yarn.lock` (`--frozen-lockfile --ignore-scripts`).
pub const NODE_YARN_FILL_SCRIPT: &str = r#"set -u
skel=/tmp/poet-sandbox-seed-node
rm -rf "$skel" && mkdir -p "$skel" || exit 1
cd /work || exit 1
find . \( -name node_modules -o -name '.?*' \) -prune -o -type f \( -name package.json -o -name yarn.lock \) -exec sh -c '
skel=$1; shift
for f do
  mkdir -p "$skel/${f%/*}" || exit 1
  cp "$f" "$skel/$f" || exit 1
done' sh "$skel" {} + || exit 1
cd "$skel" || exit 1
mkdir -p /work/.poet-sandbox-seed/npm || exit 1
export YARN_CACHE_FOLDER=/work/.poet-sandbox-seed/npm/yarn
yarn install --frozen-lockfile --ignore-scripts || exit 1
if [ -d "$skel/node_modules" ]; then
  rm -rf /work/node_modules && mv "$skel/node_modules" /work/node_modules || exit 1
else
  mkdir -p /work/node_modules || exit 1
fi
exit 0
"#;

/// The guest fill script for Python (`uv.lock`, `requirements.txt`, `requirements-dev.txt`,
/// `pyproject.toml`).
///
/// Copies only dependency manifests into a skeleton outside `/work` (zero `.py` files, zero
/// `setup.py`) and installs binary wheels only (`--only-binary=:all:`) into
/// `/work/.poet-sandbox-seed/python/wheels` and `/work/.poet-sandbox-seed/python/venv`.
pub const PYTHON_FILL_SCRIPT: &str = r#"set -u
skel=/tmp/poet-sandbox-seed-python
rm -rf "$skel" && mkdir -p "$skel" || exit 1
cd /work || exit 1
for f in uv.lock requirements.txt requirements-dev.txt pyproject.toml .python-version; do
  if [ -f "$f" ]; then
    cp "$f" "$skel/$f" || exit 1
  fi
done
cd "$skel" || exit 1
mkdir -p /work/.poet-sandbox-seed/python/wheels /work/.poet-sandbox-seed/python/uv-cache || exit 1
if [ -f uv.lock ] && command -v uv >/dev/null 2>&1; then
  export UV_CACHE_DIR=/work/.poet-sandbox-seed/python/uv-cache
  export UV_PROJECT_ENVIRONMENT=/work/.poet-sandbox-seed/python/venv
  uv sync --frozen --no-install-project --no-build-isolation --only-binary :all: || exit 1
  exit 0
fi
python3 -m venv /work/.poet-sandbox-seed/python/venv || exit 1
req_args=""
if [ -f requirements.txt ]; then
  req_args="$req_args -r requirements.txt"
fi
if [ -f requirements-dev.txt ]; then
  req_args="$req_args -r requirements-dev.txt"
fi
if [ -z "$req_args" ] && [ -f pyproject.toml ]; then
  python3 -c '
import tomllib
with open("pyproject.toml", "rb") as f:
    data = tomllib.load(f)
proj = data.get("project", {})
deps = list(proj.get("dependencies", []))
for group in proj.get("optional-dependencies", {}).values():
    deps.extend(group)
with open("extracted-requirements.txt", "w", encoding="utf-8") as out:
    for dep in deps:
        out.write(dep + "\n")
' || exit 1
  if [ -s extracted-requirements.txt ]; then
    req_args="-r extracted-requirements.txt"
  fi
fi
if [ -z "$req_args" ]; then
  exit 0
fi
# shellcheck disable=SC2086
/work/.poet-sandbox-seed/python/venv/bin/pip download --only-binary=:all: --dest /work/.poet-sandbox-seed/python/wheels $req_args || exit 1
# shellcheck disable=SC2086
/work/.poet-sandbox-seed/python/venv/bin/pip install --no-index --only-binary=:all: --find-links /work/.poet-sandbox-seed/python/wheels $req_args || exit 1
exit 0
"#;

/// Detects every seedable language invoked by `command` (including compound pipelines like
/// `cd sub && cargo test && pytest -q`). Returned in deterministic order without duplicates.
pub fn languages_for_command(command: &str) -> Vec<Language> {
    let Ok(segments) = parse_segments(command) else {
        return Vec::new();
    };
    let mut found = BTreeSet::new();
    for segment in &segments {
        let words = segment.effective_words();
        let Some(first) = words.first().copied() else {
            continue;
        };
        let base = first.rsplit('/').next().unwrap_or(first);
        if let Some(lang) = language_of_program(base) {
            found.insert(lang);
        }
    }
    found.into_iter().collect()
}

fn language_of_program(program: &str) -> Option<Language> {
    match program {
        "cargo" => Some(Language::Rust),
        "go" => Some(Language::Go),
        "npm" | "npx" | "node" | "pnpm" | "yarn" | "vitest" | "jest" | "tsc" | "tsx" | "eslint" => {
            Some(Language::Node)
        }
        "python" | "python3" | "pytest" | "pip" | "pip3" | "uv" | "mypy" | "ruff" | "flake8"
        | "tox" => Some(Language::Python),
        _ => None,
    }
}

/// Whether `command` invokes `cargo` (kept for compatibility with single-language callers).
pub fn is_cargo(command: &str) -> bool {
    languages_for_command(command).contains(&Language::Rust)
}

/// The files among `files` (relative paths with `/`) whose contents belong in the Rust seed key.
pub fn rust_key_files(files: &[String]) -> Vec<String> {
    filter_key_files(
        files,
        &["Cargo.toml", "rust-toolchain", "rust-toolchain.toml"],
        &["target"],
    )
}

/// The files among `files` whose contents belong in the Go seed key.
pub fn go_key_files(files: &[String]) -> Vec<String> {
    filter_key_files(
        files,
        &["go.mod", "go.sum", "go.work", "go.work.sum"],
        &["vendor"],
    )
}

/// The files among `files` whose contents belong in the Node seed key.
pub fn node_key_files(files: &[String]) -> Vec<String> {
    filter_key_files(
        files,
        &[
            "package.json",
            "package-lock.json",
            "npm-shrinkwrap.json",
            "pnpm-lock.yaml",
            "pnpm-workspace.yaml",
            "yarn.lock",
            ".nvmrc",
            ".node-version",
        ],
        &["node_modules"],
    )
}

/// The files among `files` whose contents belong in the Python seed key.
pub fn python_key_files(files: &[String]) -> Vec<String> {
    filter_key_files(
        files,
        &[
            "uv.lock",
            "requirements.txt",
            "requirements-dev.txt",
            "pyproject.toml",
            ".python-version",
        ],
        &[".venv", "venv", "__pycache__"],
    )
}

fn filter_key_files(files: &[String], names: &[&str], pruned_dirs: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = files
        .iter()
        .filter(|path| {
            let parts: Vec<&str> = path.split('/').collect();
            let Some((&name, parents)) = parts.split_last() else {
                return false;
            };
            if !names.contains(&name) {
                return false;
            }
            parents
                .iter()
                .all(|dir| !dir.is_empty() && !pruned_dirs.contains(dir) && !dir.starts_with('.'))
        })
        .cloned()
        .collect();
    out.sort();
    out.dedup();
    out
}

/// Whether `repo_files` already exposes any file under `prefix` (for example tracked `target/` or
/// `node_modules/`), in which case poet-sandbox would refuse a seed mount at `prefix` (`seed_path_shown`).
pub fn path_is_shown(repo_files: &[String], prefix: &str) -> bool {
    let slash = format!("{prefix}/");
    repo_files
        .iter()
        .any(|p| p == prefix || p.starts_with(&slash))
}

/// Deterministic 128-bit FNV-1a key for a language's seed inputs.
pub fn key(
    language: Language,
    lock: &[u8],
    files: &[(String, Vec<u8>)],
    policy_lock: Option<&[u8]>,
) -> String {
    let mut hash = Fnv128::new();
    hash.part(language.recipe().as_bytes());
    hash.part(lock);
    for (path, bytes) in files {
        hash.part(path.as_bytes());
        hash.part(bytes);
    }
    match policy_lock {
        Some(bytes) => {
            hash.part(b"policy.lock");
            hash.part(bytes);
        }
        None => hash.part(b"no policy.lock"),
    }
    format!("{:032x}", hash.finish())
}

/// Repository-scoped hash prefix for seed labels of `(language, kind)`.
pub fn label_prefix(root: &Path, language: Language, role: &str) -> String {
    let mut hash = Fnv128::new();
    hash.part(root.to_string_lossy().as_bytes());
    format!("{}-{role}-{:016x}-", language.name(), hash.finish() as u64)
}

/// Failure-marker stem scoped to a plan plus the active `policy.toml` bytes and inline
/// `--allow-host` overrides so editing the policy or allowing a host retries a previously failed
/// fill automatically without invalidating already-built seeds.
pub fn failure_mark_key(
    plan: &SeedPlan,
    policy_bytes: Option<&[u8]>,
    allow_hosts: &[String],
) -> String {
    if policy_bytes.is_none() && allow_hosts.is_empty() {
        return plan.mark_key.clone();
    }
    let mut hash = Fnv128::new();
    hash.part(plan.mark_key.as_bytes());
    match policy_bytes {
        Some(bytes) => {
            hash.part(b"policy.toml");
            hash.part(bytes);
        }
        None => hash.part(b"no policy.toml"),
    }
    let mut hosts: Vec<&str> = allow_hosts.iter().map(String::as_str).collect();
    hosts.sort_unstable();
    hosts.dedup();
    for host in hosts {
        hash.part(b"allow-host");
        hash.part(host.as_bytes());
    }
    format!("{}-{:016x}", plan.mark_key, hash.finish() as u64)
}

/// Full deterministic seed label for `(root, language, role, key)`.
pub fn label(root: &Path, language: Language, role: &str, key: &str) -> String {
    format!("{}{key}", label_prefix(root, language, role))
}

/// Plans the seed for `language` in `root` using `read` to fetch lock/manifest bytes.
/// Returns `Ok(None)` when the repository has no qualifying lockfile for that language.
pub fn plan_for_language<E>(
    language: Language,
    root: &Path,
    repo_files: &[String],
    policy_lock: Option<&[u8]>,
    mut read: impl FnMut(&Path) -> Result<Option<Vec<u8>>, E>,
) -> Result<Option<SeedPlan>, E> {
    match language {
        Language::Rust => plan_rust(root, repo_files, policy_lock, &mut read),
        Language::Go => plan_go(root, repo_files, policy_lock, &mut read),
        Language::Node => plan_node(root, repo_files, policy_lock, &mut read),
        Language::Python => plan_python(root, repo_files, policy_lock, &mut read),
    }
}

fn read_key_files<E>(
    root: &Path,
    paths: &[String],
    read: &mut impl FnMut(&Path) -> Result<Option<Vec<u8>>, E>,
) -> Result<Vec<(String, Vec<u8>)>, E> {
    let mut out = Vec::new();
    for path in paths {
        if let Some(bytes) = read(&root.join(path))? {
            out.push((path.clone(), bytes));
        }
    }
    Ok(out)
}

fn default_fill_hosts(language: Language) -> Vec<String> {
    language
        .registry_hosts()
        .iter()
        .map(|h| (*h).to_string())
        .collect()
}

fn plan_rust<E>(
    root: &Path,
    repo_files: &[String],
    policy_lock: Option<&[u8]>,
    read: &mut impl FnMut(&Path) -> Result<Option<Vec<u8>>, E>,
) -> Result<Option<SeedPlan>, E> {
    let Some(lock) = read(&root.join("Cargo.lock"))? else {
        return Ok(None);
    };
    let Ok(lock_str) = std::str::from_utf8(&lock) else {
        return Ok(None);
    };
    let packages = match cargo_packages(lock_str) {
        Some(p) if !p.is_empty() => p,
        _ => return Ok(None),
    };
    let mut fill_hosts = default_fill_hosts(Language::Rust);
    for host in cargo_git_hosts(lock_str) {
        if !fill_hosts.contains(&host) {
            fill_hosts.push(host);
        }
    }
    let files = read_key_files(root, &rust_key_files(repo_files), read)?;
    let k = key(Language::Rust, &lock, &files, policy_lock);
    let pkg_prefix = label_prefix(root, Language::Rust, "pkg");
    let build_prefix = label_prefix(root, Language::Rust, "build");
    let mut artifacts = vec![SeedArtifact {
        path: RUST_CARGO_HOME_PATH.into(),
        only: Vec::new(),
        label: format!("{pkg_prefix}{k}"),
        label_prefix: pkg_prefix,
    }];
    if !path_is_shown(repo_files, RUST_TARGET_PATH) {
        artifacts.push(SeedArtifact {
            path: RUST_TARGET_PATH.into(),
            only: cargo_seed_parts(&packages),
            label: format!("{build_prefix}{k}"),
            label_prefix: build_prefix,
        });
    }
    Ok(Some(SeedPlan {
        language: Language::Rust,
        mark_key: label(root, Language::Rust, "fill", &k),
        key: k,
        fill_script: RUST_FILL_SCRIPT.into(),
        fill_hosts,
        artifacts,
        env_defaults: vec![
            ("CARGO_HOME".into(), format!("/work/{RUST_CARGO_HOME_PATH}")),
            ("CARGO_NET_OFFLINE".into(), "true".into()),
        ],
        prepend_paths: Vec::new(),
    }))
}

fn plan_go<E>(
    root: &Path,
    repo_files: &[String],
    policy_lock: Option<&[u8]>,
    read: &mut impl FnMut(&Path) -> Result<Option<Vec<u8>>, E>,
) -> Result<Option<SeedPlan>, E> {
    let Some(go_mod) = read(&root.join("go.mod"))? else {
        return Ok(None);
    };
    let Some(go_sum) = read(&root.join("go.sum"))? else {
        return Ok(None);
    };
    if go_mod.is_empty() || go_sum.is_empty() {
        return Ok(None);
    }
    let files = read_key_files(root, &go_key_files(repo_files), read)?;
    let k = key(Language::Go, &go_sum, &files, policy_lock);
    let prefix = label_prefix(root, Language::Go, "mod");
    Ok(Some(SeedPlan {
        language: Language::Go,
        mark_key: label(root, Language::Go, "fill", &k),
        key: k.clone(),
        fill_script: GO_FILL_SCRIPT.into(),
        fill_hosts: default_fill_hosts(Language::Go),
        artifacts: vec![SeedArtifact {
            path: GO_SEED_PATH.into(),
            only: Vec::new(),
            label: format!("{prefix}{k}"),
            label_prefix: prefix,
        }],
        env_defaults: vec![
            ("GOPATH".into(), format!("/work/{GO_SEED_PATH}")),
            ("GOMODCACHE".into(), format!("/work/{GO_SEED_PATH}/pkg/mod")),
            ("GOCACHE".into(), format!("/work/{GO_SEED_PATH}/cache")),
            ("GOPROXY".into(), "off".into()),
            ("GOSUMDB".into(), "off".into()),
        ],
        prepend_paths: Vec::new(),
    }))
}

fn plan_node<E>(
    root: &Path,
    repo_files: &[String],
    policy_lock: Option<&[u8]>,
    read: &mut impl FnMut(&Path) -> Result<Option<Vec<u8>>, E>,
) -> Result<Option<SeedPlan>, E> {
    if read(&root.join("package.json"))?.is_none() {
        return Ok(None);
    }
    let lock_candidates: &[(&str, &str)] = &[
        ("package-lock.json", NODE_NPM_FILL_SCRIPT),
        ("npm-shrinkwrap.json", NODE_NPM_FILL_SCRIPT),
        ("pnpm-lock.yaml", NODE_PNPM_FILL_SCRIPT),
        ("yarn.lock", NODE_YARN_FILL_SCRIPT),
    ];
    let mut chosen = None;
    for &(file, script) in lock_candidates {
        if let Some(bytes) = read(&root.join(file))? {
            if !bytes.is_empty() {
                chosen = Some((file, bytes, script));
                break;
            }
        }
    }
    let Some((_, lock, script)) = chosen else {
        return Ok(None);
    };
    let files = read_key_files(root, &node_key_files(repo_files), read)?;
    let k = key(Language::Node, &lock, &files, policy_lock);
    let cache_prefix = label_prefix(root, Language::Node, "cache");
    let mods_prefix = label_prefix(root, Language::Node, "modules");
    let mut artifacts = vec![SeedArtifact {
        path: NODE_CACHE_PATH.into(),
        only: Vec::new(),
        label: format!("{cache_prefix}{k}"),
        label_prefix: cache_prefix,
    }];
    if !path_is_shown(repo_files, NODE_MODULES_PATH) {
        artifacts.push(SeedArtifact {
            path: NODE_MODULES_PATH.into(),
            only: Vec::new(),
            label: format!("{mods_prefix}{k}"),
            label_prefix: mods_prefix,
        });
    }
    Ok(Some(SeedPlan {
        language: Language::Node,
        mark_key: label(root, Language::Node, "fill", &k),
        key: k,
        fill_script: script.into(),
        fill_hosts: default_fill_hosts(Language::Node),
        artifacts,
        env_defaults: vec![
            (
                "npm_config_cache".into(),
                format!("/work/{NODE_CACHE_PATH}"),
            ),
            ("npm_config_offline".into(), "true".into()),
            ("npm_config_update_notifier".into(), "false".into()),
        ],
        prepend_paths: Vec::new(),
    }))
}

fn plan_python<E>(
    root: &Path,
    repo_files: &[String],
    policy_lock: Option<&[u8]>,
    read: &mut impl FnMut(&Path) -> Result<Option<Vec<u8>>, E>,
) -> Result<Option<SeedPlan>, E> {
    let lock_candidates = [
        "uv.lock",
        "requirements.txt",
        "requirements-dev.txt",
        "pyproject.toml",
    ];
    let mut primary = None;
    for file in lock_candidates {
        if let Some(bytes) = read(&root.join(file))? {
            if !bytes.is_empty() {
                primary = Some(bytes);
                break;
            }
        }
    }
    let Some(lock) = primary else {
        return Ok(None);
    };
    let files = read_key_files(root, &python_key_files(repo_files), read)?;
    let k = key(Language::Python, &lock, &files, policy_lock);
    let prefix = label_prefix(root, Language::Python, "env");
    Ok(Some(SeedPlan {
        language: Language::Python,
        mark_key: label(root, Language::Python, "fill", &k),
        key: k.clone(),
        fill_script: PYTHON_FILL_SCRIPT.into(),
        fill_hosts: default_fill_hosts(Language::Python),
        artifacts: vec![SeedArtifact {
            path: PYTHON_SEED_PATH.into(),
            only: Vec::new(),
            label: format!("{prefix}{k}"),
            label_prefix: prefix,
        }],
        env_defaults: vec![
            (
                "VIRTUAL_ENV".into(),
                format!("/work/{PYTHON_SEED_PATH}/venv"),
            ),
            ("PIP_NO_INDEX".into(), "1".into()),
            (
                "PIP_FIND_LINKS".into(),
                format!("/work/{PYTHON_SEED_PATH}/wheels"),
            ),
            ("UV_OFFLINE".into(), "1".into()),
            (
                "UV_CACHE_DIR".into(),
                format!("/work/{PYTHON_SEED_PATH}/uv-cache"),
            ),
        ],
        prepend_paths: vec![format!("/work/{PYTHON_SEED_PATH}/venv/bin")],
    }))
}

/// Prepends default environment exports (using `${VAR:-default}`) for mounted seeds so warm runs
/// stay offline while preserving explicit caller overrides.
pub fn wrap_command_with_env(
    command: &str,
    env_defaults: &[(String, String)],
    prepend_paths: &[String],
) -> String {
    wrap_command_with_prelude(command, env_defaults, prepend_paths, &[])
}

/// Prepends default environment exports, `PATH` entries and optional POSIX shell preludes (such as
/// [`RUST_JOBS_GUARD`]) before `command`.
pub fn wrap_command_with_prelude(
    command: &str,
    env_defaults: &[(String, String)],
    prepend_paths: &[String],
    preludes: &[String],
) -> String {
    if env_defaults.is_empty() && prepend_paths.is_empty() && preludes.is_empty() {
        return command.to_string();
    }
    let mut prefix = String::new();
    for (name, default) in env_defaults {
        prefix.push_str(&format!(
            "export {name}=\"${{{name}:-{}}}\"; ",
            escape_double_quoted(default)
        ));
    }
    if !prepend_paths.is_empty() {
        let joined = prepend_paths.join(":");
        prefix.push_str(&format!("export PATH={}:\"$PATH\"; ", shell_quote(&joined)));
    }
    for prelude in preludes {
        if !prelude.is_empty() {
            prefix.push_str(prelude);
            prefix.push_str("; ");
        }
    }
    prefix.push_str(command);
    prefix
}

fn escape_double_quoted(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace('$', "\\$")
        .replace('`', "\\`")
}

/// The names of packages whose built units a Cargo seed keeps: every package in `Cargo.lock` with
/// a `source` (registry or git), excluding any name also shared by a local workspace package.
pub fn cargo_packages(lock: &str) -> Option<BTreeSet<String>> {
    let table: toml::Table = lock.parse().ok()?;
    let list = table.get("package")?.as_array()?;
    let mut sourced = BTreeSet::new();
    let mut local = BTreeSet::new();
    for package in list {
        let package = package.as_table()?;
        let name = package.get("name")?.as_str()?;
        if !is_plain_name(name) {
            return None;
        }
        match package.get("source") {
            Some(_) => sourced.insert(name.to_string()),
            None => local.insert(name.to_string()),
        };
    }
    Some(sourced.difference(&local).cloned().collect())
}

/// Extracts validated plain DNS hostnames from pinned `git+https://` package sources in
/// `Cargo.lock`, sorted and deduplicated.
///
/// Only `git+https://` sources are considered; registry sources (`registry+https://`,
/// `sparse+https://`), non-HTTPS git schemes, IP literals, single-label hosts and malformed
/// authorities are ignored.
pub fn cargo_git_hosts(lock: &str) -> Vec<String> {
    let Ok(table) = lock.parse::<toml::Table>() else {
        return Vec::new();
    };
    let Some(list) = table.get("package").and_then(|v| v.as_array()) else {
        return Vec::new();
    };
    let mut hosts = BTreeSet::new();
    for package in list {
        let Some(source) = package
            .as_table()
            .and_then(|t| t.get("source"))
            .and_then(|v| v.as_str())
        else {
            continue;
        };
        if let Some(host) = parse_git_https_host(source) {
            hosts.insert(host);
        }
    }
    hosts.into_iter().collect()
}

fn parse_git_https_host(source: &str) -> Option<String> {
    let rest = source.strip_prefix("git+https://")?;
    let authority = rest.split(['/', '?', '#']).next()?;
    if authority.is_empty() {
        return None;
    }
    let host_port = authority.rsplit_once('@').map_or(authority, |(_, h)| h);
    if host_port.starts_with('[') {
        return None;
    }
    let host = match host_port.split_once(':') {
        Some((h, port)) if !port.is_empty() && port.bytes().all(|b| b.is_ascii_digit()) => h,
        Some(_) => return None,
        None => host_port,
    };
    let lower = host.to_ascii_lowercase();
    if is_plain_dns_host(&lower) {
        Some(lower)
    } else {
        None
    }
}

fn is_plain_dns_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 || !host.contains('.') {
        return false;
    }
    let mut last_label = "";
    for label in host.split('.') {
        if label.is_empty() || label.len() > 63 {
            return false;
        }
        let bytes = label.as_bytes();
        if !(bytes[0].is_ascii_lowercase() || bytes[0].is_ascii_digit())
            || !(bytes[bytes.len() - 1].is_ascii_lowercase()
                || bytes[bytes.len() - 1].is_ascii_digit())
        {
            return false;
        }
        if !bytes
            .iter()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || *b == b'-')
        {
            return false;
        }
        last_label = label;
    }
    // Reject IPv4 literals and purely numeric TLDs.
    last_label.bytes().any(|b| b.is_ascii_lowercase())
}

fn is_plain_name(name: &str) -> bool {
    !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

/// Relative subpaths inside `target` kept by a Cargo build seed.
pub fn cargo_seed_parts(packages: &BTreeSet<String>) -> Vec<String> {
    packages
        .iter()
        .map(|p| format!("debug/build/{p}"))
        .collect()
}

/// Deterministic 128-bit FNV-1a hash (stable across compilers and platforms).
struct Fnv128(u128);

impl Fnv128 {
    const OFFSET: u128 = 0x6c62272e07bb014262b821756295c58d;
    const PRIME: u128 = 0x0000000001000000000000000000013B;

    fn new() -> Self {
        Fnv128(Self::OFFSET)
    }

    fn bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= u128::from(*b);
            self.0 = self.0.wrapping_mul(Self::PRIME);
        }
    }

    fn part(&mut self, bytes: &[u8]) {
        self.bytes(&(bytes.len() as u64).to_le_bytes());
        self.bytes(bytes);
    }

    fn finish(&self) -> u128 {
        self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fnv_matches_published_vectors() {
        let mut h = Fnv128::new();
        h.bytes(b"");
        assert_eq!(h.finish(), 0x6c62272e07bb014262b821756295c58d);
        let mut h = Fnv128::new();
        h.bytes(b"a");
        assert_eq!(h.finish(), 0xd228cb696f1a8caf78912b704e4a8964);
    }

    #[test]
    fn detects_multiple_languages_in_compound_shell_commands() {
        assert_eq!(
            languages_for_command("cd pkg && RUST_LOG=info cargo test | tail -n 10 && pytest -q"),
            vec![Language::Rust, Language::Python]
        );
        assert_eq!(
            languages_for_command("go test ./... && npm test"),
            vec![Language::Go, Language::Node]
        );
        assert_eq!(languages_for_command("ls -la && echo ok"), vec![]);
    }

    #[test]
    fn wrap_command_preserves_caller_overrides() {
        let wrapped = wrap_command_with_env(
            "cargo test",
            &[("CARGO_NET_OFFLINE".into(), "true".into())],
            &["/work/.poet-sandbox-seed/python/venv/bin".into()],
        );
        assert!(wrapped.contains("export CARGO_NET_OFFLINE=\"${CARGO_NET_OFFLINE:-true}\"; "));
        assert!(
            wrapped.contains("export PATH='/work/.poet-sandbox-seed/python/venv/bin':\"$PATH\"; ")
        );
        assert!(wrapped.ends_with("cargo test"));
    }

    #[test]
    fn cargo_git_hosts_extracts_validated_https_hosts_only() {
        let lock = r#"
version = 4

[[package]]
name = "local-crate"
version = "0.1.0"

[[package]]
name = "serde"
version = "1.0.0"
source = "registry+https://github.com/rust-lang/crates.io-index"

[[package]]
name = "sparse-crate"
version = "1.0.0"
source = "sparse+https://index.crates.io/"

[[package]]
name = "poet-proc"
version = "0.1.0"
source = "git+https://GitHub.com/chrysopoet/proc?tag=v0.1.0#abcdef"

[[package]]
name = "poet-proc-dup"
version = "0.1.0"
source = "git+https://github.com/chrysopoet/other#123456"

[[package]]
name = "gitlab-crate"
version = "0.2.0"
source = "git+https://token@git.example.org:443/team/repo.git?rev=deadbeef#deadbeef"

[[package]]
name = "ssh-crate"
version = "0.1.0"
source = "git+ssh://git@ssh.example.org/team/repo.git#111"

[[package]]
name = "http-crate"
version = "0.1.0"
source = "git+http://insecure.example.org/team/repo.git#222"

[[package]]
name = "ip-crate"
version = "0.1.0"
source = "git+https://169.254.169.254/latest/meta-data#333"

[[package]]
name = "ipv6-crate"
version = "0.1.0"
source = "git+https://[::1]/repo#444"

[[package]]
name = "localhost-crate"
version = "0.1.0"
source = "git+https://localhost/repo#555"

[[package]]
name = "bad-port-crate"
version = "0.1.0"
source = "git+https://bad.example.org:notaport/repo#666"

[[package]]
name = "bad-label-crate"
version = "0.1.0"
source = "git+https://-bad.example.org/repo#777"
"#;
        assert_eq!(
            cargo_git_hosts(lock),
            vec!["git.example.org".to_string(), "github.com".to_string()]
        );
        assert!(cargo_git_hosts("not valid toml = = =").is_empty());
    }
}
