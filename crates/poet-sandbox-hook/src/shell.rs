//! POSIX shell compound-command parsing for hook classification and multi-language seed detection.
//!
//! Commands run inside poet-sandbox's isolated Linux VM via `sh -c`, so compound shell constructs
//! (`&&`, `||`, `|`, `;`, redirects, `cd`, subshells, environment prefixes and multi-line scripts)
//! execute safely inside the guest without touching the host. This module segments a shell command
//! into its constituent invocations so the hook can decide whether to claim it and the seed planner
//! can detect every toolchain invoked in the pipeline.

/// Why a shell command line cannot be parsed into command segments.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ShellError {
    /// No executable command words (empty or comments only).
    Empty,
    /// Unterminated single quote, double quote or trailing escape.
    UnclosedQuote,
}

/// One simple invocation inside a compound shell command.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Segment {
    /// Leading `NAME=VALUE` environment assignments before the command word.
    pub assignments: Vec<(String, String)>,
    /// The command word and its arguments, with redirections stripped and quotes unescaped.
    pub words: Vec<String>,
    /// Whether this segment had any I/O redirections (`>`, `<`, `2>&1`, `<<`, etc.).
    pub has_redirects: bool,
}

impl Segment {
    /// The effective executable words, skipping transparent wrapper prefixes like `env K=V`,
    /// `command`, `nohup` or `timeout`.
    pub fn effective_words(&self) -> Vec<&str> {
        let idx = effective_word_start_by(&self.words, String::as_str);
        self.words[idx..].iter().map(String::as_str).collect()
    }
}

fn effective_word_start_by<T>(words: &[T], as_str: impl Fn(&T) -> &str) -> usize {
    let mut idx = 0;
    while idx < words.len() {
        match as_str(&words[idx]) {
            "command" | "nohup" => {
                idx += 1;
                while idx < words.len() && as_str(&words[idx]).starts_with('-') {
                    idx += 1;
                }
            }
            "env" => {
                idx += 1;
                while idx < words.len() {
                    let cur = as_str(&words[idx]);
                    if cur == "--" {
                        idx += 1;
                        break;
                    }
                    if cur == "-u" || cur == "-C" || cur == "--chdir" || cur == "--unset" {
                        idx += 2;
                        continue;
                    }
                    if cur.starts_with('-') || is_assignment(cur) {
                        idx += 1;
                        continue;
                    }
                    break;
                }
            }
            "timeout" => {
                idx += 1;
                while idx < words.len() && as_str(&words[idx]).starts_with('-') {
                    let flag = as_str(&words[idx]);
                    idx += 1;
                    if matches!(flag, "-k" | "-s" | "--kill-after" | "--signal") {
                        idx += 1;
                    }
                }
                // Skip the duration argument itself.
                if idx < words.len() {
                    idx += 1;
                }
            }
            _ => break,
        }
    }
    idx.min(words.len())
}

/// Parses a POSIX shell command line (simple or compound) into its command segments.
///
/// Handles single/double quotes, backslash escapes, `#` comments, `&&`, `||`, `|`, `|&`, `;`, `&`,
/// newlines, subshells `( ... )`, brace groups `{ ... }`, redirections (`>`, `>>`, `2>&1`, `<`,
/// `<<<`, heredocs `<<EOF`), leading `VAR=VAL` assignments and shell control keywords.
pub fn parse_segments(command: &str) -> Result<Vec<Segment>, ShellError> {
    let tokens = tokenize_spanned(command)?;
    let mut segments = Vec::new();
    let mut current = Segment {
        assignments: Vec::new(),
        words: Vec::new(),
        has_redirects: false,
    };

    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            SpannedToken::Separator => {
                push_if_nonempty(&mut segments, &mut current);
                i += 1;
            }
            SpannedToken::Redirect { needs_target } => {
                current.has_redirects = true;
                i += 1;
                if *needs_target && i < tokens.len() {
                    if let SpannedToken::Word(_) = &tokens[i] {
                        i += 1;
                    }
                }
            }
            SpannedToken::Heredoc => {
                current.has_redirects = true;
                i += 1;
            }
            SpannedToken::Word(word) => {
                // Leading shell control keywords introduce a new command segment.
                if current.words.is_empty()
                    && current.assignments.is_empty()
                    && is_control_keyword(&word.text)
                {
                    i += 1;
                    continue;
                }
                if current.words.is_empty() {
                    if let Some((k, v)) = split_assignment(&word.text) {
                        current.assignments.push((k.to_string(), v.to_string()));
                        i += 1;
                        continue;
                    }
                }
                current.words.push(word.text.clone());
                i += 1;
            }
        }
    }
    push_if_nonempty(&mut segments, &mut current);

    if segments.is_empty() {
        return Err(ShellError::Empty);
    }
    Ok(segments)
}

fn push_if_nonempty(segments: &mut Vec<Segment>, current: &mut Segment) {
    if !current.words.is_empty() || !current.assignments.is_empty() {
        segments.push(std::mem::replace(
            current,
            Segment {
                assignments: Vec::new(),
                words: Vec::new(),
                has_redirects: false,
            },
        ));
    } else {
        current.has_redirects = false;
    }
}

fn is_control_keyword(word: &str) -> bool {
    matches!(
        word,
        "!" | "if" | "then" | "elif" | "else" | "fi" | "do" | "done" | "while" | "until" | "esac"
    )
}

fn is_assignment(word: &str) -> bool {
    split_assignment(word).is_some()
}

fn split_assignment(word: &str) -> Option<(&str, &str)> {
    let (name, value) = word.split_once('=')?;
    let mut chars = name.chars();
    let first = chars.next()?;
    if !(first.is_ascii_alphabetic() || first == '_') {
        return None;
    }
    if !chars.all(|c| c.is_ascii_alphanumeric() || c == '_') {
        return None;
    }
    Some((name, value))
}

fn scan_fd_prefix(bytes: &[u8], start: usize) -> usize {
    let mut j = start;
    while j < bytes.len() && bytes[j].is_ascii_digit() {
        j += 1;
    }
    j
}

fn skip_heredoc_body(input: &str, mut pos: usize, delim: &str, strip_tabs: bool) -> usize {
    let bytes = input.as_bytes();
    while pos < bytes.len() {
        let line_start = pos;
        while pos < bytes.len() && bytes[pos] != b'\n' {
            pos += 1;
        }
        let line = input[line_start..pos].trim_end_matches('\r');
        let trimmed = if strip_tabs {
            line.trim_start_matches('\t')
        } else {
            line
        };
        if pos < bytes.len() && bytes[pos] == b'\n' {
            pos += 1;
        }
        if trimmed == delim {
            break;
        }
    }
    pos
}

/// Unwraps a leading top-level `cd <dir> && <rest>` from a POSIX shell command line when `<dir>`
/// is a literal path (no parameter/command expansion, tilde, glob, or `cd -`).
///
/// Returns `Some((target_dir, rest_of_command))` when matched, or `None` for any other command
/// shape (including subshells like `(cd sub && cmd)`, `;` separators, or shell expansions).
pub fn strip_leading_cd(command: &str) -> Option<(String, String)> {
    let bytes = command.as_bytes();
    let len = bytes.len();
    let mut i = skip_leading_ws_and_comments(bytes, 0);
    if i >= len {
        return None;
    }

    let (first, next_i, first_expanded) = read_literal_word(command, i)?;
    if first != "cd" || first_expanded {
        return None;
    }
    i = skip_horizontal_ws(bytes, next_i);
    if i >= len {
        return None;
    }

    let (mut target, mut after_target, mut target_expanded) = read_literal_word(command, i)?;
    let mut saw_double_dash = false;
    if target == "--" && !target_expanded {
        saw_double_dash = true;
        i = skip_horizontal_ws(bytes, after_target);
        if i >= len {
            return None;
        }
        (target, after_target, target_expanded) = read_literal_word(command, i)?;
    }

    if target.is_empty() || target_expanded {
        return None;
    }
    if !saw_double_dash && target.starts_with('-') {
        return None;
    }

    i = skip_horizontal_ws(bytes, after_target);
    if i + 1 >= len || bytes[i] != b'&' || bytes[i + 1] != b'&' {
        return None;
    }
    if i + 2 < len && bytes[i + 2] == b'&' {
        return None;
    }
    i = skip_leading_ws_and_comments(bytes, i + 2);
    let rest = &command[i..];
    if rest.trim().is_empty() {
        return None;
    }
    Some((target, rest.to_string()))
}

fn skip_horizontal_ws(bytes: &[u8], mut i: usize) -> usize {
    while i < bytes.len() && matches!(bytes[i], b' ' | b'\t') {
        i += 1;
    }
    i
}

fn skip_leading_ws_and_comments(bytes: &[u8], mut i: usize) -> usize {
    let len = bytes.len();
    loop {
        while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r' | b'\n') {
            i += 1;
        }
        if i < len && bytes[i] == b'#' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        return i;
    }
}

/// Reads one non-empty shell word at `start`, returning `(word, next_index, has_expansion_or_glob)`.
/// Returns `None` if `start` is at an operator/redirection boundary or has an unclosed quote.
fn read_literal_word(input: &str, start: usize) -> Option<(String, usize, bool)> {
    let (word, next_i, expanded) = read_spanned_word(input, start).ok()?;
    (next_i > start).then_some((word, next_i, expanded))
}

/// Shell builtins, navigation helpers and text filters that are present in poet-sandbox's guest
/// Linux userland and safe alongside a claimed command in a compound pipeline (for example
/// `cd crates/foo && cargo test | tail -n 20`).
pub fn is_neutral_helper(program: &str) -> bool {
    let base = program.rsplit('/').next().unwrap_or(program);
    matches!(
        base,
        "cd" | "pwd"
            | "export"
            | "unset"
            | "set"
            | "env"
            | "true"
            | "false"
            | "test"
            | "["
            | "echo"
            | "printf"
            | "head"
            | "tail"
            | "grep"
            | "egrep"
            | "fgrep"
            | "sed"
            | "awk"
            | "cut"
            | "sort"
            | "uniq"
            | "wc"
            | "tr"
            | "tee"
            | "cat"
            | "xargs"
            | "mkdir"
            | "rm"
            | "cp"
            | "mv"
            | "touch"
            | "find"
            | "ls"
            | "sleep"
            | "timeout"
            | "chmod"
            | "basename"
            | "dirname"
            | "readlink"
            | "realpath"
            | "diff"
            | "cmp"
            | "sha256sum"
    )
}

/// Whether a [`TargetPathArg`] names a manifest file (such as `Cargo.toml`) or a directory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TargetPathKind {
    /// A manifest file whose parent directory is the project directory (`cargo --manifest-path`).
    ManifestFile,
    /// A project directory (`go <subcmd> -C`, `npm`/`pnpm` `--prefix`/`-C`/`--dir`, `yarn --cwd`,
    /// `uv --project`/`--directory`).
    Directory,
}

/// One explicit project or manifest path argument found inside a command segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TargetPathArg {
    /// Whether `value` names a manifest file or a directory.
    pub kind: TargetPathKind,
    /// Unquoted path value extracted from the command.
    pub value: String,
    /// Leading `flag=` prefix when flag and value share one shell word (empty otherwise).
    pub prefix: String,
    /// Inclusive start byte offset in the command string of the word to replace.
    pub start: usize,
    /// Exclusive end byte offset in the command string of the word to replace.
    pub end: usize,
}

/// Target path analysis for one command segment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SegmentTargets {
    /// First effective executable word of the segment (basename), when present.
    pub program: Option<String>,
    /// Literal explicit target-path arguments found in this segment.
    pub targets: Vec<TargetPathArg>,
    /// True if a target-path flag carried a shell expansion, tilde or glob and cannot be
    /// rewritten statically.
    pub has_non_literal_target: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct SpannedWord {
    text: String,
    start: usize,
    end: usize,
    literal: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum SpannedToken {
    Word(SpannedWord),
    Separator,
    Redirect { needs_target: bool },
    Heredoc,
}

/// Parses a POSIX shell command line and extracts any explicit project/manifest path arguments
/// (`cargo --manifest-path`, `go <subcmd> -C`, `npm`/`pnpm --prefix`/`-C`/`--dir`, `yarn --cwd`,
/// `uv --project`/`--directory`) together with their source byte spans for lossless rewriting.
pub fn extract_target_paths(command: &str) -> Result<Vec<SegmentTargets>, ShellError> {
    let tokens = tokenize_spanned(command)?;
    let mut segments: Vec<Vec<SpannedWord>> = Vec::new();
    let mut current: Vec<SpannedWord> = Vec::new();
    let mut i = 0;
    while i < tokens.len() {
        match &tokens[i] {
            SpannedToken::Separator => {
                if !current.is_empty() {
                    segments.push(std::mem::take(&mut current));
                }
                i += 1;
            }
            SpannedToken::Redirect { needs_target } => {
                i += 1;
                if *needs_target && i < tokens.len() {
                    if let SpannedToken::Word(_) = &tokens[i] {
                        i += 1;
                    }
                }
            }
            SpannedToken::Heredoc => {
                i += 1;
            }
            SpannedToken::Word(word) => {
                if current.is_empty()
                    && (is_control_keyword(&word.text) || is_assignment(&word.text))
                {
                    i += 1;
                    continue;
                }
                current.push(word.clone());
                i += 1;
            }
        }
    }
    if !current.is_empty() {
        segments.push(current);
    }

    let mut out = Vec::with_capacity(segments.len());
    for words in segments {
        let idx = effective_word_start_by(&words, |w| w.text.as_str());
        let eff = &words[idx..];
        let Some(first) = eff.first() else {
            out.push(SegmentTargets {
                program: None,
                targets: Vec::new(),
                has_non_literal_target: false,
            });
            continue;
        };
        let base = first
            .text
            .rsplit('/')
            .next()
            .unwrap_or(first.text.as_str())
            .to_string();
        let (targets, has_non_literal_target) = scan_program_target_paths(&base, &eff[1..]);
        out.push(SegmentTargets {
            program: Some(base),
            targets,
            has_non_literal_target,
        });
    }
    Ok(out)
}

fn scan_program_target_paths(program: &str, args: &[SpannedWord]) -> (Vec<TargetPathArg>, bool) {
    let spec: &[(&str, TargetPathKind)] = match program {
        "cargo" => &[("--manifest-path", TargetPathKind::ManifestFile)],
        "go" => &[("-C", TargetPathKind::Directory)],
        "npm" => &[("--prefix", TargetPathKind::Directory)],
        "pnpm" => &[
            ("--prefix", TargetPathKind::Directory),
            ("-C", TargetPathKind::Directory),
            ("--dir", TargetPathKind::Directory),
        ],
        "yarn" => &[("--cwd", TargetPathKind::Directory)],
        "uv" => &[
            ("--project", TargetPathKind::Directory),
            ("--directory", TargetPathKind::Directory),
        ],
        _ => return (Vec::new(), false),
    };

    let mut targets = Vec::new();
    let mut non_literal = false;
    let mut i = 0;
    while i < args.len() {
        let word = &args[i];
        if word.text == "--" {
            break;
        }
        let mut matched = false;
        for &(flag, kind) in spec {
            if word.text == flag {
                if let Some(val) = args.get(i + 1) {
                    if val.literal && !val.text.is_empty() {
                        targets.push(TargetPathArg {
                            kind,
                            value: val.text.clone(),
                            prefix: String::new(),
                            start: val.start,
                            end: val.end,
                        });
                    } else {
                        non_literal = true;
                    }
                    i += 2;
                    matched = true;
                    break;
                }
            } else if let Some(rest) = word
                .text
                .strip_prefix(flag)
                .and_then(|s| s.strip_prefix('='))
            {
                if word.literal && !rest.is_empty() {
                    targets.push(TargetPathArg {
                        kind,
                        value: rest.to_string(),
                        prefix: format!("{flag}="),
                        start: word.start,
                        end: word.end,
                    });
                } else {
                    non_literal = true;
                }
                i += 1;
                matched = true;
                break;
            }
        }
        if !matched {
            i += 1;
        }
    }
    (targets, non_literal)
}

/// Applies non-overlapping byte-range replacements to `command`, preserving all untouched shell
/// syntax, quotes, pipes, redirects and comments.
pub fn rewrite_spans(command: &str, replacements: &[(usize, usize, String)]) -> String {
    if replacements.is_empty() {
        return command.to_string();
    }
    let mut sorted = replacements.to_vec();
    sorted.sort_by_key(|(start, _, _)| *start);
    let mut out = String::with_capacity(command.len());
    let mut cursor = 0;
    for (start, end, replacement) in sorted {
        if start < cursor || end > command.len() || start > end {
            continue;
        }
        out.push_str(&command[cursor..start]);
        out.push_str(&replacement);
        cursor = end;
    }
    out.push_str(&command[cursor..]);
    out
}

/// Quotes a word only when it contains whitespace or shell metacharacters.
pub fn quote_if_needed(word: &str) -> String {
    if !word.is_empty()
        && word.bytes().all(|b| {
            b.is_ascii_alphanumeric()
                || matches!(
                    b,
                    b'-' | b'_' | b'.' | b'/' | b':' | b'=' | b'+' | b'@' | b','
                )
        })
    {
        word.to_string()
    } else {
        shell_quote(word)
    }
}

fn tokenize_spanned(input: &str) -> Result<Vec<SpannedToken>, ShellError> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = 0;
    let mut tokens = Vec::new();
    let mut pending_heredocs: Vec<(String, bool)> = Vec::new();

    while i < len {
        while i < len && matches!(bytes[i], b' ' | b'\t' | b'\r') {
            i += 1;
        }
        if i >= len {
            break;
        }
        if bytes[i] == b'\n' {
            tokens.push(SpannedToken::Separator);
            i += 1;
            if !pending_heredocs.is_empty() {
                let docs = std::mem::take(&mut pending_heredocs);
                for (delim, strip_tabs) in docs {
                    i = skip_heredoc_body(input, i, &delim, strip_tabs);
                }
            }
            continue;
        }
        if bytes[i] == b'#' {
            while i < len && bytes[i] != b'\n' {
                i += 1;
            }
            continue;
        }
        if matches!(bytes[i], b';' | b'(' | b')' | b'{' | b'}') {
            if matches!(bytes[i], b'{' | b'}') {
                let next_is_boundary = i + 1 >= len
                    || matches!(
                        bytes[i + 1],
                        b' ' | b'\t' | b'\n' | b'\r' | b';' | b'&' | b'|' | b')'
                    );
                if next_is_boundary {
                    tokens.push(SpannedToken::Separator);
                    i += 1;
                    continue;
                }
            } else {
                tokens.push(SpannedToken::Separator);
                i += 1;
                if bytes[i - 1] == b';' && i < len && bytes[i] == b';' {
                    i += 1;
                }
                continue;
            }
        }
        if bytes[i] == b'&' {
            if i + 1 < len && bytes[i + 1] == b'>' {
                i += 2;
                if i < len && bytes[i] == b'>' {
                    i += 1;
                }
                tokens.push(SpannedToken::Redirect { needs_target: true });
                continue;
            }
            tokens.push(SpannedToken::Separator);
            i += 1;
            if i < len && bytes[i] == b'&' {
                i += 1;
            }
            continue;
        }
        if bytes[i] == b'|' {
            tokens.push(SpannedToken::Separator);
            i += 1;
            if i < len && matches!(bytes[i], b'|' | b'&') {
                i += 1;
            }
            continue;
        }
        let fd_end = scan_fd_prefix(bytes, i);
        if fd_end < len && matches!(bytes[fd_end], b'<' | b'>') {
            i = fd_end;
            let op = bytes[i];
            i += 1;
            if op == b'<' && i < len && bytes[i] == b'<' {
                i += 1;
                if i < len && bytes[i] == b'<' {
                    i += 1;
                    tokens.push(SpannedToken::Redirect { needs_target: true });
                    continue;
                }
                let strip_tabs = if i < len && bytes[i] == b'-' {
                    i += 1;
                    true
                } else {
                    false
                };
                while i < len && matches!(bytes[i], b' ' | b'\t') {
                    i += 1;
                }
                let (delim, next_i, _) = read_spanned_word(input, i)?;
                i = next_i;
                pending_heredocs.push((delim, strip_tabs));
                tokens.push(SpannedToken::Heredoc);
                continue;
            }
            if i < len && matches!(bytes[i], b'>' | b'|' | b'&') {
                let second = bytes[i];
                i += 1;
                if second == b'&' {
                    let has_attached = i < len
                        && !matches!(
                            bytes[i],
                            b' ' | b'\t' | b'\n' | b'\r' | b';' | b'&' | b'|' | b'<' | b'>' | b')'
                        );
                    if has_attached {
                        let (_, next_i, _) = read_spanned_word(input, i)?;
                        i = next_i;
                        tokens.push(SpannedToken::Redirect {
                            needs_target: false,
                        });
                    } else {
                        tokens.push(SpannedToken::Redirect { needs_target: true });
                    }
                    continue;
                }
            }
            tokens.push(SpannedToken::Redirect { needs_target: true });
            continue;
        }
        let start = i;
        let (text, next_i, expanded) = read_spanned_word(input, start)?;
        i = next_i;
        tokens.push(SpannedToken::Word(SpannedWord {
            text,
            start,
            end: next_i,
            literal: !expanded,
        }));
    }
    Ok(tokens)
}

fn read_spanned_word(input: &str, start: usize) -> Result<(String, usize, bool), ShellError> {
    let bytes = input.as_bytes();
    let len = bytes.len();
    let mut i = start;
    let mut out = String::new();
    let mut expanded = false;
    let mut consumed = false;

    while i < len {
        let b = bytes[i];
        match b {
            b' ' | b'\t' | b'\n' | b'\r' | b';' | b'&' | b'|' | b'<' | b'>' | b'(' | b')' => {
                break;
            }
            b'\'' => {
                consumed = true;
                i += 1;
                let quote_start = i;
                while i < len && bytes[i] != b'\'' {
                    i += 1;
                }
                if i >= len {
                    return Err(ShellError::UnclosedQuote);
                }
                out.push_str(&input[quote_start..i]);
                i += 1;
            }
            b'"' => {
                consumed = true;
                i += 1;
                while i < len && bytes[i] != b'"' {
                    if bytes[i] == b'\\' {
                        i += 1;
                        if i >= len {
                            return Err(ShellError::UnclosedQuote);
                        }
                        match bytes[i] {
                            b'\n' => i += 1,
                            b'"' | b'\\' | b'$' | b'`' => {
                                out.push(bytes[i] as char);
                                i += 1;
                            }
                            _ => {
                                out.push('\\');
                                let ch = input[i..]
                                    .chars()
                                    .next()
                                    .expect("i < len on UTF-8 boundary");
                                out.push(ch);
                                i += ch.len_utf8();
                            }
                        }
                    } else {
                        if matches!(bytes[i], b'$' | b'`') {
                            expanded = true;
                        }
                        let ch = input[i..]
                            .chars()
                            .next()
                            .expect("i < len on UTF-8 boundary");
                        out.push(ch);
                        i += ch.len_utf8();
                    }
                }
                if i >= len {
                    return Err(ShellError::UnclosedQuote);
                }
                i += 1;
            }
            b'\\' => {
                consumed = true;
                i += 1;
                if i >= len {
                    return Err(ShellError::UnclosedQuote);
                }
                if bytes[i] == b'\n' {
                    i += 1;
                } else {
                    let ch = input[i..]
                        .chars()
                        .next()
                        .expect("i < len on UTF-8 boundary");
                    out.push(ch);
                    i += ch.len_utf8();
                }
            }
            _ => {
                if !consumed && b == b'~' {
                    expanded = true;
                }
                if matches!(b, b'$' | b'`' | b'*' | b'?' | b'[') {
                    expanded = true;
                }
                consumed = true;
                let ch = input[i..]
                    .chars()
                    .next()
                    .expect("i < len on UTF-8 boundary");
                out.push(ch);
                i += ch.len_utf8();
            }
        }
    }

    Ok((out, i, expanded))
}

/// Quotes a word for a POSIX shell so it passes verbatim.
pub fn shell_quote(word: &str) -> String {
    format!("'{}'", word.replace('\'', r"'\''"))
}

/// Joins CLI command arguments into a single `sh -c` script.
///
/// A single argument is passed verbatim so compound scripts like
/// `poet-sandbox exec -- "cd sub && cargo test | tail -n 20"` run as written. Multiple arguments are
/// joined into a shell command line, quoting any argument that contains shell metacharacters or
/// whitespace.
pub fn join_command_args(args: &[String]) -> String {
    if args.len() == 1 {
        return args[0].clone();
    }
    args.iter()
        .map(|arg| quote_if_needed(arg))
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_compound_pipelines_redirects_cd_and_env_assignments() {
        let segs = parse_segments(
            "cd crates/foo && RUST_LOG=debug cargo test -p 'my pkg' > out.txt 2>&1 | tail -n 20; echo done",
        )
        .unwrap();
        assert_eq!(segs.len(), 4);
        assert_eq!(segs[0].words, vec!["cd", "crates/foo"]);
        assert_eq!(
            segs[1].assignments,
            vec![("RUST_LOG".into(), "debug".into())]
        );
        assert_eq!(segs[1].words, vec!["cargo", "test", "-p", "my pkg"]);
        assert!(segs[1].has_redirects);
        assert_eq!(segs[2].words, vec!["tail", "-n", "20"]);
        assert_eq!(segs[3].words, vec!["echo", "done"]);
    }

    #[test]
    fn parses_subshells_heredocs_and_comments() {
        let script = r#"
# run two checks
(cd a && go test ./...) && cat <<'EOF' > /tmp/note
not a command && rm -rf /
EOF
pytest -q
"#;
        let segs = parse_segments(script).unwrap();
        let names: Vec<Vec<&str>> = segs.iter().map(Segment::effective_words).collect();
        assert_eq!(
            names,
            vec![
                vec!["cd", "a"],
                vec!["go", "test", "./..."],
                vec!["cat"],
                vec!["pytest", "-q"],
            ]
        );
    }

    #[test]
    fn skips_env_and_timeout_wrappers() {
        let segs = parse_segments("env -u FOO BAR=1 timeout 30s cargo clippy --all").unwrap();
        assert_eq!(segs.len(), 1);
        assert_eq!(segs[0].effective_words(), vec!["cargo", "clippy", "--all"]);
    }

    #[test]
    fn rejects_empty_and_unclosed_quotes() {
        assert_eq!(
            parse_segments("   # only comment\n"),
            Err(ShellError::Empty)
        );
        assert_eq!(
            parse_segments("cargo test 'unclosed"),
            Err(ShellError::UnclosedQuote)
        );
        assert_eq!(
            parse_segments("cargo test \"unclosed"),
            Err(ShellError::UnclosedQuote)
        );
    }

    #[test]
    fn strips_leading_cd_for_literal_paths_only() {
        assert_eq!(
            strip_leading_cd("cd /abs/path/to/repo && cargo test && cargo clippy"),
            Some((
                "/abs/path/to/repo".into(),
                "cargo test && cargo clippy".into()
            ))
        );
        assert_eq!(
            strip_leading_cd("cd repos/spore/src && cargo test --offline"),
            Some(("repos/spore/src".into(), "cargo test --offline".into()))
        );
        assert_eq!(
            strip_leading_cd("cd 'my dir/sub' &&\n  cargo test"),
            Some(("my dir/sub".into(), "cargo test".into()))
        );
        assert_eq!(
            strip_leading_cd("cd -- -weird && cargo test"),
            Some(("-weird".into(), "cargo test".into()))
        );
        assert_eq!(
            strip_leading_cd("# comment\ncd sub && cargo test"),
            Some(("sub".into(), "cargo test".into()))
        );

        // Must NOT strip subshells, `;`, `||`, expansions, globs, tilde, `cd -`, or empty rest.
        for untouched in [
            "(cd sub && cargo test)",
            "cd sub; cargo test",
            "cd sub || cargo test",
            "cd - && cargo test",
            "cd && cargo test",
            "cd ~/repo && cargo test",
            "cd $REPO && cargo test",
            "cd \"$REPO/sub\" && cargo test",
            "cd $(pwd) && cargo test",
            "cd repos/* && cargo test",
            "cd sub extra && cargo test",
            "cd sub &&   ",
            "cargo test",
        ] {
            assert_eq!(strip_leading_cd(untouched), None, "for `{untouched}`");
        }
    }

    #[test]
    fn extracts_and_rewrites_explicit_target_path_flags() {
        let cmd = "cargo test --manifest-path 'my app/Cargo.toml' -- --manifest-path ignored/Cargo.toml && go test -C=sub/go ./...";
        let segs = extract_target_paths(cmd).unwrap();
        assert_eq!(segs.len(), 2);
        assert_eq!(segs[0].program.as_deref(), Some("cargo"));
        assert!(!segs[0].has_non_literal_target);
        assert_eq!(segs[0].targets.len(), 1);
        assert_eq!(segs[0].targets[0].kind, TargetPathKind::ManifestFile);
        assert_eq!(segs[0].targets[0].value, "my app/Cargo.toml");
        assert_eq!(segs[0].targets[0].prefix, "");

        assert_eq!(segs[1].program.as_deref(), Some("go"));
        assert!(!segs[1].has_non_literal_target);
        assert_eq!(segs[1].targets.len(), 1);
        assert_eq!(segs[1].targets[0].kind, TargetPathKind::Directory);
        assert_eq!(segs[1].targets[0].value, "sub/go");
        assert_eq!(segs[1].targets[0].prefix, "-C=");

        let rewritten = rewrite_spans(
            cmd,
            &[
                (
                    segs[0].targets[0].start,
                    segs[0].targets[0].end,
                    quote_if_needed("/work/my app/Cargo.toml"),
                ),
                (
                    segs[1].targets[0].start,
                    segs[1].targets[0].end,
                    format!("{}{}", segs[1].targets[0].prefix, quote_if_needed("/work")),
                ),
            ],
        );
        assert_eq!(
            rewritten,
            "cargo test --manifest-path '/work/my app/Cargo.toml' -- --manifest-path ignored/Cargo.toml && go test -C=/work ./..."
        );
    }

    #[test]
    fn flags_non_literal_target_paths_without_rewriting() {
        for cmd in [
            "cargo test --manifest-path $REPO/Cargo.toml",
            "cargo test --manifest-path=\"$REPO/Cargo.toml\"",
            "go test -C ~/repo ./...",
            "npm --prefix ./pkg* test",
        ] {
            let segs = extract_target_paths(cmd).unwrap();
            assert!(
                segs[0].has_non_literal_target,
                "expected non-literal target for `{cmd}`"
            );
            assert!(segs[0].targets.is_empty(), "for `{cmd}`");
        }
    }
}
