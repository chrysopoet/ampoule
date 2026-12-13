//! What the guest looks like, for the start checks of ADR p34v.

use std::fs;
use std::io;

use ampoule_wire::{Checks, Mount};

/// The network interfaces among `names`, without the loopback one.
pub fn interfaces_from<'a>(names: impl IntoIterator<Item = &'a str>) -> Vec<String> {
    let mut found: Vec<String> = names
        .into_iter()
        .filter(|name| *name != "lo")
        .map(str::to_string)
        .collect();
    found.sort();
    found
}

/// The host folders and disks mounted in the guest, from the text of `/proc/mounts`: the lines whose
/// file system is `virtiofs` (a host folder), `erofs` (a read-only disk, ADR 0037) or `overlay` (the
/// workspace over a layer, ADR 0056), except the
/// root, which is the image and not a host folder. A path is written with octal escapes (`\040` for a
/// space), which are read.
pub fn mounts_from(proc_mounts: &str) -> Vec<Mount> {
    let mut found: Vec<Mount> = proc_mounts
        .lines()
        .filter_map(|line| {
            let mut fields = line.split(' ');
            let (_source, path, kind, options) = (
                fields.next()?,
                fields.next()?,
                fields.next()?,
                fields.next()?,
            );
            ((kind == "virtiofs" || kind == "erofs" || kind == "overlay") && unescape(path) != "/")
                .then(|| Mount {
                    path: unescape(path),
                    read_only: options.split(',').any(|option| option == "ro"),
                })
        })
        .collect();
    found.sort_by(|a, b| a.path.cmp(&b.path));
    found
}

fn unescape(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let octal = bytes.get(i + 1..i + 4).and_then(|digits| {
            let digits = std::str::from_utf8(digits).ok()?;
            (bytes[i] == b'\\').then(|| u8::from_str_radix(digits, 8).ok())?
        });
        match octal {
            Some(byte) => {
                out.push(byte);
                i += 4;
            }
            None => {
                out.push(bytes[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Reads the guest as it is now. The interfaces come from `/sys/class/net` and the mounts from
/// `/proc/mounts`, so it answers on Linux only.
pub(crate) fn read(build: &str) -> io::Result<Checks> {
    let names: Vec<String> = fs::read_dir("/sys/class/net")?
        .filter_map(|entry| Some(entry.ok()?.file_name().to_str()?.to_string()))
        .collect();
    Ok(Checks {
        build: build.to_string(),
        interfaces: interfaces_from(names.iter().map(String::as_str)),
        mounts: mounts_from(&fs::read_to_string("/proc/mounts")?),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_loopback_interface_is_not_counted() {
        assert!(interfaces_from(["lo"]).is_empty());
        assert_eq!(interfaces_from(["lo", "eth1", "eth0"]), ["eth0", "eth1"]);
    }

    #[test]
    fn only_virtiofs_and_erofs_mounts_are_host_folders_and_disks() {
        let text = "root / virtiofs rw 0 0\n\
                    proc /proc proc rw,nosuid 0 0\n\
                    work /work virtiofs rw,relatime 0 0\n\
                    ro /vendor virtiofs ro,relatime 0 0\n\
                    /dev/vda /toolchains/rust erofs ro,relatime 0 0\n\
                    /dev/vdb /toolchains/ext ext4 ro 0 0\n\
                    tmp /tmp tmpfs rw 0 0\n";
        let mounts = mounts_from(text);
        assert_eq!(
            mounts,
            [
                Mount {
                    path: "/toolchains/rust".into(),
                    read_only: true
                },
                Mount {
                    path: "/vendor".into(),
                    read_only: true
                },
                Mount {
                    path: "/work".into(),
                    read_only: false
                },
            ]
        );
    }

    #[test]
    fn octal_escapes_in_a_path_are_read() {
        let mounts = mounts_from("w /my\\040dir virtiofs rw 0 0\n");
        assert_eq!(mounts[0].path, "/my dir");
        assert_eq!(unescape("a\\134b"), "a\\b");
        assert_eq!(unescape("trailing\\"), "trailing\\");
        assert_eq!(unescape("bad\\9zz"), "bad\\9zz");
    }

    #[test]
    fn a_short_line_is_skipped() {
        assert!(mounts_from("work /work\n\n").is_empty());
    }
}
