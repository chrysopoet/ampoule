use std::collections::BTreeSet;
use std::io::Cursor;
use std::process::Command;

use poet_sandbox_hook::seed::{plan_for_language, Language};
use poet_sandbox_hook::shell::parse_segments;
use poet_sandbox_hook::{filter_patch, shell_quote};
use proptest::prelude::*;

proptest! {
    #[test]
    fn shell_quote_round_trips_arbitrary_utf8_without_nul(s in "[^\0]{0,64}") {
        let quoted = shell_quote(&s);
        let out = Command::new("sh")
            .args(["-c", &format!("printf '%s' {quoted}")])
            .output()
            .expect("sh");
        prop_assert!(out.status.success());
        prop_assert_eq!(String::from_utf8(out.stdout).unwrap(), s);
    }

    #[test]
    fn parse_segments_never_panics_on_arbitrary_input(s in ".{0,128}") {
        let _ = parse_segments(&s);
    }

    #[test]
    fn filter_patch_keeps_only_requested_paths(
        keep in "[a-z]{1,8}/[a-z]{1,8}\\.rs",
        drop_path in "[a-z]{1,8}/[a-z]{1,8}\\.log",
    ) {
        let raw = format!(
            "diff --git a/{keep} b/{keep}\n--- a/{keep}\n+++ b/{keep}\n+ok\n\
             diff --git a/{drop_path} b/{drop_path}\n--- a/{drop_path}\n+++ b/{drop_path}\n+ignored\n"
        );
        let mut out = Vec::new();
        let missing = filter_patch(
            &mut Cursor::new(raw.as_bytes()),
            &mut out,
            &BTreeSet::from([keep.clone()]),
        )
        .unwrap();
        let filtered = String::from_utf8(out).unwrap();
        prop_assert!(missing.is_empty());
        prop_assert!(filtered.contains(&keep));
        prop_assert!(!filtered.contains(&drop_path));
    }

    #[test]
    fn seed_key_changes_when_lockfile_bytes_change(
        a in "[a-z0-9]{1,32}",
        b in "[a-z0-9]{1,32}",
    ) {
        prop_assume!(a != b);
        let root = std::path::Path::new("/repo");
        let files = vec!["Cargo.toml".to_string(), "Cargo.lock".to_string()];
        let lock_a = format!(
            "version = 3\n[[package]]\nname = \"dep\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"{a}\"\n"
        );
        let lock_b = format!(
            "version = 3\n[[package]]\nname = \"dep\"\nversion = \"1.0.0\"\nsource = \"registry+https://github.com/rust-lang/crates.io-index\"\nchecksum = \"{b}\"\n"
        );
        let plan_a = plan_for_language::<()>(
            Language::Rust,
            root,
            &files,
            None,
            |p| Ok((p.ends_with("Cargo.lock")).then(|| lock_a.as_bytes().to_vec())),
        )
        .unwrap()
        .unwrap();
        let plan_b = plan_for_language::<()>(
            Language::Rust,
            root,
            &files,
            None,
            |p| Ok((p.ends_with("Cargo.lock")).then(|| lock_b.as_bytes().to_vec())),
        )
        .unwrap()
        .unwrap();
        prop_assert_ne!(plan_a.key, plan_b.key);
    }
}
