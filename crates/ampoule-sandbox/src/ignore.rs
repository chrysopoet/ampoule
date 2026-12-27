//! Which changes stay out of the review: git's ignore rules, as the project's ignore
//! files said when the copy was made, less what the policy's `review` list names.

use std::path::{Component, Path, PathBuf};

use crate::{Change, Changeset, Kind};

/// An ignore file of the project, as the copy was made: the folder it applies to, relative to the
/// project (empty for the project itself), and its text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IgnoreFile {
    /// The folder whose paths it speaks of, relative to the project.
    pub dir: PathBuf,
    /// Its lines.
    pub text: String,
}

/// One line of an ignore file.
#[derive(Debug, Clone)]
struct Pattern {
    /// The folder the pattern's file applies to, as `/`-separated names.
    base: Vec<String>,
    /// The glob, without its `!`, its leading `/` and its trailing `/`.
    glob: Vec<u8>,
    /// `!`: it re-includes what an earlier pattern excluded.
    negated: bool,
    /// A trailing `/`: it matches only folders.
    folder_only: bool,
    /// A `/` at its start or in its middle: it matches from its base, not at any depth.
    anchored: bool,
}

impl Pattern {
    /// Reads one line, or `None` for a blank line or a comment.
    fn parse(base: &[String], line: &str) -> Option<Pattern> {
        let mut line = line.strip_suffix('\r').unwrap_or(line).to_string();
        // Trailing spaces are dropped unless the last one is escaped.
        while line.ends_with(' ') && !line.ends_with("\\ ") {
            line.pop();
        }
        if line.is_empty() || line.starts_with('#') {
            return None;
        }
        let (negated, rest) = match line.strip_prefix('!') {
            Some(rest) => (true, rest.to_string()),
            None => (false, line.clone()),
        };
        let rest = rest
            .strip_prefix("\\!")
            .map(|r| format!("!{r}"))
            .or_else(|| rest.strip_prefix("\\#").map(|r| format!("#{r}")))
            .unwrap_or(rest);
        let (folder_only, rest) = match rest.strip_suffix('/') {
            Some(rest) => (true, rest.to_string()),
            None => (false, rest),
        };
        if rest.is_empty() {
            return None;
        }
        let anchored = rest.contains('/');
        let glob = rest.strip_prefix('/').unwrap_or(&rest).as_bytes().to_vec();
        Some(Pattern {
            base: base.to_vec(),
            glob,
            negated,
            folder_only,
            anchored,
        })
    }

    /// Whether the pattern matches `path` (names relative to the project), which is a folder or not.
    fn matches(&self, path: &[String], is_folder: bool) -> bool {
        if self.folder_only && !is_folder {
            return false;
        }
        let Some(relative) = path.strip_prefix(self.base.as_slice()) else {
            return false;
        };
        if relative.is_empty() {
            return false;
        }
        if self.anchored {
            wildmatch(&self.glob, relative.join("/").as_bytes())
        } else {
            wildmatch(&self.glob, relative[relative.len() - 1].as_bytes())
        }
    }
}

/// The rules that decide which changes are reviewed.
#[derive(Debug, Clone, Default)]
pub struct IgnoreRules {
    /// The ignore files' patterns, lowest precedence first.
    ignored: Vec<Pattern>,
    /// The policy's `review` patterns, from the project.
    reviewed: Vec<Pattern>,
}

/// The names of a relative path, or `None` for one that leaves the project.
fn names(path: &Path) -> Option<Vec<String>> {
    path.components()
        .map(|component| match component {
            Component::Normal(name) => Some(name.to_string_lossy().into_owned()),
            Component::CurDir => Some(String::new()),
            _ => None,
        })
        .filter(|name| name.as_deref() != Some(""))
        .collect()
}

impl IgnoreRules {
    /// The rules of the ignore files `files` and of the policy's `review` patterns. A deeper
    /// folder's file wins over a higher one's, whatever the order given; files of one folder are
    /// given lowest precedence first, as `.git/info/exclude` before the project's `.gitignore`.
    pub fn new(files: &[IgnoreFile], review: &[String]) -> IgnoreRules {
        let mut files: Vec<(usize, &IgnoreFile)> = files.iter().enumerate().collect();
        // A deeper folder's file wins over a higher one's: shallower first, keeping the given order
        // within one depth.
        files.sort_by_key(|(order, file)| (file.dir.components().count(), *order));
        let mut ignored = vec![];
        for (_, file) in files {
            let Some(base) = names(&file.dir) else {
                continue;
            };
            ignored.extend(
                file.text
                    .lines()
                    .filter_map(|line| Pattern::parse(&base, line)),
            );
        }
        let reviewed = review
            .iter()
            .filter_map(|line| Pattern::parse(&[], line))
            .collect();
        IgnoreRules { ignored, reviewed }
    }

    /// Whether the project's ignore rules cover `path`, relative to the project, which is of kind
    /// `kind`: it, or a folder it is in, is ignored. A rule for folders only, such as `target/`,
    /// matches `path` itself only when it is a directory. As in git, an entry in an
    /// ignored folder cannot be included again.
    pub fn ignores(&self, path: &Path, kind: Kind) -> bool {
        let Some(names) = names(path) else {
            return false;
        };
        let last_is_folder = kind == Kind::Directory;
        (1..=names.len()).any(|end| {
            let is_folder = end < names.len() || last_is_folder;
            decide(&self.ignored, &names[..end], is_folder)
        })
    }

    /// Whether `path`, of kind `kind`, stays out of the review: the project ignores it, and no
    /// `review` pattern names it or a folder it is in.
    pub fn hides(&self, path: &Path, kind: Kind) -> bool {
        self.ignores(path, kind) && self.outside_review(path, kind)
    }

    /// No review rule names this path or a parent folder.
    pub(crate) fn outside_review(&self, path: &Path, kind: Kind) -> bool {
        let Some(names) = names(path) else {
            return false;
        };
        let last_is_folder = kind == Kind::Directory;
        !(1..=names.len()).any(|end| {
            decide(
                &self.reviewed,
                &names[..end],
                end < names.len() || last_is_folder,
            )
        })
    }

    /// Splits `changes` into what is reviewed and what is hidden.
    pub fn split(&self, changes: Changeset) -> (Changeset, Changeset) {
        let mut reviewed = Changeset::default();
        let mut hidden = Changeset::default();
        let sort =
            |changes: Vec<Change>, to_reviewed: &mut Vec<Change>, to_hidden: &mut Vec<Change>| {
                for change in changes {
                    if self.hides(&change.path, change.kind) {
                        to_hidden.push(change);
                    } else {
                        to_reviewed.push(change);
                    }
                }
            };
        sort(changes.added, &mut reviewed.added, &mut hidden.added);
        sort(changes.changed, &mut reviewed.changed, &mut hidden.changed);
        sort(changes.deleted, &mut reviewed.deleted, &mut hidden.deleted);
        (reviewed, hidden)
    }
}

/// The last matching pattern decides: ignored unless it is negated. None matching: not ignored.
fn decide(patterns: &[Pattern], path: &[String], is_folder: bool) -> bool {
    patterns
        .iter()
        .rev()
        .find(|pattern| pattern.matches(path, is_folder))
        .is_some_and(|pattern| !pattern.negated)
}

/// Whether the glob `pattern` matches `text`, with git's rules for paths: `*` and `?` and a class
/// never match `/`, and `**` as a whole name matches any number of folders.
fn wildmatch(pattern: &[u8], text: &[u8]) -> bool {
    matches_from(pattern, 0, text)
}

fn matches_from(pattern: &[u8], at: usize, text: &[u8]) -> bool {
    let Some(&first) = pattern.get(at) else {
        return text.is_empty();
    };
    match first {
        b'*' => {
            let mut end = at;
            while pattern.get(end) == Some(&b'*') {
                end += 1;
            }
            let whole_name = end - at >= 2
                && (at == 0 || pattern[at - 1] == b'/')
                && matches!(pattern.get(end), None | Some(b'/'));
            if whole_name {
                if end == pattern.len() {
                    // `**` at the end matches everything left.
                    return true;
                }
                // `**/` matches no folder, or any number of them.
                let rest = end + 1;
                if matches_from(pattern, rest, text) {
                    return true;
                }
                return text
                    .iter()
                    .enumerate()
                    .filter(|(_, &c)| c == b'/')
                    .any(|(i, _)| matches_from(pattern, rest, &text[i + 1..]));
            }
            for i in 0..=text.len() {
                if matches_from(pattern, end, &text[i..]) {
                    return true;
                }
                if text.get(i) == Some(&b'/') {
                    return false;
                }
            }
            false
        }
        b'?' => match text.first() {
            Some(&c) if c != b'/' => matches_from(pattern, at + 1, &text[1..]),
            _ => false,
        },
        b'[' => match class(pattern, at + 1) {
            Some((matcher, next)) => match text.first() {
                Some(&c) if c != b'/' && matcher(c) => matches_from(pattern, next, &text[1..]),
                _ => false,
            },
            // An unclosed `[` is itself.
            None => text.first() == Some(&b'[') && matches_from(pattern, at + 1, &text[1..]),
        },
        b'\\' if at + 1 < pattern.len() => {
            text.first() == Some(&pattern[at + 1]) && matches_from(pattern, at + 2, &text[1..])
        }
        c => text.first() == Some(&c) && matches_from(pattern, at + 1, &text[1..]),
    }
}

/// Reads a class that starts after its `[` at `at`: returns what it matches and where the pattern
/// goes on, or `None` when it is not closed.
#[allow(clippy::type_complexity)]
fn class(pattern: &[u8], at: usize) -> Option<(Box<dyn Fn(u8) -> bool>, usize)> {
    let mut i = at;
    let negated = matches!(pattern.get(i), Some(b'!') | Some(b'^'));
    if negated {
        i += 1;
    }
    let mut ranges: Vec<(u8, u8)> = vec![];
    let mut first = true;
    loop {
        let &c = pattern.get(i)?;
        if c == b']' && !first {
            break;
        }
        first = false;
        let (low, after) = if c == b'\\' {
            (*pattern.get(i + 1)?, i + 2)
        } else {
            (c, i + 1)
        };
        if pattern.get(after) == Some(&b'-') && !matches!(pattern.get(after + 1), None | Some(b']'))
        {
            let high_at = after + 1;
            let (high, next) = if pattern[high_at] == b'\\' {
                (*pattern.get(high_at + 1)?, high_at + 2)
            } else {
                (pattern[high_at], high_at + 1)
            };
            ranges.push((low, high));
            i = next;
        } else {
            ranges.push((low, low));
            i = after;
        }
    }
    let matcher = move |c: u8| ranges.iter().any(|&(low, high)| low <= c && c <= high) != negated;
    Some((Box::new(matcher), i + 1))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rules(files: &[(&str, &str)], review: &[&str]) -> IgnoreRules {
        let files: Vec<IgnoreFile> = files
            .iter()
            .map(|(dir, text)| IgnoreFile {
                dir: PathBuf::from(dir),
                text: text.to_string(),
            })
            .collect();
        let review: Vec<String> = review.iter().map(|s| s.to_string()).collect();
        IgnoreRules::new(&files, &review)
    }

    #[test]
    fn globs_follow_gits_rules_for_paths() {
        for (pattern, text, expected) in [
            ("*.o", "a.o", true),
            ("*.o", "a/b.o", false),
            ("a?c", "abc", true),
            ("a?c", "a/c", false),
            ("**/b", "b", true),
            ("**/b", "a/x/b", true),
            ("a/**", "a/x/y", true),
            ("a/**/b", "a/b", true),
            ("a/**/b", "a/x/y/b", true),
            ("a**b", "axb", true),
            ("a**b", "a/b", false),
            ("[a-c]x", "bx", true),
            ("[!a-c]x", "bx", false),
            ("[!a-c]x", "dx", true),
            ("[]]", "]", true),
            ("\\*", "*", true),
            ("\\*", "a", false),
            ("[ab", "[ab", true),
        ] {
            assert_eq!(
                wildmatch(pattern.as_bytes(), text.as_bytes()),
                expected,
                "{pattern} {text}"
            );
        }
    }

    #[test]
    fn a_folder_ignored_hides_everything_in_it_and_cannot_be_reentered() {
        let rules = rules(&[("", "target/\n!target/keep.txt\n")], &[]);
        assert!(rules.ignores(Path::new("target/debug/a"), Kind::File));
        assert!(rules.ignores(Path::new("target/keep.txt"), Kind::File));
        assert!(
            !rules.ignores(Path::new("src/target"), Kind::File),
            "a file named target"
        );
    }

    #[test]
    fn a_deeper_file_wins_and_a_later_line_wins() {
        let rules = rules(&[("", "*.log\n"), ("sub", "!keep.log\n")], &[]);
        assert!(rules.ignores(Path::new("a.log"), Kind::File));
        assert!(rules.ignores(Path::new("sub/a.log"), Kind::File));
        assert!(!rules.ignores(Path::new("sub/keep.log"), Kind::File));
        assert!(
            rules.ignores(Path::new("keep.log"), Kind::File),
            "the sub file speaks only of sub"
        );
    }

    #[test]
    fn a_review_pattern_brings_an_ignored_path_back() {
        let rules = rules(&[("", "dist/\n.env*\n")], &["dist/", ".env.example"]);
        assert!(rules.ignores(Path::new("dist/app.js"), Kind::File));
        assert!(!rules.hides(Path::new("dist/app.js"), Kind::File));
        assert!(!rules.hides(Path::new(".env.example"), Kind::File));
        assert!(rules.hides(Path::new(".env"), Kind::File));
        assert!(!rules.hides(Path::new("src/main.rs"), Kind::File));
    }

    #[test]
    fn a_split_keeps_what_is_reviewed_and_what_is_hidden_apart() {
        let rules = rules(&[("", "target/\n")], &[]);
        let changes = Changeset {
            added: vec![
                Change::directory("target"),
                Change::file("target/a"),
                Change::file("src/b.rs"),
            ],
            changed: vec![Change::file("Cargo.lock")],
            deleted: vec![Change::file("target/old")],
        };
        let (reviewed, hidden) = rules.split(changes);
        assert_eq!(reviewed.added, [Change::file("src/b.rs")]);
        assert_eq!(reviewed.changed, [Change::file("Cargo.lock")]);
        assert!(reviewed.deleted.is_empty());
        assert_eq!(
            hidden.added,
            [Change::directory("target"), Change::file("target/a")]
        );
        assert_eq!(hidden.deleted, [Change::file("target/old")]);
    }

    #[test]
    fn a_rule_for_folders_matches_a_directory_and_not_a_file_of_that_name() {
        let rules = rules(&[("", "build/\n")], &[]);
        assert!(rules.ignores(Path::new("build"), Kind::Directory));
        assert!(!rules.ignores(Path::new("build"), Kind::File));
        assert!(rules.ignores(Path::new("sub/build"), Kind::Directory));
        let rules_review = rules_with_review();
        assert!(!rules_review.hides(Path::new("dist"), Kind::Directory));
    }

    fn rules_with_review() -> IgnoreRules {
        rules(&[("", "dist/\n")], &["dist/"])
    }

    #[test]
    fn comments_blank_lines_and_escapes_are_read_as_git_reads_them() {
        let rules = rules(&[("", "# a comment\n\n\\#hash\n\\!bang\ntrail   \n")], &[]);
        assert!(rules.ignores(Path::new("#hash"), Kind::File));
        assert!(rules.ignores(Path::new("!bang"), Kind::File));
        assert!(rules.ignores(Path::new("trail"), Kind::File));
        assert!(!rules.ignores(Path::new("# a comment"), Kind::File));
    }
}
