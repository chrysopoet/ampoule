//! The download adapter of ampoule (ADR 0030): [`HttpDownload`] fetches a file over HTTPS, with the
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

    /// Serves TLS on the loopback, accepting only the post-quantum hybrid group X25519MLKEM768, and
    /// returns the URL and, once a client tried, the group negotiated and the kind of handshake. Its
    /// certificate is self-signed, so the client refuses it after the key exchange.
    #[allow(clippy::type_complexity)]
    fn serve_tls_hybrid_only() -> (
        String,
        std::sync::mpsc::Receiver<(Option<rustls::NamedGroup>, Option<rustls::HandshakeKind>)>,
    ) {
        use std::net::TcpListener;
        use std::sync::Arc;

        use rustls::crypto::aws_lc_rs::{default_provider, kx_group};
        use rustls::pki_types::{PrivateKeyDer, PrivatePkcs8KeyDer};

        let certified = rcgen::generate_simple_self_signed(vec!["127.0.0.1".to_string()])
            .expect("a test certificate");
        let key = PrivateKeyDer::Pkcs8(PrivatePkcs8KeyDer::from(
            certified.signing_key.serialize_der(),
        ));
        let mut provider = default_provider();
        provider.kx_groups = vec![kx_group::X25519MLKEM768];
        let config = rustls::ServerConfig::builder_with_provider(Arc::new(provider))
            .with_protocol_versions(&[&rustls::version::TLS13])
            .expect("TLS 1.3")
            .with_no_client_auth()
            .with_single_cert(vec![certified.cert.der().clone()], key)
            .expect("a server configuration");
        let listener = TcpListener::bind("127.0.0.1:0").expect("bind a loopback port");
        let url = format!("https://{}/file.bin", listener.local_addr().unwrap());
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            if let Ok((mut stream, _)) = listener.accept() {
                let mut connection =
                    rustls::ServerConnection::new(Arc::new(config)).expect("a connection");
                // The client ends the handshake when it refuses the certificate.
                while connection.is_handshaking() {
                    if connection.complete_io(&mut stream).is_err() {
                        break;
                    }
                }
                let _ = sender.send((
                    connection
                        .negotiated_key_exchange_group()
                        .map(|group| group.name()),
                    connection.handshake_kind(),
                ));
            }
        });
        (url, receiver)
    }

    /// An HTTPS download offers the post-quantum hybrid key exchange in its first message.
    #[test]
    fn an_https_download_offers_the_post_quantum_hybrid_key_exchange_first() {
        let (url, seen) = serve_tls_hybrid_only();
        let dir = tempfile::tempdir().unwrap();
        // The certificate is not trusted, so the download fails; the key exchange came before.
        let _ = HttpDownload::new().fetch(&url, &dir.path().join("file"));
        let (group, kind) = seen
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("the server saw a handshake");
        assert_eq!(group, Some(rustls::NamedGroup::X25519MLKEM768));
        // A full handshake, without a retry: the first message had a key share for it.
        assert_eq!(kind, Some(rustls::HandshakeKind::Full));
    }
}
