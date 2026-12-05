//! The download adapter of ampoule (ADR 0033): [`HttpDownload`] fetches a file over HTTPS, with the
//! web's root certificates, following redirects, and writes it to a file. It decides nothing about
//! what it fetched: the toolchain store checks every download against the catalog's digest.

// Every public item is documented: a product that depends on ampoule reads this API in rustdoc.
#![warn(missing_docs)]

use std::fs::File;
use std::io;
use std::path::Path;

use ampoule_toolchain::Download;

/// A [`Download`] over HTTP and HTTPS.
#[derive(Debug, Clone)]
pub struct HttpDownload {
    agent: ureq::Agent,
}

impl Default for HttpDownload {
    fn default() -> Self {
        HttpDownload::new()
    }
}

impl HttpDownload {
    /// A downloader that follows redirects and has no limit on the size of a body.
    pub fn new() -> HttpDownload {
        let agent = ureq::Agent::config_builder()
            .http_status_as_error(true)
            .build()
            .new_agent();
        HttpDownload { agent }
    }
}

impl Download for HttpDownload {
    fn fetch(&self, url: &str, to: &Path) -> io::Result<()> {
        let response = self.agent.get(url).call().map_err(io::Error::other)?;
        let mut body = response
            .into_body()
            .into_with_config()
            .limit(u64::MAX)
            .reader();
        let mut file = File::create(to)?;
        io::copy(&mut body, &mut file)?;
        file.sync_all()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The adapter, described for the contract: a server on the loopback serves the files.
    struct Http;

    impl ampoule_testkit::download_contract::Subject for Http {
        fn download(&self, _files: ampoule_testkit::ServedFiles) -> Box<dyn Download> {
            Box::new(HttpDownload::new())
        }
    }

    ampoule_testkit::download_contract!(Http);

    /// A redirect is followed to the file.
    #[test]
    fn a_redirect_is_followed() {
        let files = ampoule_testkit::ServedFiles::default();
        files
            .lock()
            .unwrap()
            .insert("/file.bin".into(), b"moved here".to_vec());
        let base = ampoule_testkit::download::serve_files(files);
        let dir = tempfile::tempdir().unwrap();
        let to = dir.path().join("file");
        HttpDownload::new()
            .fetch(&format!("{base}/moved/file.bin"), &to)
            .unwrap();
        assert_eq!(std::fs::read(&to).unwrap(), b"moved here");
    }
}
