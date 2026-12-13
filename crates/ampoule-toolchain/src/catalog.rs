//! The catalog of packs (ADR 0027): `part TOOL VERSION ARCH LAYOUT URL SHA256` lines, and one
//! `tree TOOL VERSION ARCH DIGEST` line for each pack.

use crate::{ToolchainError, ToolchainRef};

/// How a part's archive becomes files of the pack.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Layout {
    /// The archive has one top folder, whose content goes into the pack.
    Top,
    /// A Rust component installer: the files its `manifest.in` lists go where its `install.sh`
    /// would put them. The script is never run.
    Rust,
    /// A whole root, as the guest image is (ADR 0028): no top folder, and links may be absolute,
    /// since they are resolved in the guest; unpacking never follows a link either way.
    Root,
    /// A Wolfi package (an `apk`, ADR 0039): gzip members that are one tar, of which the entries
    /// whose names begin with a dot (the signature, `.PKGINFO` and the install scripts) are not
    /// files of the pack and are skipped, never run. Its files are written where the package says,
    /// absolute links kept as in a root; several parts make one tree.
    Apk,
}

/// One download of a pack.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part {
    /// How it is laid out.
    pub layout: Layout,
    /// Where it is fetched from.
    pub url: String,
    /// The SHA-256 of the download, as the vendor publishes it.
    pub sha256: String,
}

/// A script the store writes into a pack after its parts (ADR 0039).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Script {
    /// Where in the pack, such as `bin/cc`.
    pub path: String,
    /// Which script: one `ampoule-toolchain` has.
    pub name: String,
}

/// A pack the catalog can fetch: one tool, one version, one architecture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pack {
    /// The tool, as a policy names it.
    pub tool: String,
    /// The exact version.
    pub version: String,
    /// The architecture, as the image's lock names it (`aarch64`, `x86_64`).
    pub arch: String,
    /// The downloads, in order.
    pub parts: Vec<Part>,
    /// The scripts written after the parts.
    pub scripts: Vec<Script>,
    /// Paths, relative to the pack's root, that unpacking does not write: a file, or a folder and
    /// all it holds. Each is a reviewed omission, such as a file whose name differs from another's
    /// only in case, which a case-insensitive file system cannot hold beside it (ADR 0039). What
    /// is left is the tree, and its digest counts only that.
    pub omits: Vec<String>,
    /// The digest of the assembled tree (ADR pmz3).
    pub tree: String,
    /// Whether the pack's rows were resolved on this machine and pinned in a lock (ADR 0036), and
    /// not reviewed and shipped with this build. A catalog read from text has none that is.
    pub resolved: bool,
}

impl Pack {
    /// The pack's rows in the catalog's own text: its `part` lines, its `script` lines and its
    /// `tree` line. [`Catalog::parse`] reads them back.
    pub fn lines(&self) -> String {
        let (tool, version, arch) = (&self.tool, &self.version, &self.arch);
        let mut text = String::new();
        for part in &self.parts {
            let layout = match part.layout {
                Layout::Top => "top",
                Layout::Rust => "rust",
                Layout::Root => "root",
                Layout::Apk => "apk",
            };
            text.push_str(&format!(
                "part {tool} {version} {arch} {layout} {} {}\n",
                part.url, part.sha256
            ));
        }
        for script in &self.scripts {
            text.push_str(&format!(
                "script {tool} {version} {arch} {} {}\n",
                script.path, script.name
            ));
        }
        for omit in &self.omits {
            text.push_str(&format!("omit {tool} {version} {arch} {omit}\n"));
        }
        text.push_str(&format!("tree {tool} {version} {arch} {}\n", self.tree));
        text
    }

    /// Whether `other` names the same pack, with the same parts, scripts and tree: what the lock
    /// must hold for a pack that the shipped catalog has (ADR 0036).
    fn same_rows(&self, other: &Pack) -> bool {
        self.parts == other.parts
            && self.scripts == other.scripts
            && self.omits == other.omits
            && self.tree == other.tree
    }
}

/// The catalog.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Catalog {
    packs: Vec<Pack>,
}

/// The catalog this build of ampoule ships with.
const BUILTIN: &str = include_str!("../../../toolchains/catalog");

fn is_hex64(text: &str) -> bool {
    text.len() == 64
        && text
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

impl Catalog {
    /// The catalog this build ships with. A test checks that it reads.
    pub fn builtin() -> Result<Catalog, ToolchainError> {
        Catalog::parse(BUILTIN)
    }

    /// Reads a catalog. A line of an unknown kind, a field that is not valid, two `tree` lines for
    /// one pack, or a pack without its `tree` or without parts, is refused with its line.
    pub fn parse(text: &str) -> Result<Catalog, ToolchainError> {
        let mut packs: Vec<Pack> = vec![];
        let mut first_line: Vec<usize> = vec![];
        for (index, line) in text.lines().enumerate() {
            let number = index + 1;
            let bad = |reason: &str| ToolchainError::CatalogInvalid {
                line: number,
                reason: reason.to_string(),
            };
            let line = line.trim();
            if line.is_empty() || line.starts_with('#') {
                continue;
            }
            let fields: Vec<&str> = line.split_whitespace().collect();
            let (kind, rest) = fields.split_first().expect("a line that is not blank");
            let key = |rest: &[&str]| -> Result<(String, String, String), ToolchainError> {
                let reference = format!("{}@{}", rest[0], rest[1]);
                ToolchainRef::parse(&reference).map_err(|_| bad("not a tool and a version"))?;
                if !matches!(rest[2], "aarch64" | "x86_64") {
                    return Err(bad("not an architecture"));
                }
                Ok((rest[0].into(), rest[1].into(), rest[2].into()))
            };
            let mut entry = |tool: String, version: String, arch: String| -> usize {
                match packs
                    .iter()
                    .position(|p| p.tool == tool && p.version == version && p.arch == arch)
                {
                    Some(at) => at,
                    None => {
                        packs.push(Pack {
                            tool,
                            version,
                            arch,
                            parts: vec![],
                            scripts: vec![],
                            omits: vec![],
                            tree: String::new(),
                            resolved: false,
                        });
                        first_line.push(number);
                        packs.len() - 1
                    }
                }
            };
            match (*kind, rest.len()) {
                ("part", 6) => {
                    let (tool, version, arch) = key(rest)?;
                    let layout = match rest[3] {
                        "top" => Layout::Top,
                        "rust" => Layout::Rust,
                        "root" => Layout::Root,
                        "apk" => Layout::Apk,
                        _ => return Err(bad("not a layout: top, rust, root or apk")),
                    };
                    if !rest[4].starts_with("https://") {
                        return Err(bad("a URL that is not https"));
                    }
                    if !is_hex64(rest[5]) {
                        return Err(bad("not a SHA-256"));
                    }
                    let at = entry(tool, version, arch);
                    packs[at].parts.push(Part {
                        layout,
                        url: rest[4].into(),
                        sha256: rest[5].into(),
                    });
                }
                ("tree", 4) => {
                    let (tool, version, arch) = key(rest)?;
                    if !is_hex64(rest[3]) {
                        return Err(bad("not a tree digest"));
                    }
                    let at = entry(tool, version, arch);
                    if !packs[at].tree.is_empty() {
                        return Err(bad("a second tree for one pack"));
                    }
                    packs[at].tree = rest[3].into();
                }
                ("script", 5) => {
                    let (tool, version, arch) = key(rest)?;
                    let path = rest[3];
                    let plain = !path.starts_with('/')
                        && path
                            .split('/')
                            .all(|n| !n.is_empty() && n != "." && n != "..");
                    if !plain {
                        return Err(bad("a script path that is not a plain relative path"));
                    }
                    if !crate::scripts::known(rest[4]) {
                        return Err(bad("not a script ampoule has"));
                    }
                    let at = entry(tool, version, arch);
                    packs[at].scripts.push(Script {
                        path: path.into(),
                        name: rest[4].into(),
                    });
                }
                ("omit", 4) => {
                    let (tool, version, arch) = key(rest)?;
                    let path = rest[3];
                    let plain = !path.starts_with('/')
                        && path
                            .split('/')
                            .all(|n| !n.is_empty() && n != "." && n != "..");
                    if !plain {
                        return Err(bad("an omitted path that is not a plain relative path"));
                    }
                    let at = entry(tool, version, arch);
                    packs[at].omits.push(path.into());
                }
                ("part" | "tree" | "script" | "omit", _) => {
                    return Err(bad("the wrong number of fields"))
                }
                _ => return Err(bad("not a kind: part, script, omit or tree")),
            }
        }
        for (pack, line) in packs.iter().zip(first_line) {
            if pack.tree.is_empty() || pack.parts.is_empty() {
                return Err(ToolchainError::CatalogInvalid {
                    line,
                    reason: format!(
                        "{}@{} for {} needs its parts and its tree",
                        pack.tool, pack.version, pack.arch
                    ),
                });
            }
        }
        Ok(Catalog { packs })
    }

    /// This catalog with the packs of `lock` added (ADR 0036): a pack the catalog does not have is
    /// added, marked as resolved on this machine; a pack it has, with the same rows, stays as it is,
    /// reviewed; a pack it has with other rows is [`ToolchainError::LockConflict`].
    pub fn with_lock(&self, lock: &Catalog) -> Result<Catalog, ToolchainError> {
        let mut merged = self.clone();
        for pack in &lock.packs {
            let same_key =
                |p: &Pack| p.tool == pack.tool && p.version == pack.version && p.arch == pack.arch;
            match merged.packs.iter().find(|p| same_key(p)) {
                Some(shipped) if shipped.same_rows(pack) => {}
                Some(_) => {
                    return Err(ToolchainError::LockConflict {
                        reference: format!("{}@{}", pack.tool, pack.version),
                        arch: pack.arch.clone(),
                    })
                }
                None => merged.packs.push(Pack {
                    resolved: true,
                    ..pack.clone()
                }),
            }
        }
        Ok(merged)
    }

    /// Puts `pack` in the catalog, in place of the pack of the same tool, version and architecture.
    pub fn insert(&mut self, pack: Pack) {
        self.packs
            .retain(|p| !(p.tool == pack.tool && p.version == pack.version && p.arch == pack.arch));
        self.packs.push(pack);
    }

    /// The catalog as text, its packs ordered by tool, version and architecture: the same catalog
    /// gives the same text.
    pub fn render(&self) -> String {
        let mut packs: Vec<&Pack> = self.packs.iter().collect();
        packs.sort_by(|a, b| (&a.tool, &a.version, &a.arch).cmp(&(&b.tool, &b.version, &b.arch)));
        packs.iter().map(|pack| pack.lines()).collect()
    }

    /// The pack of `reference` for `arch`, or [`ToolchainError::Unknown`].
    pub fn find(&self, reference: &ToolchainRef, arch: &str) -> Result<&Pack, ToolchainError> {
        self.packs
            .iter()
            .find(|p| p.tool == reference.tool && p.version == reference.version && p.arch == arch)
            .ok_or_else(|| ToolchainError::Unknown {
                reference: reference.to_string(),
                arch: arch.to_string(),
            })
    }

    /// Every pack, in the catalog's order.
    pub fn packs(&self) -> &[Pack] {
        &self.packs
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHA: &str = "0000000000000000000000000000000000000000000000000000000000000000";

    #[test]
    fn the_builtin_catalog_reads() {
        let catalog = Catalog::builtin().unwrap();
        assert!(!catalog.packs().is_empty());
    }

    #[test]
    fn a_pack_has_its_parts_and_its_tree() {
        let text = format!(
            "# a comment\npart rust 1.0.0 aarch64 rust https://x/a.tar.gz {SHA}\npart rust 1.0.0 aarch64 rust https://x/b.tar.gz {SHA}\ntree rust 1.0.0 aarch64 {SHA}\n"
        );
        let catalog = Catalog::parse(&text).unwrap();
        let pack = catalog
            .find(&ToolchainRef::parse("rust@1.0.0").unwrap(), "aarch64")
            .unwrap();
        assert_eq!(pack.parts.len(), 2);
        assert_eq!(pack.parts[0].layout, Layout::Rust);
        let unknown = catalog
            .find(&ToolchainRef::parse("rust@1.0.0").unwrap(), "x86_64")
            .unwrap_err();
        assert_eq!(unknown.code(), "toolchain_unknown");
    }

    #[test]
    fn a_script_line_names_a_script_ampoule_has_at_a_plain_path() {
        let text = format!(
            "part gcc 1.0 aarch64 apk https://x/g.apk {SHA}\nscript gcc 1.0 aarch64 bin/cc gcc-cc\ntree gcc 1.0 aarch64 {SHA}\n"
        );
        let catalog = Catalog::parse(&text).unwrap();
        assert_eq!(catalog.packs()[0].scripts[0].path, "bin/cc");
        for bad in ["bin/cc nothing", "/bin/cc gcc-cc", "bin/../cc gcc-cc"] {
            let text = format!(
                "part gcc 1.0 aarch64 apk https://x/g.apk {SHA}\nscript gcc 1.0 aarch64 {bad}\ntree gcc 1.0 aarch64 {SHA}\n"
            );
            assert!(Catalog::parse(&text).is_err(), "{bad}");
        }
    }

    #[test]
    fn each_bad_line_is_refused_with_its_number() {
        for (text, line) in [
            ("surprise a b c\n".to_string(), 1),
            (format!("part go 1 aarch64 top http://x/a {SHA}\ntree go 1 aarch64 {SHA}\n"), 1),
            (format!("part go 1 aarch64 zip https://x/a {SHA}\n"), 1),
            (format!("part go 1 arm https://x/a top {SHA}\n"), 1),
            ("\npart go 1 aarch64 top https://x/a beef\n".to_string(), 2),
            (format!("part go 1 aarch64 top https://x/a {SHA}\n"), 1),
            (format!("tree go 1 aarch64 {SHA}\n"), 1),
            (format!("part go 1 aarch64 top https://x/a {SHA}\ntree go 1 aarch64 {SHA}\ntree go 1 aarch64 {SHA}\n"), 3),
            (format!("part GO 1 aarch64 top https://x/a {SHA}\n"), 1),
        ] {
            match Catalog::parse(&text) {
                Err(ToolchainError::CatalogInvalid { line: got, .. }) => {
                    assert_eq!(got, line, "{text}")
                }
                other => panic!("{text}: {other:?}"),
            }
        }
    }

    #[test]
    fn an_apk_part_and_an_omitted_path_read_and_write_back() {
        let text = format!(
            "part gcc 1.0 aarch64 apk https://x/g.apk {SHA}\nscript gcc 1.0 aarch64 bin/cc gcc-cc\nomit gcc 1.0 aarch64 usr/include/linux/netfilter/xt_MARK.h\ntree gcc 1.0 aarch64 {SHA}\n"
        );
        let catalog = Catalog::parse(&text).unwrap();
        let pack = &catalog.packs()[0];
        assert_eq!(pack.parts[0].layout, Layout::Apk);
        assert_eq!(pack.omits, ["usr/include/linux/netfilter/xt_MARK.h"]);
        assert_eq!(Catalog::parse(&pack.lines()).unwrap(), catalog);
    }

    #[test]
    fn an_omitted_path_must_be_a_plain_relative_path() {
        for bad in ["/usr/x", "usr/../x", "usr//x", "."] {
            let text = format!(
                "part gcc 1.0 aarch64 apk https://x/g.apk {SHA}\nomit gcc 1.0 aarch64 {bad}\ntree gcc 1.0 aarch64 {SHA}\n"
            );
            assert!(Catalog::parse(&text).is_err(), "{bad}");
        }
    }

    #[test]
    fn the_shipped_gcc_pack_is_wolfis_packages_with_its_scripts() {
        let catalog = Catalog::builtin().unwrap();
        let pack = catalog
            .find(&ToolchainRef::parse("gcc@16.2.0").unwrap(), "aarch64")
            .unwrap();
        assert!(pack.parts.iter().all(|p| p.layout == Layout::Apk));
        assert!(pack.parts.iter().any(|p| p.url.contains("/gcc-16.2.0-")));
        let scripts: Vec<&str> = pack.scripts.iter().map(|s| s.path.as_str()).collect();
        assert_eq!(
            scripts,
            [
                "bin/cc",
                "bin/gcc",
                "bin/c++",
                "bin/g++",
                "bin/ar",
                "bin/ranlib"
            ]
        );
        assert_eq!(
            pack.omits.len(),
            10,
            "bin and sbin, and the headers that clash by case"
        );
        assert!(
            catalog
                .find(&ToolchainRef::parse("zig@0.17.1").unwrap(), "aarch64")
                .is_err(),
            "the Zig pack is gone"
        );
    }

    /// ADR 0039: what the compiler of the gcc pack builds runs on the guest's libc, so the glibc
    /// and the dynamic linker the pack pins are the very files the guest's image pins.
    #[test]
    fn the_gcc_pack_and_the_guest_image_pin_the_same_glibc() {
        let lock = include_str!("../../../image/lock");
        let files = |urls: Vec<&str>| -> Vec<String> {
            let mut found: Vec<String> = urls
                .into_iter()
                .filter_map(|url| url.rsplit('/').next())
                .filter(|file| {
                    ["glibc-", "ld-linux-"].iter().any(|prefix| {
                        file.strip_prefix(prefix)
                            .is_some_and(|rest| rest.starts_with(|c: char| c.is_ascii_digit()))
                    }) && !file.contains("-dev-")
                        && !file.contains("-locale-")
                })
                .map(str::to_string)
                .collect();
            found.sort();
            found
        };
        let image = files(
            lock.lines()
                .filter(|l| l.starts_with("package") && l.contains(" aarch64 "))
                .filter_map(|l| l.split_whitespace().nth(3))
                .collect(),
        );
        let catalog = Catalog::builtin().unwrap();
        let pack = catalog
            .find(&ToolchainRef::parse("gcc@16.2.0").unwrap(), "aarch64")
            .unwrap();
        let theirs = files(pack.parts.iter().map(|p| p.url.as_str()).collect());
        assert!(!image.is_empty() && image.len() == 2, "{image:?}");
        assert_eq!(theirs, image, "the pack's libc is not the image's");
    }
}
