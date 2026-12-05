//! A fake download, and a server of files on the loopback for the real one's tests.

use std::collections::HashMap;
use std::io::{self, BufRead, BufReader, Write};
use std::net::TcpListener;
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;

use ampoule_toolchain::Download;

/// Files by the path of their URL, as a test serves them.
pub type ServedFiles = Arc<Mutex<HashMap<String, Vec<u8>>>>;

/// A [`Download`] that serves files from memory, by the path of their URL (what follows the host),
/// and fails on demand. It counts its fetches, so a test can see that a pack was fetched once.
#[derive(Debug, Default, Clone)]
pub struct FakeDownload {
    /// The files it serves.
    pub files: ServedFiles,
    /// Every fetch fails, as an unreachable host would.
    pub unreachable: bool,
    /// How many fetches were asked for.
    pub fetches: Arc<AtomicUsize>,
}

impl FakeDownload {
    /// Serves `body` at the path `path` (such as `/node.tar.gz`), for any host.
    pub fn serve(&self, path: &str, body: Vec<u8>) {
        self.files
            .lock()
            .expect("files")
            .insert(path.to_string(), body);
    }
}

/// The path of a URL: what follows `scheme://host`.
fn path_of(url: &str) -> &str {
    let rest = url.split_once("://").map_or(url, |(_, rest)| rest);
    rest.find('/').map_or("/", |at| &rest[at..])
}

impl Download for FakeDownload {
    fn fetch(&self, url: &str, to: &Path) -> io::Result<()> {
        self.fetches.fetch_add(1, Ordering::SeqCst);
        if self.unreachable {
            return Err(io::Error::new(
                io::ErrorKind::ConnectionRefused,
                "unreachable",
            ));
        }
        let body = self
            .files
            .lock()
            .expect("files")
            .get(path_of(url))
            .cloned()
            .ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, format!("404 {url}")))?;
        std::fs::write(to, body)
    }
}

/// A server of `files` on the loopback, over plain HTTP, for the real download's tests: `GET PATH`
/// answers the file, `/moved...` answers a redirect to the same path without `/moved`, and anything
/// else `404`. Returns its base URL; it serves until the test process ends.
pub fn serve_files(files: ServedFiles) -> String {
    let listener = TcpListener::bind("127.0.0.1:0").expect("a loopback port");
    let base = format!("http://{}", listener.local_addr().expect("an address"));
    thread::spawn(move || {
        for stream in listener.incoming().flatten() {
            let files = files.clone();
            thread::spawn(move || {
                let mut reader = BufReader::new(&stream);
                let mut request = String::new();
                if reader.read_line(&mut request).is_err() {
                    return;
                }
                let mut line = String::new();
                while reader.read_line(&mut line).is_ok() && line.trim() != "" {
                    line.clear();
                }
                let path = request.split_whitespace().nth(1).unwrap_or("/").to_string();
                let mut out = &stream;
                if let Some(rest) = path.strip_prefix("/moved") {
                    let _ = write!(
                        out,
                        "HTTP/1.1 302 Found\r\nLocation: {rest}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                    );
                    return;
                }
                match files.lock().expect("files").get(&path).cloned() {
                    Some(body) => {
                        let _ = write!(
                            out,
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            body.len()
                        );
                        let _ = out.write_all(&body);
                    }
                    None => {
                        let _ = write!(
                            out,
                            "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
                        );
                    }
                }
            });
        }
    });
    base
}
