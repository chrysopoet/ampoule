//! Times one `ErofsWriter::write` of a folder and prints one JSON line with the time of the write
//! alone. The `before` feature builds against the writer before ADR 0056's cancel flag; without it,
//! the writer takes the flag (the current signature). Both give the same image for the same folder.

use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use ampoule_erofs::ErofsWriter;
use ampoule_sandbox::{DiskImage, DiskWriter, Error};

#[cfg(feature = "before")]
fn write(source: &Path, image: &Path, _cancel: &AtomicBool) -> Result<DiskImage, Error> {
    ErofsWriter.write(source, image)
}

#[cfg(not(feature = "before"))]
fn write(source: &Path, image: &Path, cancel: &AtomicBool) -> Result<DiskImage, Error> {
    ErofsWriter.write(source, image, cancel)
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.len() != 3 {
        eprintln!("usage: erofs-write SOURCE IMAGE");
        std::process::exit(2);
    }
    let never = AtomicBool::new(false);
    let start = Instant::now();
    let made = write(Path::new(&args[1]), Path::new(&args[2]), &never);
    let elapsed = start.elapsed();
    match made {
        Ok(image) => println!(
            "{{\"write_ms\": {:.3}, \"bytes\": {}}}",
            elapsed.as_secs_f64() * 1000.0,
            image.bytes
        ),
        Err(error) => {
            eprintln!("erofs-write: {error}");
            std::process::exit(1);
        }
    }
}
