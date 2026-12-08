//! What a kept copy keeps on disk beside its folder (ADR 0053): its source, its starting points, its
//! ignore files, who published each path to it, and the journal of an apply under way. Each file is
//! written beside its place and renamed in, so it is never half written.

use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use ampoule_sandbox::{Change, Changeset, Entry, IgnoreFile, KeptId, Kind, Snapshot, Stamp};
use serde_json::{json, Map, Value as Json};

/// The name of a kept copy's folder of files, under its own folder.
pub(crate) const ROOT: &str = "root";
/// The state file.
const STATE: &str = "state.json";
/// The journal of an apply under way.
const JOURNAL: &str = "applying.json";
/// The file every operation that writes the state locks while it runs.
pub(crate) const LOCK: &str = "lock";
/// The file a sandbox session holds locked while it runs on the copy: its lease.
pub(crate) const SESSION: &str = "session";

/// Who published one path to a kept copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct PublishedBy {
    /// The fork it came from.
    pub(crate) fork: String,
    /// The sandbox session that ran the command.
    pub(crate) session: String,
    /// The command's place in its session.
    pub(crate) command: usize,
}

/// A copy's state: what it is a copy of, and the starting point of each path on both sides.
#[derive(Debug, Clone, Default)]
pub(crate) struct State {
    /// The folder it is a copy of.
    pub(crate) source: PathBuf,
    /// The kept copy it is a fork of.
    pub(crate) parent: Option<KeptId>,
    /// When it was kept, in seconds since the Unix epoch; 0 before.
    pub(crate) made: u64,
    /// The source at each path's starting point.
    pub(crate) source_before: Snapshot,
    /// The copy at each path's starting point.
    pub(crate) copy_before: Snapshot,
    /// The project's ignore files as the copy was made.
    pub(crate) ignore_files: Vec<IgnoreFile>,
    /// The source's `HEAD` commit when the copy was made, which a patch and a branch are made against
    /// (ADR 0063). None when the source was not a git repository with a commit then. A copy's own
    /// `HEAD` may move, so it is not read from the copy.
    pub(crate) base: Option<String>,
    /// For each path a fork published here, who published it.
    pub(crate) published_by: BTreeMap<PathBuf, PublishedBy>,
}

/// An apply under way: the changes and what was seen of them, so the next open finishes it.
#[derive(Debug, Clone)]
pub(crate) struct Journal {
    /// The changes being written.
    pub(crate) changes: Changeset,
    /// Each path's entry in the copy as it was written.
    pub(crate) seen: BTreeMap<PathBuf, Option<Entry>>,
}

fn invalid(what: &str) -> io::Error {
    io::Error::new(
        io::ErrorKind::InvalidData,
        format!("the kept copy's {what} is not valid"),
    )
}

/// A path as text: a kept copy holds only paths that are UTF-8.
fn text(path: &Path) -> io::Result<String> {
    path.to_str().map(str::to_string).ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidData,
            format!(
                "{} is not UTF-8, which a kept copy cannot record",
                path.display()
            ),
        )
    })
}

fn kind_text(kind: Kind) -> &'static str {
    match kind {
        Kind::File => "f",
        Kind::Symlink => "l",
        Kind::Directory => "d",
    }
}

fn kind_of(text: &str) -> io::Result<Kind> {
    match text {
        "f" => Ok(Kind::File),
        "l" => Ok(Kind::Symlink),
        "d" => Ok(Kind::Directory),
        _ => Err(invalid("entry kind")),
    }
}

fn entry_json(entry: &Entry) -> Json {
    json!([
        kind_text(entry.kind),
        entry.changed.seconds,
        entry.changed.nanoseconds
    ])
}

fn entry_of(value: &Json) -> io::Result<Entry> {
    let parts = value.as_array().filter(|parts| parts.len() == 3);
    let parts = parts.ok_or_else(|| invalid("entry"))?;
    Ok(Entry {
        kind: kind_of(parts[0].as_str().ok_or_else(|| invalid("entry"))?)?,
        changed: Stamp {
            seconds: parts[1].as_i64().ok_or_else(|| invalid("entry"))?,
            nanoseconds: parts[2]
                .as_u64()
                .and_then(|n| u32::try_from(n).ok())
                .ok_or_else(|| invalid("entry"))?,
        },
    })
}

fn snapshot_json(snapshot: &Snapshot) -> io::Result<Json> {
    let mut map = Map::new();
    for (path, entry) in snapshot.iter() {
        map.insert(text(path)?, entry_json(entry));
    }
    Ok(Json::Object(map))
}

fn snapshot_of(value: &Json) -> io::Result<Snapshot> {
    let mut snapshot = Snapshot::new();
    for (path, entry) in value.as_object().ok_or_else(|| invalid("snapshot"))? {
        snapshot.insert(PathBuf::from(path), entry_of(entry)?);
    }
    Ok(snapshot)
}

fn changes_json(list: &[Change]) -> io::Result<Json> {
    list.iter()
        .map(|change| Ok(json!([text(&change.path)?, kind_text(change.kind)])))
        .collect::<io::Result<Vec<_>>>()
        .map(Json::Array)
}

fn changes_of(value: &Json) -> io::Result<Vec<Change>> {
    value
        .as_array()
        .ok_or_else(|| invalid("journal"))?
        .iter()
        .map(|pair| {
            let pair = pair.as_array().filter(|pair| pair.len() == 2);
            let pair = pair.ok_or_else(|| invalid("journal"))?;
            let path = pair[0].as_str().ok_or_else(|| invalid("journal"))?;
            let kind = kind_of(pair[1].as_str().ok_or_else(|| invalid("journal"))?)?;
            Ok(Change::new(path, kind))
        })
        .collect()
}

/// Writes `value` to `path` beside its place first, then renames it in.
fn write_json(path: &Path, value: &Json) -> io::Result<()> {
    let beside = path.with_extension("json.tmp");
    fs::write(
        &beside,
        serde_json::to_vec(value).map_err(io::Error::other)?,
    )?;
    fs::rename(&beside, path)
}

fn read_json(path: &Path) -> io::Result<Json> {
    serde_json::from_slice(&fs::read(path)?).map_err(|_| invalid("file"))
}

impl State {
    /// Writes the state into the kept copy's folder `dir`.
    pub(crate) fn save(&self, dir: &Path) -> io::Result<()> {
        let mut published = Map::new();
        for (path, by) in &self.published_by {
            published.insert(
                text(path)?,
                json!({"fork": by.fork, "session": by.session, "command": by.command}),
            );
        }
        let ignore: Vec<Json> = self
            .ignore_files
            .iter()
            .map(|file| Ok(json!({"dir": text(&file.dir)?, "text": file.text})))
            .collect::<io::Result<_>>()?;
        write_json(
            &dir.join(STATE),
            &json!({
                "source": text(&self.source)?,
                "parent": self.parent.as_ref().map(KeptId::as_str),
                "made": self.made,
                "source_before": snapshot_json(&self.source_before)?,
                "copy_before": snapshot_json(&self.copy_before)?,
                "ignore_files": ignore,
                "base": self.base,
                "published_by": published,
            }),
        )
    }

    /// Reads the state of the kept copy's folder `dir`.
    pub(crate) fn load(dir: &Path) -> io::Result<State> {
        let value = read_json(&dir.join(STATE))?;
        let field = |name: &str| value.get(name).ok_or_else(|| invalid(name));
        let parent = match field("parent")? {
            Json::Null => None,
            Json::String(id) => Some(KeptId::parse(id).ok_or_else(|| invalid("parent"))?),
            _ => return Err(invalid("parent")),
        };
        let ignore_files = field("ignore_files")?
            .as_array()
            .ok_or_else(|| invalid("ignore_files"))?
            .iter()
            .map(|file| {
                Ok(IgnoreFile {
                    dir: PathBuf::from(
                        file["dir"]
                            .as_str()
                            .ok_or_else(|| invalid("ignore_files"))?,
                    ),
                    text: file["text"]
                        .as_str()
                        .ok_or_else(|| invalid("ignore_files"))?
                        .to_string(),
                })
            })
            .collect::<io::Result<_>>()?;
        // A state written before ADR 0063 has no base: such a copy has none, and a patch refuses it.
        let base = match value.get("base") {
            None | Some(Json::Null) => None,
            Some(Json::String(commit)) => Some(commit.clone()),
            Some(_) => return Err(invalid("base")),
        };
        let mut published_by = BTreeMap::new();
        for (path, by) in field("published_by")?
            .as_object()
            .ok_or_else(|| invalid("published_by"))?
        {
            published_by.insert(
                PathBuf::from(path),
                PublishedBy {
                    fork: by["fork"]
                        .as_str()
                        .ok_or_else(|| invalid("published_by"))?
                        .to_string(),
                    session: by["session"]
                        .as_str()
                        .ok_or_else(|| invalid("published_by"))?
                        .to_string(),
                    command: by["command"]
                        .as_u64()
                        .ok_or_else(|| invalid("published_by"))?
                        as usize,
                },
            );
        }
        Ok(State {
            source: PathBuf::from(field("source")?.as_str().ok_or_else(|| invalid("source"))?),
            parent,
            made: field("made")?.as_u64().ok_or_else(|| invalid("made"))?,
            source_before: snapshot_of(field("source_before")?)?,
            copy_before: snapshot_of(field("copy_before")?)?,
            ignore_files,
            base,
            published_by,
        })
    }
}

impl Journal {
    /// Writes the journal into the kept copy's folder `dir`, before the apply commits.
    pub(crate) fn save(&self, dir: &Path) -> io::Result<()> {
        let mut seen = Map::new();
        for (path, entry) in &self.seen {
            seen.insert(
                text(path)?,
                entry.as_ref().map(entry_json).unwrap_or(Json::Null),
            );
        }
        write_json(
            &dir.join(JOURNAL),
            &json!({
                "added": changes_json(&self.changes.added)?,
                "changed": changes_json(&self.changes.changed)?,
                "deleted": changes_json(&self.changes.deleted)?,
                "seen": seen,
            }),
        )
    }

    /// The journal of the kept copy's folder `dir`, if an apply was under way there.
    pub(crate) fn load(dir: &Path) -> io::Result<Option<Journal>> {
        let path = dir.join(JOURNAL);
        if !path.exists() {
            return Ok(None);
        }
        let value = read_json(&path)?;
        let mut seen = BTreeMap::new();
        for (path, entry) in value["seen"]
            .as_object()
            .ok_or_else(|| invalid("journal"))?
        {
            let entry = match entry {
                Json::Null => None,
                other => Some(entry_of(other)?),
            };
            seen.insert(PathBuf::from(path), entry);
        }
        Ok(Some(Journal {
            changes: Changeset {
                added: changes_of(&value["added"])?,
                changed: changes_of(&value["changed"])?,
                deleted: changes_of(&value["deleted"])?,
            },
            seen,
        }))
    }

    /// Removes the journal of `dir`, once the apply is recorded in the state.
    pub(crate) fn clear(dir: &Path) -> io::Result<()> {
        match fs::remove_file(dir.join(JOURNAL)) {
            Err(error) if error.kind() != io::ErrorKind::NotFound => Err(error),
            _ => Ok(()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn entry(kind: Kind, seconds: i64) -> Entry {
        Entry {
            kind,
            changed: Stamp {
                seconds,
                nanoseconds: 7,
            },
        }
    }

    #[test]
    fn a_state_reads_back_as_it_was_written() {
        let dir = tempfile::tempdir().unwrap();
        let mut state = State {
            source: PathBuf::from("/project"),
            parent: KeptId::parse("0123456789abcdef0123456789abcdef"),
            made: 42,
            ignore_files: vec![IgnoreFile {
                dir: PathBuf::from("web"),
                text: "dist/\n".into(),
            }],
            ..State::default()
        };
        state.source_before.insert("a", entry(Kind::File, 1));
        state.copy_before.insert("d", entry(Kind::Directory, 2));
        state.published_by.insert(
            PathBuf::from("a"),
            PublishedBy {
                fork: "f".into(),
                session: "s".into(),
                command: 3,
            },
        );
        state.save(dir.path()).unwrap();
        let read = State::load(dir.path()).unwrap();
        assert_eq!(read.source, state.source);
        assert_eq!(read.parent, state.parent);
        assert_eq!(read.made, 42);
        assert_eq!(read.source_before, state.source_before);
        assert_eq!(read.copy_before, state.copy_before);
        assert_eq!(read.ignore_files, state.ignore_files);
        assert_eq!(read.published_by, state.published_by);
    }

    #[test]
    fn a_journal_reads_back_and_is_cleared() {
        let dir = tempfile::tempdir().unwrap();
        assert!(Journal::load(dir.path()).unwrap().is_none());
        let journal = Journal {
            changes: Changeset {
                added: vec![Change::directory("d"), Change::file("d/f")],
                ..Changeset::default()
            },
            seen: [
                (PathBuf::from("d"), Some(entry(Kind::Directory, 1))),
                (PathBuf::from("gone"), None),
            ]
            .into_iter()
            .collect(),
        };
        journal.save(dir.path()).unwrap();
        let read = Journal::load(dir.path()).unwrap().unwrap();
        assert_eq!(read.changes, journal.changes);
        assert_eq!(read.seen, journal.seen);
        Journal::clear(dir.path()).unwrap();
        assert!(Journal::load(dir.path()).unwrap().is_none());
    }
}
