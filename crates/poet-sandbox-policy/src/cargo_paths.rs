//! The folders outside a Rust project that its Cargo path dependencies need: a build in the guest
//! finds `../other` only when a read-only grant puts it there.
//!
//! The guest sees the project at `/work`, so a dependency's place in the guest is its path resolved
//! from `/work` by the guest's own rules: each `..` goes up one folder and stops at `/`. The grant
//! is the dependency's workspace root, which a member that inherits from it needs, at the guest
//! place that keeps the same layout under it.
//!
//! The project's files are not trusted. A folder is proposed only when its place in the guest is
//! one a grant may have, is not a system folder, and does not clash with another; every other
//! folder is reported as left out. Nothing runs: the manifests are read as text, at most
//! [`MAX_MANIFESTS`] of them, none larger than a megabyte.

use std::collections::{BTreeSet, VecDeque};
use std::fs;
use std::path::{Component, Path, PathBuf};

use poet_sandbox::{is_guest_path, WORKSPACE_GUEST_PATH};

/// The most manifests read; a project with more proposes what the first ones showed.
const MAX_MANIFESTS: usize = 256;

/// The most grants proposed; the rest are left out.
const MAX_GRANTS: usize = 32;

/// The most bytes of a manifest that are read; a larger one names no dependency.
const MAX_MANIFEST_BYTES: u64 = 1 << 20;

/// Top-level folders of the guest that a grant is never proposed over.
const SYSTEM_FOLDERS: &[&str] = &[
    "bin", "boot", "dev", "etc", "home", "lib", "lib32", "lib64", "mnt", "opt", "proc", "root",
    "run", "sbin", "srv", "sys", "tmp", "usr", "var",
];

/// A read-only folder the policy proposes, and the dependency that showed it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProposedGrant {
    /// The folder on the host.
    pub host: PathBuf,
    /// Where it is mounted in the guest.
    pub guest: String,
    /// The name of the first path dependency that showed it.
    pub dependency: String,
}

/// What the Cargo path dependencies of a project show: the grants to propose, and the folders left
/// out.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct CargoGrants {
    /// The grants, in the order the dependencies were found.
    pub grants: Vec<ProposedGrant>,
    /// The folders no grant is proposed for: their place in the guest is not allowed, or is taken.
    pub left_out: Vec<PathBuf>,
}

/// A path dependency found in a manifest.
struct Found {
    name: String,
    host: PathBuf,
    guest: Vec<String>,
}

/// The read-only folders the Cargo path dependencies of the project at `project` need, with the
/// folders left out. Empty when the project has no `Cargo.toml` or no path dependency outside it.
pub fn cargo_grants(project: &Path) -> CargoGrants {
    let Ok(project) = fs::canonicalize(project) else {
        return CargoGrants::default();
    };
    if !project.join("Cargo.toml").is_file() {
        return CargoGrants::default();
    }
    let mut queue =
        VecDeque::from([(project.clone(), vec![WORKSPACE_GUEST_PATH[1..].to_string()])]);
    let mut seen: BTreeSet<PathBuf> = BTreeSet::new();
    let mut candidates: Vec<(String, PathBuf, Vec<String>)> = Vec::new();
    let mut read = 0;
    while let Some((dir, guest)) = queue.pop_front() {
        if read >= MAX_MANIFESTS || !seen.insert(dir.clone()) {
            continue;
        }
        let Some(table) = manifest(&dir) else {
            continue;
        };
        read += 1;
        for member in members(&table, &dir) {
            queue.push_back(resolve(&dir, &guest, &member));
        }
        for found in path_dependencies(&table, &dir, &guest) {
            if !found.host.join("Cargo.toml").is_file() {
                continue;
            }
            if !found.host.starts_with(&project) {
                // The root's own `[workspace.dependencies]` are read when it is visited.
                let (root, place) = workspace_root(&project, &found);
                queue.push_back((root.clone(), place.clone()));
                candidates.push((found.name.clone(), root, place));
            }
            queue.push_back((found.host, found.guest));
        }
    }
    place(candidates)
}

/// The table of the `Cargo.toml` in `dir`; `None` when it is missing, too large or not TOML.
fn manifest(dir: &Path) -> Option<toml::Table> {
    let path = dir.join("Cargo.toml");
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_MANIFEST_BYTES {
        return None;
    }
    fs::read_to_string(path).ok()?.parse().ok()
}

/// The folders a workspace in `dir` names in `members`, relative to `dir`; a last name of `*` is
/// every folder there, at most [`MAX_MANIFESTS`].
fn members(table: &toml::Table, dir: &Path) -> Vec<String> {
    let listed = table
        .get("workspace")
        .and_then(|w| w.get("members"))
        .and_then(|m| m.as_array());
    let mut out = Vec::new();
    for member in listed.into_iter().flatten().filter_map(|m| m.as_str()) {
        let Some(parent) = member.strip_suffix("/*") else {
            out.push(member.to_string());
            continue;
        };
        let Ok(entries) = fs::read_dir(dir.join(parent)) else {
            continue;
        };
        for entry in entries.flatten().take(MAX_MANIFESTS) {
            if let Some(name) = entry.file_name().to_str() {
                out.push(format!("{parent}/{name}"));
            }
        }
    }
    out
}

/// The path dependencies of a manifest in `dir`, whose place in the guest is `guest`: in the
/// dependency sections, the target-specific ones, the workspace's, and `patch`.
fn path_dependencies(table: &toml::Table, dir: &Path, guest: &[String]) -> Vec<Found> {
    const SECTIONS: [&str; 3] = ["dependencies", "dev-dependencies", "build-dependencies"];
    let mut sections: Vec<&toml::Table> = Vec::new();
    for key in SECTIONS {
        if let Some(t) = table.get(key).and_then(|v| v.as_table()) {
            sections.push(t);
        }
    }
    if let Some(targets) = table.get("target").and_then(|v| v.as_table()) {
        for target in targets.values().filter_map(|v| v.as_table()) {
            for key in SECTIONS {
                if let Some(t) = target.get(key).and_then(|v| v.as_table()) {
                    sections.push(t);
                }
            }
        }
    }
    if let Some(t) = table
        .get("workspace")
        .and_then(|w| w.get("dependencies"))
        .and_then(|v| v.as_table())
    {
        sections.push(t);
    }
    if let Some(patches) = table.get("patch").and_then(|v| v.as_table()) {
        for source in patches.values().filter_map(|v| v.as_table()) {
            sections.push(source);
        }
    }
    let mut out = Vec::new();
    for section in sections {
        for (name, spec) in section {
            let Some(path) = spec.get("path").and_then(|p| p.as_str()) else {
                continue;
            };
            let (host, place) = resolve(dir, guest, path);
            out.push(Found {
                name: name.clone(),
                host,
                guest: place,
            });
        }
    }
    out
}

/// A relative path read in a manifest in `dir`, as the host resolves it and as the guest does,
/// where the manifest's folder is at `guest`. The host's `..` goes up one folder; the guest's stops
/// at its root.
fn resolve(dir: &Path, guest: &[String], path: &str) -> (PathBuf, Vec<String>) {
    let joined = dir.join(path);
    let mut host = PathBuf::new();
    for part in joined.components() {
        match part {
            Component::ParentDir => {
                host.pop();
            }
            Component::CurDir => {}
            other => host.push(other.as_os_str()),
        }
    }
    let mut place: Vec<String> = if Path::new(path).has_root() {
        Vec::new()
    } else {
        guest.to_vec()
    };
    for part in Path::new(path).components() {
        match part {
            Component::ParentDir => {
                place.pop();
            }
            Component::Normal(name) => place.push(name.to_string_lossy().into_owned()),
            _ => {}
        }
    }
    (host, place)
}

/// The workspace root of a dependency outside the project and its place in the guest: the nearest
/// folder above it, or itself, whose `Cargo.toml` has a `[workspace]`, when no part of the project
/// is under it; else the dependency's own folder.
fn workspace_root(project: &Path, found: &Found) -> (PathBuf, Vec<String>) {
    for (up, ancestor) in found.host.ancestors().enumerate() {
        if ancestor.parent().is_none() || project.starts_with(ancestor) {
            break;
        }
        if manifest(ancestor).is_some_and(|t| t.contains_key("workspace")) {
            if up < found.guest.len() {
                let place = found.guest[..found.guest.len() - up].to_vec();
                return (ancestor.to_path_buf(), place);
            }
            break;
        }
    }
    (found.host.clone(), found.guest.clone())
}

/// Chooses the grants: the outermost folder first, a folder inside one already chosen at the same
/// layout is covered, and a folder whose place is not allowed or clashes is left out.
fn place(mut candidates: Vec<(String, PathBuf, Vec<String>)>) -> CargoGrants {
    let mut order: Vec<usize> = (0..candidates.len()).collect();
    order.sort_by_key(|&i| candidates[i].1.components().count());
    let mut kept: Vec<(usize, ProposedGrant)> = Vec::new();
    let mut left_out: Vec<PathBuf> = Vec::new();
    for i in order {
        let (name, host, parts) = std::mem::take(&mut candidates[i]);
        let guest = format!("/{}", parts.join("/"));
        let covered = kept.iter().any(|(_, k)| {
            host.strip_prefix(&k.host).is_ok_and(|rel| {
                let rel: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                format!("{}/{}", k.guest, rel.join("/")).trim_end_matches('/') == guest
            })
        });
        if covered {
            continue;
        }
        let free = |g: &str| {
            kept.iter().all(|(_, k)| {
                k.guest != g
                    && !k.guest.starts_with(&format!("{g}/"))
                    && !g.starts_with(&format!("{}/", k.guest))
            })
        };
        let allowed = !parts.is_empty()
            && is_guest_path(&guest)
            && !SYSTEM_FOLDERS.contains(&parts[0].as_str())
            && parts[0] != WORKSPACE_GUEST_PATH[1..]
            && parts[0] != ".poet-sandbox"
            && parts[0] != ".ampoule"
            && writable_in_a_comment(&host)
            && free(&guest)
            && kept.len() < MAX_GRANTS;
        if allowed {
            kept.push((
                i,
                ProposedGrant {
                    host,
                    guest,
                    dependency: name,
                },
            ));
        } else {
            left_out.push(host);
        }
    }
    kept.sort_by_key(|(i, _)| *i);
    CargoGrants {
        grants: kept.into_iter().map(|(_, g)| g).collect(),
        left_out,
    }
}

/// Whether `path` can be written in a policy's TOML string and comment: UTF-8, with no control
/// character or quote, so nothing read from a project can end a line or a string. A backslash,
/// which every Windows path has, is written escaped by the caller.
fn writable_in_a_comment(path: &Path) -> bool {
    path.to_str()
        .is_some_and(|s| !s.chars().any(|c| c.is_control() || c == '"'))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(root: &Path, file: &str, text: &str) {
        let path = root.join(file);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, text).unwrap();
    }

    fn grants(project: &Path) -> Vec<(String, String)> {
        let found = cargo_grants(project);
        found
            .grants
            .iter()
            .map(|g| {
                let rel = g
                    .host
                    .strip_prefix(fs::canonicalize(project).unwrap().parent().unwrap());
                (
                    rel.map_or_else(
                        |_| g.host.display().to_string(),
                        |r| r.display().to_string(),
                    ),
                    g.guest.clone(),
                )
            })
            .collect()
    }

    #[test]
    fn a_sibling_path_dependency_is_granted_where_the_guest_resolves_it() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "app/Cargo.toml",
            "[package]\nname = \"app\"\n[dependencies]\nvendor = { path = \"../vendor\" }\n",
        );
        write(
            dir.path(),
            "vendor/Cargo.toml",
            "[package]\nname = \"vendor\"\n",
        );
        assert_eq!(
            grants(&dir.path().join("app")),
            [("vendor".to_string(), "/vendor".to_string())]
        );
    }

    #[test]
    fn a_dependency_is_granted_as_its_workspace_root_and_its_own_paths_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "app/Cargo.toml",
            "[package]\nname = \"app\"\n[dependencies]\nmember = { path = \"../deps/src/crates/member\" }\n",
        );
        write(
            dir.path(),
            "deps/src/Cargo.toml",
            "[workspace]\nmembers = [\"crates/member\"]\n[workspace.dependencies]\nother = { path = \"../../other/src\" }\n",
        );
        write(
            dir.path(),
            "deps/src/crates/member/Cargo.toml",
            "[package]\nname = \"member\"\n[dependencies]\nother = { workspace = true }\n",
        );
        write(
            dir.path(),
            "other/src/Cargo.toml",
            "[package]\nname = \"other\"\n",
        );
        let found = grants(&dir.path().join("app"));
        let guests: Vec<&str> = found.iter().map(|(_, g)| g.as_str()).collect();
        assert_eq!(guests, ["/deps/src", "/other/src"], "{found:?}");
        assert_eq!(Path::new(&found[0].0), Path::new("deps").join("src"));
    }

    #[test]
    fn a_dependency_inside_the_project_needs_no_grant_but_its_own_paths_are_followed() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "app/Cargo.toml",
            "[workspace]\nmembers = [\"inner\"]\n",
        );
        write(
            dir.path(),
            "app/inner/Cargo.toml",
            "[package]\nname = \"inner\"\n[dependencies]\nvendor = { path = \"../../vendor\" }\n",
        );
        write(
            dir.path(),
            "vendor/Cargo.toml",
            "[package]\nname = \"vendor\"\n",
        );
        assert_eq!(
            grants(&dir.path().join("app")),
            [("vendor".to_string(), "/vendor".to_string())]
        );
    }

    #[test]
    fn a_dependency_that_would_cover_a_system_folder_or_the_workspace_is_left_out() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "app/Cargo.toml",
            "[dependencies]\na = { path = \"../etc\" }\nb = { path = \"../work\" }\nc = { path = \"../ok\" }\nd = { path = \"../.poet-sandbox\" }\n",
        );
        for name in ["etc", "work", "ok", ".poet-sandbox"] {
            write(
                dir.path(),
                &format!("{name}/Cargo.toml"),
                "[package]\nname = \"x\"\n",
            );
        }
        let found = cargo_grants(&dir.path().join("app"));
        assert_eq!(found.grants.len(), 1, "{found:?}");
        assert_eq!(found.grants[0].guest, "/ok");
        assert_eq!(found.left_out.len(), 3, "{found:?}");
    }

    #[test]
    fn a_path_a_policy_cannot_hold_is_left_out_and_two_clashing_places_keep_one() {
        let dir = tempfile::tempdir().unwrap();
        // From `p/app`, `../x/lib` is `p/x/lib` and `../../x/lib` is `x/lib`, and the guest, which
        // stops at its root, puts both at `/x/lib`.
        write(
            dir.path(),
            "p/app/Cargo.toml",
            "[dependencies]\na = { path = \"../a b\" }\nb = { path = \"../x/lib\" }\nc = { path = \"../../x/lib\" }\n",
        );
        write(dir.path(), "p/a b/Cargo.toml", "[package]\nname = \"a\"\n");
        write(
            dir.path(),
            "p/x/lib/Cargo.toml",
            "[package]\nname = \"b\"\n",
        );
        write(dir.path(), "x/lib/Cargo.toml", "[package]\nname = \"c\"\n");
        let found = cargo_grants(&dir.path().join("p/app"));
        assert_eq!(found.grants.len(), 1, "{found:?}");
        assert_eq!(found.grants[0].guest, "/x/lib");
        assert_eq!(found.left_out.len(), 2, "{found:?}");
    }

    #[test]
    fn a_member_glob_is_followed() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "app/Cargo.toml",
            "[workspace]\nmembers = [\"crates/*\"]\n",
        );
        write(
            dir.path(),
            "app/crates/one/Cargo.toml",
            "[dependencies]\nvendor = { path = \"../../../vendor\" }\n",
        );
        write(
            dir.path(),
            "vendor/Cargo.toml",
            "[package]\nname = \"vendor\"\n",
        );
        assert_eq!(
            grants(&dir.path().join("app")),
            [("vendor".to_string(), "/vendor".to_string())]
        );
    }

    #[test]
    fn a_project_with_no_manifest_or_a_broken_one_proposes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        assert_eq!(cargo_grants(dir.path()), CargoGrants::default());
        write(dir.path(), "Cargo.toml", "this is [not toml");
        assert_eq!(cargo_grants(dir.path()), CargoGrants::default());
    }

    #[test]
    fn a_dependency_that_names_itself_or_loops_is_read_once() {
        let dir = tempfile::tempdir().unwrap();
        write(
            dir.path(),
            "a/Cargo.toml",
            "[dependencies]\nb = { path = \"../b\" }\na = { path = \".\" }\n",
        );
        write(
            dir.path(),
            "b/Cargo.toml",
            "[dependencies]\na = { path = \"../a\" }\n",
        );
        assert_eq!(
            grants(&dir.path().join("a")),
            [("b".to_string(), "/b".to_string())]
        );
    }
}
