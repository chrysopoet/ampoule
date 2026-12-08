//! `ampoule-image-digest DIR`: prints the digest of a guest image folder (ADR 0009). `image/build`
//! and `image/digest` run it, so the build pins the digest a run checks.

use std::path::Path;
use std::process::ExitCode;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let [dir] = args.as_slice() else {
        eprintln!("ampoule-image-digest: usage: ampoule-image-digest DIR");
        return ExitCode::from(2);
    };
    match ampoule_image::tree_digest(Path::new(dir)) {
        Ok(digest) => {
            println!("{digest}");
            ExitCode::SUCCESS
        }
        Err(error) => {
            eprintln!("ampoule-image-digest: {dir}: {error}");
            ExitCode::from(1)
        }
    }
}
