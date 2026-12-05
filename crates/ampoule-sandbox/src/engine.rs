//! The engine sandbox (ADR 0017): what a caller asks for when it runs an engine confined, the rules
//! a request must meet, and the port an adapter implements.

use std::path::{Component, Path, PathBuf};

use crate::{Error, PolicyProblem};

/// Stands, in an engine's argument, for the folder where its files are, as the engine sees it.
pub const FILES_PLACEHOLDER: &str = "{files}";

/// What an engine is run with.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineRequest {
    /// The folder of the engine's files: its programs and libraries. The adapter puts a copy where
    /// the sandbox lets the engine run it.
    pub engine: PathBuf,
    /// The program to run: a path inside `engine`.
    pub program: PathBuf,
    /// The program's arguments. [`FILES_PLACEHOLDER`] in an argument is replaced by the folder of the
    /// files, as the engine sees it.
    pub args: Vec<String>,
    /// What the engine reads, such as a model: a name, and the host's file or folder. The adapter
    /// puts a copy of each in the files folder, under its name.
    pub files: Vec<EngineFile>,
    /// Absolute folders the engine may read where they are, such as an interpreter's install.
    pub read_only: Vec<PathBuf>,
    /// Whether the engine listens on a TCP port of the loopback.
    pub serves: bool,
}

/// A file or folder an engine reads, by the name it has in the files folder.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EngineFile {
    /// Its name in the files folder: letters, digits, `.`, `_` and `-`, not `.` or `..`.
    pub name: String,
    /// The host's file or folder.
    pub host: PathBuf,
}

impl EngineRequest {
    /// Checks the request: the engine folder exists, the program is a relative path that stays inside
    /// it and exists, each file has a valid name used once and exists, and each read-only folder is
    /// absolute and exists. Fails with [`Error::PolicyInvalid`].
    pub fn validate(&self) -> Result<(), Error> {
        let invalid = |problem| Err(Error::PolicyInvalid(problem));
        if !self.engine.is_dir() {
            return invalid(PolicyProblem::FolderMissing(self.engine.clone()));
        }
        let stays_inside = !self.program.as_os_str().is_empty()
            && self
                .program
                .components()
                .all(|part| matches!(part, Component::Normal(_)));
        if !stays_inside {
            return invalid(PolicyProblem::EngineProgram(self.program.clone()));
        }
        if !self.engine.join(&self.program).is_file() {
            return invalid(PolicyProblem::FolderMissing(
                self.engine.join(&self.program),
            ));
        }
        let mut seen: Vec<&str> = Vec::new();
        for file in &self.files {
            if !is_file_name(&file.name) || seen.contains(&file.name.as_str()) {
                return invalid(PolicyProblem::EngineFileName(file.name.clone()));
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
    /// engine sees it.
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

/// Runs engines confined. An adapter implements it with each system's own sandbox.
pub trait Confiner {
    /// Starts the engine of `request`, confined, after [`EngineRequest::validate`]. The service is the
    /// engine running; stopping or dropping it ends the engine and removes what the run left.
    fn start(&self, request: &EngineRequest) -> Result<Box<dyn ampoule::Service>, Error>;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn request(dir: &Path) -> EngineRequest {
        std::fs::create_dir_all(dir.join("engine/bin")).unwrap();
        std::fs::write(dir.join("engine/bin/serve"), "").unwrap();
        std::fs::write(dir.join("model.gguf"), "").unwrap();
        EngineRequest {
            engine: dir.join("engine"),
            program: PathBuf::from("bin/serve"),
            args: vec!["--model".into(), "{files}/model.gguf".into()],
            files: vec![EngineFile {
                name: "model.gguf".into(),
                host: dir.join("model.gguf"),
            }],
            read_only: vec![],
            serves: true,
        }
    }

    fn problem(request: &EngineRequest) -> PolicyProblem {
        match request.validate() {
            Err(Error::PolicyInvalid(problem)) => problem,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_request_of_existing_files_inside_the_engine_is_valid() {
        let dir = tempfile_dir();
        assert!(request(dir.path()).validate().is_ok());
    }

    #[test]
    fn a_program_outside_the_engine_or_missing_is_refused() {
        let dir = tempfile_dir();
        for program in ["", "/bin/sh", "../escape", "bin/../../x", "./bin/serve"] {
            let mut bad = request(dir.path());
            bad.program = PathBuf::from(program);
            assert_eq!(
                problem(&bad),
                PolicyProblem::EngineProgram(program.into()),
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
                PolicyProblem::EngineFileName(name.into()),
                "{name:?}"
            );
        }
        let mut twice = request(dir.path());
        twice.files.push(twice.files[0].clone());
        assert_eq!(
            problem(&twice),
            PolicyProblem::EngineFileName("model.gguf".into())
        );
    }

    #[test]
    fn a_missing_file_or_engine_and_a_relative_read_only_folder_are_refused() {
        let dir = tempfile_dir();
        let mut file = request(dir.path());
        file.files[0].host = dir.path().join("none");
        assert!(matches!(problem(&file), PolicyProblem::FolderMissing(_)));
        let mut engine = request(dir.path());
        engine.engine = dir.path().join("none");
        assert!(matches!(problem(&engine), PolicyProblem::FolderMissing(_)));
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

    /// A scratch folder, removed when dropped.
    fn tempfile_dir() -> Scratch {
        let path = std::env::temp_dir().join(format!(
            "ampoule-engine-{}-{:?}",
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
