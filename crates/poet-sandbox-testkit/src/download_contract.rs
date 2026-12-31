//! The contract of the pack bootstrap fetch, [`Fetch`]: the cases every adapter passes. The files are served on the
//! loopback by [`crate::download::serve_files`]; a fake that does not use the network serves the same
//! files by their paths.

use std::sync::{Arc, Mutex};

use poet_sandbox_packs::apk::bootstrap::Fetch;

use crate::download::{serve_files, ServedFiles};

/// How to make, for one adapter, the download under test.
pub trait Subject {
    /// The download under test. `files` are the files the cases serve, by path: a real adapter
    /// fetches them from the loopback server that serves them, a fake reads them from the map.
    fn download(&self, files: ServedFiles) -> Box<dyn Fetch>;
}

/// Writes one `#[test]` for each case of the contract, in a module `download_contract`.
#[macro_export]
macro_rules! download_contract {
    ($subject:expr) => {
        mod download_contract {
            #[allow(unused_imports)]
            use super::*;

            fn subject() -> impl $crate::download_contract::Subject {
                $subject
            }

            #[test]
            fn a_file_arrives_byte_for_byte() {
                $crate::download_contract::a_file_arrives_byte_for_byte(&subject());
            }

            #[test]
            fn a_large_file_arrives_whole() {
                $crate::download_contract::a_large_file_arrives_whole(&subject());
            }

            #[test]
            fn a_missing_file_is_an_error() {
                $crate::download_contract::a_missing_file_is_an_error(&subject());
            }
        }
    };
}

/// The files the cases serve, and the base URL they are served at. A fake reads them by path, so it
/// is given the same map.
fn served(subject: &dyn Subject) -> (Box<dyn Fetch>, String, ServedFiles) {
    let files: ServedFiles = Arc::new(Mutex::new(Default::default()));
    let download = subject.download(files.clone());
    let base = serve_files(files.clone());
    (download, base, files)
}

fn put(files: &ServedFiles, path: &str, body: Vec<u8>) {
    files.lock().expect("files").insert(path.to_string(), body);
}

/// The body arrives as it was served.
pub fn a_file_arrives_byte_for_byte(subject: &dyn Subject) {
    let (download, base, files) = served(subject);
    put(&files, "/small.bin", b"hello\x00\xff".to_vec());
    let got = download.fetch(&format!("{base}/small.bin")).unwrap();
    assert_eq!(got, b"hello\x00\xff");
}

/// A file of several megabytes arrives whole: no limit cuts it.
pub fn a_large_file_arrives_whole(subject: &dyn Subject) {
    let (download, base, files) = served(subject);
    let body: Vec<u8> = (0..(12u32 << 20)).map(|i| (i % 251) as u8).collect();
    put(&files, "/large.bin", body.clone());
    let got = download.fetch(&format!("{base}/large.bin")).unwrap();
    assert_eq!(got, body);
}

/// A path the server does not have is an error, not an empty file.
pub fn a_missing_file_is_an_error(subject: &dyn Subject) {
    let (download, base, _files) = served(subject);
    assert!(download.fetch(&format!("{base}/missing.bin")).is_err());
}
