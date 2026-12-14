//! What the agent does first, as the guest's first process: mount what commands need, then
//! the host folders the guest was given, and remove the kernel's `dummy0` interface. It needs no
//! tool of the image. A step that fails is said on standard error, and the start checks then refuse
//! the guest, since its mounts or interfaces are not what the grants say.

/// A host folder to mount, as `AMPOULE_MOUNTS` names it: `TAG=PATH:ro` or `TAG=PATH:rw`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MountSpec {
    /// The virtiofs tag the host gave the folder.
    pub tag: String,
    /// Where it is mounted in the guest.
    pub path: String,
    /// Whether it is read-only.
    pub read_only: bool,
}

/// Reads `AMPOULE_MOUNTS`: entries separated by commas, each `TAG=PATH:ro` or `TAG=PATH:rw`. An
/// entry of another form is an error that names it.
pub fn parse_mounts(text: &str) -> Result<Vec<MountSpec>, String> {
    text.split(',')
        .filter(|entry| !entry.is_empty())
        .map(|entry| {
            let (tag, rest) = entry
                .split_once('=')
                .ok_or_else(|| format!("no '=' in the mount entry '{entry}'"))?;
            let (path, access) = rest
                .rsplit_once(':')
                .ok_or_else(|| format!("no access in the mount entry '{entry}'"))?;
            let read_only = match access {
                "ro" => true,
                "rw" => false,
                _ => return Err(format!("the access of '{entry}' is not ro or rw")),
            };
            if tag.is_empty() || !path.starts_with('/') {
                return Err(format!(
                    "the mount entry '{entry}' has no tag or no absolute path"
                ));
            }
            Ok(MountSpec {
                tag: tag.to_string(),
                path: path.to_string(),
                read_only,
            })
        })
        .collect()
}

/// A read-only disk to mount, as `AMPOULE_DISKS` names it: two block devices, the sidecar that is
/// mounted and the image that is its extra device.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiskSpec {
    /// The sidecar's device, mounted as erofs.
    pub sidecar: String,
    /// The image's device, the sidecar's extra device.
    pub image: String,
    /// Where it is mounted.
    pub path: String,
}

impl DiskSpec {
    /// The mount's options: the image as the sidecar's extra device.
    pub fn options(&self) -> String {
        format!("device={}", self.image)
    }
}

/// The name the guest kernel gives the virtio block device at `index`, in the order attached:
/// `vda` to `vdz`, then `vdaa` to `vdzz`, then `vdaaa`, as Linux names them.
pub fn block_device(index: usize) -> String {
    let mut letters = vec![];
    let mut n = index + 1;
    while n > 0 {
        n -= 1;
        letters.push(b'a' + (n % 26) as u8);
        n /= 26;
    }
    letters.reverse();
    format!("/dev/vd{}", String::from_utf8_lossy(&letters))
}

/// Reads `AMPOULE_DISKS`: the guest paths of the read-only disks, separated by commas, in the order
/// the host attached them. Each disk is two devices, its sidecar and then its image, so the first
/// disk is `/dev/vda` with `/dev/vdb`, the second `/dev/vdc` with `/dev/vdd`, and so on. A path that
/// is not absolute is an error that names it.
pub fn parse_disks(text: &str) -> Result<Vec<DiskSpec>, String> {
    text.split(',')
        .filter(|entry| !entry.is_empty())
        .enumerate()
        .map(|(n, path)| {
            if !path.starts_with('/') {
                return Err(format!("the disk path '{path}' is not absolute"));
            }
            Ok(DiskSpec {
                sidecar: block_device(2 * n),
                image: block_device(2 * n + 1),
                path: path.to_string(),
            })
        })
        .collect()
}

/// An overlay to mount, as `AMPOULE_OVERLAY` names it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OverlaySpec {
    /// Where it is mounted.
    pub target: String,
    /// The read-only folder under it.
    pub lower: String,
    /// The folder its changes go to.
    pub upper: String,
    /// Its work folder.
    pub work: String,
}

impl OverlaySpec {
    /// The mount options: the layers, and every feature off that would write what the host cannot
    /// read as a plain change (a redirect, a metadata-only copy, an index), so the host reads the
    /// changes from the upper folder alone.
    pub fn options(&self) -> String {
        format!(
            "lowerdir={},upperdir={},workdir={},redirect_dir=off,metacopy=off,index=off,xino=off",
            self.lower, self.upper, self.work
        )
    }
}

/// Reads `AMPOULE_OVERLAY`: `TARGET:LOWER:UPPER:WORK`, every path absolute; empty is no overlay.
pub fn parse_overlay(text: &str) -> Result<Option<OverlaySpec>, String> {
    if text.is_empty() {
        return Ok(None);
    }
    let parts: Vec<&str> = text.split(':').collect();
    match parts.as_slice() {
        [target, lower, upper, work] if parts.iter().all(|p| p.starts_with('/')) => {
            Ok(Some(OverlaySpec {
                target: (*target).to_string(),
                lower: (*lower).to_string(),
                upper: (*upper).to_string(),
                work: (*work).to_string(),
            }))
        }
        _ => Err(format!(
            "the overlay '{text}' is not four absolute paths TARGET:LOWER:UPPER:WORK"
        )),
    }
}

/// The read-ahead of each host folder the guest mounts, in KiB. The kernel gives a
/// FUSE mount 128; one large file read once takes a third less time from 512 up, and no more less
/// beyond.
#[cfg(target_os = "linux")]
const SHARE_READ_AHEAD_KB: u32 = 1024;

/// The guest's first steps: the system's folders, the host folders of `mounts` (the value of
/// `AMPOULE_MOUNTS`), the read-only disks of `disks` (the value of `AMPOULE_DISKS`), and `dummy0`
/// removed. Each failure is said on standard error; none stops the agent, so the host's start checks
/// give the reason a guest is refused.
#[cfg(target_os = "linux")]
pub fn start(mounts: &str, disks: &str, overlay: &str) {
    use crate::sys;
    let say = |what: &str, error: std::io::Error| eprintln!("ampoule-agent: {what}: {error}");
    for (fstype, target) in [
        ("proc", "/proc"),
        ("sysfs", "/sys"),
        ("devtmpfs", "/dev"),
        ("tmpfs", "/tmp"),
    ] {
        if let Err(error) = sys::mount_fs(fstype, fstype, target, false) {
            say(&format!("cannot mount {target}"), error);
        }
    }
    match parse_mounts(mounts) {
        Ok(specs) => {
            for spec in specs {
                if let Err(error) = sys::mount_fs("virtiofs", &spec.tag, &spec.path, spec.read_only)
                {
                    say(&format!("cannot mount {}", spec.path), error);
                } else if let Err(error) = sys::set_read_ahead(&spec.path, SHARE_READ_AHEAD_KB) {
                    say(
                        &format!("cannot set the read-ahead of {}", spec.path),
                        error,
                    );
                }
            }
        }
        Err(problem) => eprintln!("ampoule-agent: {problem}"),
    }
    match parse_disks(disks) {
        Ok(found) => {
            for disk in found {
                let mounted =
                    sys::mount_data("erofs", &disk.sidecar, &disk.path, &disk.options(), true);
                if let Err(error) = mounted {
                    say(
                        &format!("cannot mount {} at {}", disk.sidecar, disk.path),
                        error,
                    );
                }
            }
        }
        Err(problem) => eprintln!("ampoule-agent: {problem}"),
    }
    // The overlay goes last: its layers are host folders mounted above.
    match parse_overlay(overlay) {
        Ok(Some(spec)) => {
            let mounted =
                sys::mount_data("overlay", "overlay", &spec.target, &spec.options(), false);
            if let Err(error) = mounted {
                say(
                    &format!("cannot mount the overlay at {}", spec.target),
                    error,
                );
            }
        }
        Ok(None) => {}
        Err(problem) => eprintln!("ampoule-agent: {problem}"),
    }
    // The guest kernel makes an interface that sends nothing anywhere; the start checks accept no
    // interface but the loopback one.
    if let Err(error) = sys::delete_link("dummy0") {
        say("cannot remove dummy0", error);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mounts_are_read_with_their_tag_path_and_access() {
        assert_eq!(
            parse_mounts("g0=/work:rw,g1=/vendor/lib:ro").unwrap(),
            [
                MountSpec {
                    tag: "g0".into(),
                    path: "/work".into(),
                    read_only: false
                },
                MountSpec {
                    tag: "g1".into(),
                    path: "/vendor/lib".into(),
                    read_only: true
                },
            ]
        );
        assert_eq!(parse_mounts("").unwrap(), []);
    }

    #[test]
    fn an_entry_of_another_form_is_refused_by_name() {
        for bad in ["g0", "g0=/work", "g0=/work:rx", "=/work:rw", "g0=work:rw"] {
            let error = parse_mounts(bad).unwrap_err();
            assert!(error.contains(bad), "{bad}: {error}");
        }
    }

    #[test]
    fn an_overlay_is_four_absolute_paths_with_every_extra_feature_off() {
        let spec =
            parse_overlay("/work:/.ampoule/lower:/.ampoule/layer/upper:/.ampoule/layer/work")
                .unwrap()
                .unwrap();
        assert_eq!(spec.target, "/work");
        assert_eq!(
            spec.options(),
            "lowerdir=/.ampoule/lower,upperdir=/.ampoule/layer/upper,workdir=/.ampoule/layer/work,redirect_dir=off,metacopy=off,index=off,xino=off"
        );
        assert_eq!(parse_overlay("").unwrap(), None);
        for bad in ["/work:/a:/b", "/work:a:/b:/c", "/w:/a:/b:/c:/d"] {
            assert!(parse_overlay(bad).unwrap_err().contains(bad), "{bad}");
        }
    }

    #[test]
    fn each_disk_is_its_sidecar_then_its_image_in_the_order_attached() {
        let disk = |sidecar: &str, image: &str, path: &str| DiskSpec {
            sidecar: sidecar.into(),
            image: image.into(),
            path: path.into(),
        };
        let found = parse_disks("/toolchains/rust,/toolchains/gcc").unwrap();
        assert_eq!(
            found,
            [
                disk("/dev/vda", "/dev/vdb", "/toolchains/rust"),
                disk("/dev/vdc", "/dev/vdd", "/toolchains/gcc"),
            ]
        );
        assert_eq!(found[1].options(), "device=/dev/vdd");
        assert_eq!(parse_disks("").unwrap(), []);
    }

    #[test]
    fn block_devices_are_named_as_linux_names_them() {
        assert_eq!(block_device(0), "/dev/vda");
        assert_eq!(block_device(25), "/dev/vdz");
        assert_eq!(block_device(26), "/dev/vdaa");
        assert_eq!(block_device(27), "/dev/vdab");
        assert_eq!(block_device(701), "/dev/vdzz");
        assert_eq!(block_device(702), "/dev/vdaaa");
        let many = vec!["/a"; 20].join(",");
        assert_eq!(parse_disks(&many).unwrap()[19].image, "/dev/vdan");
    }

    #[test]
    fn a_disk_path_that_is_not_absolute_is_refused() {
        assert!(parse_disks("relative").unwrap_err().contains("relative"));
    }
}
