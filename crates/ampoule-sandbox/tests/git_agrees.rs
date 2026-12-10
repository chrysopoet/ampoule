//! The core's ignore rules give git's answers (ADR 0022). Each case is a project of ignore files and
//! files; git lists the files it ignores, with the user's own configuration left out, and the core
//! must find the same. It needs `git` on the machine. Unix only: the Wine test image's `git` is the
//! Linux program, which Wine cannot run (ADR 0081, decision 2).

#![cfg(unix)]

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use ampoule_sandbox::{IgnoreFile, IgnoreRules};

/// The ignore files of a case, by the folder they are in (`""` for the project), and its files.
struct Case {
    ignore: &'static [(&'static str, &'static str)],
    exclude: &'static str,
    files: &'static [&'static str],
}

const CASES: &[Case] = &[
    Case {
        ignore: &[("", "target/\n*.log\n!keep.log\n")],
        exclude: "",
        files: &[
            "src/main.rs",
            "target/debug/app",
            "a.log",
            "keep.log",
            "sub/b.log",
            "src/target",
        ],
    },
    Case {
        ignore: &[
            ("", "/build\nnode_modules\n"),
            ("web", "dist/\n!dist/\n*.map\n"),
        ],
        exclude: "*.tmp\n",
        files: &[
            "build/x",
            "web/build/y",
            "web/node_modules/a/b.js",
            "node_modules/c",
            "web/dist/app.js",
            "web/app.js.map",
            "x.tmp",
            "web/z.tmp",
            "README.md",
        ],
    },
    Case {
        ignore: &[("", "a/**/b\n**/cache/\ndoc/*.txt\n[Tt]emp*\n?.o\n")],
        exclude: "",
        files: &[
            "a/b",
            "a/x/y/b",
            "a/c",
            "x/cache/f",
            "cache/g",
            "doc/n.txt",
            "doc/sub/n.txt",
            "Temp1",
            "temp2",
            "x/Temp3",
            "a.o",
            "ab.o",
        ],
    },
    Case {
        ignore: &[("", "logs/*\n!logs/.keep\n"), ("logs", "")],
        exclude: "",
        files: &["logs/a", "logs/.keep", "logs/sub/b"],
    },
    Case {
        ignore: &[("", "# comment\n\\#lit\n*.bak   \nspace\\ \n")],
        exclude: "",
        files: &["#lit", "x.bak", "space ", "space", "# comment"],
    },
];

fn git(dir: &Path, args: &[&str]) -> String {
    let output = Command::new("git")
        .args(args)
        .current_dir(dir)
        .env("GIT_CONFIG_GLOBAL", "/dev/null")
        .env("GIT_CONFIG_NOSYSTEM", "1")
        .output()
        .expect("git runs");
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn the_core_ignores_what_git_ignores() {
    for (number, case) in CASES.iter().enumerate() {
        let scratch = tempfile::tempdir().unwrap();
        let root = scratch.path();
        git(root, &["init", "-q"]);
        let mut files = vec![IgnoreFile {
            dir: PathBuf::new(),
            text: case.exclude.to_string(),
        }];
        fs::write(root.join(".git/info/exclude"), case.exclude).unwrap();
        for (dir, text) in case.ignore {
            fs::create_dir_all(root.join(dir)).unwrap();
            fs::write(root.join(dir).join(".gitignore"), text).unwrap();
            files.push(IgnoreFile {
                dir: PathBuf::from(dir),
                text: text.to_string(),
            });
        }
        for file in case.files {
            let path = root.join(file);
            fs::create_dir_all(path.parent().unwrap()).unwrap();
            fs::write(path, "x").unwrap();
        }
        let by_git: BTreeSet<String> = git(
            root,
            &[
                "ls-files",
                "--others",
                "--ignored",
                "--exclude-standard",
                "-z",
            ],
        )
        .split('\0')
        .filter(|path| !path.is_empty())
        .map(str::to_string)
        .collect();
        let rules = IgnoreRules::new(&files, &[]);
        // Every file of the project, the ignore files too, which an ignore rule can cover.
        let every: Vec<String> = case
            .files
            .iter()
            .map(|file| file.to_string())
            .chain(case.ignore.iter().map(|(dir, _)| {
                Path::new(dir)
                    .join(".gitignore")
                    .to_string_lossy()
                    .into_owned()
            }))
            .collect();
        let by_core: BTreeSet<String> = every
            .into_iter()
            .filter(|file| rules.ignores(Path::new(file), ampoule_sandbox::Kind::File))
            .collect();
        assert_eq!(by_core, by_git, "case {number}");
    }
}
