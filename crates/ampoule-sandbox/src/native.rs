//! The native sandbox (ADR 0017, ADR 0018, ADR 0022): what a caller asks for when it runs a program
//! under the system's own sandbox, the rules a request must meet, the GPU grant, and the port an
//! adapter implements.

use std::path::{Component, Path, PathBuf};

use crate::{Error, PolicyProblem};

/// Stands, in a program's argument, for the folder where its files are, as the program sees it.
pub const FILES_PLACEHOLDER: &str = "{files}";

/// What a program is run with in the native sandbox.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeRequest {
    /// The program's folder: its programs and libraries. The adapter lets the program run it, in
    /// place or as a copy.
    pub folder: PathBuf,
    /// The program to run: a path inside `folder`.
    pub program: PathBuf,
    /// The program's arguments. [`FILES_PLACEHOLDER`] in an argument is replaced by the folder of the
    /// files, as the program sees it.
    pub args: Vec<String>,
    /// What the program reads, such as a model or an image: a name, and the host's file or folder.
    /// The adapter puts each in the files folder, under its name.
    pub files: Vec<NativeFile>,
    /// Absolute folders the program may read where they are, such as an interpreter's install.
    pub read_only: Vec<PathBuf>,
    /// Whether the program may listen on a TCP port of the loopback.
    pub listen: bool,
    /// Whether the program may use the GPU. Off by default; where the system cannot withhold the
    /// GPU, [`GpuGrant::enforced`] says so.
    pub gpu: bool,
}

/// A file or folder a program reads, by the name it has in the files folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NativeFile {
    /// Its name in the files folder: letters, digits, `.`, `_` and `-`, not `.` or `..`.
    pub name: String,
    /// The host's file or folder.
    pub host: PathBuf,
}

/// What a run was granted of the GPU, and whether the system could hold the program to it
/// (ADR 0022). A caller sees the difference between a grant and a guarantee.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GpuGrant {
    /// What the caller asked for: [`NativeRequest::gpu`].
    pub granted: bool,
    /// Whether the system can withhold the GPU, so that the grant holds: false on macOS, whose App
    /// Sandbox gives every program Metal.
    pub enforced: bool,
}

impl GpuGrant {
    /// The grant of `request` under `confiner`.
    pub fn of(request: &NativeRequest, confiner: &dyn Confiner) -> GpuGrant {
        GpuGrant {
            granted: request.gpu,
            enforced: confiner.can_withhold_gpu(),
        }
    }
}

impl NativeRequest {
    /// Checks the request: the folder exists, the program is a relative path that stays inside
    /// it and exists, each file has a valid name used once and exists, and each read-only folder is
    /// absolute and exists. Fails with [`Error::PolicyInvalid`].
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |problem| Err(Error::PolicyInvalid(problem));
        if !self.folder.is_dir() {
            return invalid(PolicyProblem::FolderMissing(self.folder.clone()));
        }
        let stays_inside = !self.program.as_os_str().is_empty()
            && self
                .program
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
        if !stays_inside {
            return invalid(PolicyProblem::NativeProgram(self.program.clone()));
        }
        if !self.folder.join(&self.program).is_file() {
            return invalid(PolicyProblem::FolderMissing(
                self.folder.join(&self.program),
            ));
        }
        let mut seen: Vec<&str> = Vec::new();
        for file in &self.files {
            if !is_file_name(&file.name) || seen.contains(&file.name.as_str()) {
                return invalid(PolicyProblem::NativeFileName(file.name.clone()));
            }
            seen.push(&file.name);
            if !file.host.exists() {
                return invalid(PolicyProblem::FolderMissing(file.host.clone()));
            }
        }
        for folder in &self.read_only {
            if !folder.is_absolute() {
                return invalid(PolicyProblem::BadGrantPath(folder.display().to_string()));
            }
            if !folder.is_dir() {
                return invalid(PolicyProblem::FolderMissing(folder.clone()));
            }
        }
        Ok(())
    }

    /// The arguments with [`FILES_PLACEHOLDER`] replaced by `files`, the folder of the files as the
    /// program sees it.
    pub fn args_with_files(&self, files: &Path) -> Vec<String> {
        let files = files.display().to_string();
        self.args
            .iter()
            .map(|arg| arg.replace(FILES_PLACEHOLDER, &files))
            .collect()
    }
}

fn is_file_name(name: &str) -> bool {
    !name.is_empty()
        && name != "."
        && name != ".."
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

/// Runs programs confined. An adapter implements it with each system's own sandbox.
pub trait Confiner {
    /// Starts the program of `request`, confined, after [`NativeRequest::validate`]. The service is
    /// the program running; stopping or dropping it ends the program and removes what the run left.
    fn start(&self, request: &NativeRequest) -> Result<Box<dyn ampoule::Service>, Error>;

    /// Whether this sandbox keeps a program without [`NativeRequest::gpu`] from the GPU.
    fn can_withhold_gpu(&self) -> bool;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(dir: &Path) -> NativeRequest {
        std::fs::create_dir_all(dir.join("folder/bin")).unwrap();
        std::fs::write(dir.join("folder/bin/serve"), "").unwrap();
        std::fs::write(dir.join("model.gguf"), "").unwrap();
        NativeRequest {
            folder: dir.join("folder"),
            program: PathBuf::from("bin/serve"),
            args: vec!["--model".into(), "{files}/model.gguf".into()],
            files: vec![NativeFile {
                name: "model.gguf".into(),
                host: dir.join("model.gguf"),
            }],
            read_only: vec![],
            listen: true,
            gpu: false,
        }
    }

    fn problem(request: &NativeRequest) -> PolicyProblem {
        match request.validate() {
            Err(Error::PolicyInvalid(problem)) => problem,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_request_of_existing_files_inside_the_folder_is_valid() {
        let dir = tempfile_dir();
        assert!(request(dir.path()).validate().is_ok());
    }

    #[test]
    fn a_program_outside_the_folder_or_missing_is_refused() {
        let dir = tempfile_dir();
        for program in ["", "/bin/sh", "../escape", "bin/../../x", "./bin/serve"] {
            let mut bad = request(dir.path());
            bad.program = PathBuf::from(program);
            assert_eq!(
                problem(&bad),
                PolicyProblem::NativeProgram(program.into()),
                "{program:?}"
            );
        }
        let mut missing = request(dir.path());
        missing.program = PathBuf::from("bin/none");
        assert!(matches!(problem(&missing), PolicyProblem::FolderMissing(_)));
    }

    #[test]
    fn a_bad_or_repeated_file_name_is_refused() {
        let dir = tempfile_dir();
        for name in ["", ".", "..", "a/b", "a b", "é"] {
            let mut bad = request(dir.path());
            bad.files[0].name = name.into();
            assert_eq!(
                problem(&bad),
                PolicyProblem::NativeFileName(name.into()),
                "{name:?}"
            );
        }
        let mut twice = request(dir.path());
        twice.files.push(twice.files[0].clone());
        assert_eq!(
            problem(&twice),
            PolicyProblem::NativeFileName("model.gguf".into())
        );
    }

    #[test]
    fn a_missing_file_or_folder_and_a_relative_read_only_folder_are_refused() {
        let dir = tempfile_dir();
        let mut file = request(dir.path());
        file.files[0].host = dir.path().join("none");
        assert!(matches!(problem(&file), PolicyProblem::FolderMissing(_)));
        let mut folder = request(dir.path());
        folder.folder = dir.path().join("none");
        assert!(matches!(problem(&folder), PolicyProblem::FolderMissing(_)));
        let mut relative = request(dir.path());
        relative.read_only = vec![PathBuf::from("lib")];
        assert!(matches!(problem(&relative), PolicyProblem::BadGrantPath(_)));
    }

    #[test]
    fn the_files_placeholder_is_replaced_in_every_argument() {
        let dir = tempfile_dir();
        let args = request(dir.path()).args_with_files(Path::new("/c/files"));
        assert_eq!(args, ["--model", "/c/files/model.gguf"]);
    }

    struct Withholds(bool);

    impl Confiner for Withholds {
        fn start(&self, _: &NativeRequest) -> Result<Box<dyn ampoule::Service>, Error> {
            unreachable!()
        }
        fn can_withhold_gpu(&self) -> bool {
            self.0
        }
    }

    #[test]
    fn the_gpu_grant_is_the_request_and_the_sandbox_says_whether_it_holds() {
        let dir = tempfile_dir();
        let mut asked = request(dir.path());
        for (gpu, withholds) in [(false, false), (false, true), (true, false), (true, true)] {
            asked.gpu = gpu;
            assert_eq!(
                GpuGrant::of(&asked, &Withholds(withholds)),
                GpuGrant {
                    granted: gpu,
                    enforced: withholds
                }
            );
        }
    }

    /// A scratch folder, removed when dropped.
    fn tempfile_dir() -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "ampoule-native-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&path);
        std::fs::create_dir_all(&path).unwrap();
        Scratch(path)
    }

    struct Scratch(PathBuf);

    impl Scratch {
        fn path(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Scratch {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}
