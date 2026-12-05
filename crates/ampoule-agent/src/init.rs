//! What the agent does first, as the guest's first process (ADR 0032): mount what commands need, then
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

/// The guest's first steps: the system's folders, the host folders of `mounts` (the value of
/// `AMPOULE_MOUNTS`), and `dummy0` removed. Each failure is said on standard error; none stops the
/// agent, so the host's start checks give the reason a guest is refused.
#[cfg(target_os = "linux")]
pub fn start(mounts: &str) {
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
                }
            }
        }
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
}
