//! Git unified-diff patch filtering by reviewable file paths.

use std::collections::BTreeSet;
use std::io::{BufRead, Write};

/// Copies from a git patch only the file sections belonging to `paths`, returning any paths that
/// had no section in the input patch.
pub fn filter_patch(
    input: &mut dyn BufRead,
    output: &mut dyn Write,
    paths: &BTreeSet<String>,
) -> std::io::Result<BTreeSet<String>> {
    let mut missing = paths.clone();
    let mut keep = false;
    let mut line = Vec::new();
    loop {
        line.clear();
        if input.read_until(b'\n', &mut line)? == 0 {
            break;
        }
        if let Some(header) = line.strip_prefix(b"diff --git ") {
            keep = match diff_path(header) {
                Some(path) => missing.remove(&path) || paths.contains(&path),
                None => false,
            };
        }
        if keep {
            output.write_all(&line)?;
        }
    }
    Ok(missing)
}

fn diff_path(header: &[u8]) -> Option<String> {
    let header = header.strip_suffix(b"\n").unwrap_or(header);
    let side = if header.first() == Some(&b'"') {
        unquote(&header[1..])?
    } else {
        let n = header.len().checked_sub(5)?;
        if n % 2 != 0 {
            return None;
        }
        let (a, b) = header.split_at(2 + n / 2);
        if b.strip_prefix(b" b/")? != &a[2..] {
            return None;
        }
        a.to_vec()
    };
    String::from_utf8(side.strip_prefix(b"a/")?.to_vec()).ok()
}

fn unquote(text: &[u8]) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut bytes = text.iter().copied();
    while let Some(b) = bytes.next() {
        match b {
            b'"' => return Some(out),
            b'\\' => {
                let e = bytes.next()?;
                out.push(match e {
                    b'a' => 7,
                    b'b' => 8,
                    b't' => b'\t',
                    b'n' => b'\n',
                    b'v' => 11,
                    b'f' => 12,
                    b'r' => b'\r',
                    b'0'..=b'7' => {
                        let (d2, d3) = (bytes.next()?, bytes.next()?);
                        let digit = |d: u8| (b'0'..=b'7').contains(&d).then(|| u32::from(d - b'0'));
                        u8::try_from(digit(e)? * 64 + digit(d2)? * 8 + digit(d3)?).ok()?
                    }
                    other => other,
                });
            }
            other => out.push(other),
        }
    }
    None
}
