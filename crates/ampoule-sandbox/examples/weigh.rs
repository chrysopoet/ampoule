//! The time `Unseen::weigh` takes over a project folder, which a belljar start pays once before it
//! packs the world. Prints one JSON object, for ledgerbook (`weigh.toml`):
//!
//! ```sh
//! cargo run --release -p ampoule-sandbox --example weigh -- FOLDER
//! ```

use std::time::Instant;

use ampoule_sandbox::{Hide, Unseen};

fn main() {
    let folder = std::env::args_os()
        .nth(1)
        .expect("the project folder is the one argument");
    let unseen = Unseen::new(folder, &Hide::default());
    let start = Instant::now();
    // A limit no folder is past, so that the whole folder is walked.
    let heavy = unseen.weigh(u64::MAX - 1);
    let ms = start.elapsed().as_secs_f64() * 1000.0;
    println!("{{\"weigh_ms\": {ms:.2}, \"fits\": {}}}", heavy.is_none());
}
