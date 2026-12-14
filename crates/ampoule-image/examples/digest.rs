//! Measures the check of a guest image folder, for ledgerbook: the full digest (`full_ms`), and
//! the check a run makes while the folder's stamp still holds (`stamped_ms`). Prints one run as
//! JSON. The folder's stamp is written beside it, so point it at a copy of an image.
//!
//! ```sh
//! cargo build --release -p ampoule-image --example digest
//! ledgerbook run -- target/release/examples/digest IMAGE_COPY
//! ```

use std::path::PathBuf;
use std::process::ExitCode;
use std::time::Instant;

use ampoule_image::{stamp_path, tree_digest, StampedImages};
use ampoule_sandbox::Images;

fn main() -> ExitCode {
    let Some(image) = std::env::args().nth(1).map(PathBuf::from) else {
        eprintln!("digest: usage: digest IMAGE_COPY");
        return ExitCode::from(2);
    };
    let ms = |from: Instant| from.elapsed().as_secs_f64() * 1000.0;
    let _ = std::fs::remove_file(stamp_path(&image));
    let started = Instant::now();
    let full = match tree_digest(&image) {
        Ok(digest) => digest,
        Err(error) => {
            eprintln!("digest: {error}");
            return ExitCode::from(1);
        }
    };
    let full_ms = ms(started);
    // The first check writes the stamp; the second is the one a run makes.
    let first = StampedImages.digest(&image);
    let started = Instant::now();
    let stamped = StampedImages.digest(&image);
    let stamped_ms = ms(started);
    let passed = first.ok().as_deref() == Some(full.as_str())
        && stamped.ok().as_deref() == Some(full.as_str());
    println!(r#"{{"full_ms":{full_ms:.3},"stamped_ms":{stamped_ms:.3},"passed":{passed}}}"#);
    if passed {
        ExitCode::SUCCESS
    } else {
        eprintln!("digest: the stamped check did not give the full digest");
        ExitCode::from(3)
    }
}
