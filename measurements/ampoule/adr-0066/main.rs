//! One run of ADR 0066's cost check: the first read of a 128-byte item from the Keychain in a fresh
//! process (what a run pays once), and the same bytes read from a private file (what it paid before).
use std::time::Instant;
use ampoule_secrets::SecretStore;
fn main() {
    let store = ampoule_keychain::KeychainStore::new(&format!("ampoule-measure-{}", std::process::id()));
    let value = [b'a'; 128];
    store.write("receipt-key", &value).expect("measurement step failed");
    let file = std::env::temp_dir().join(format!("ampoule-measure-{}", std::process::id()));
    std::fs::write(&file, value).expect("measurement step failed");
    // A fresh store value, so nothing of the write is reused.
    let fresh = ampoule_keychain::KeychainStore::new(&format!("ampoule-measure-{}", std::process::id()));
    let start = Instant::now();
    let read = fresh.read("receipt-key").expect("measurement step failed").expect("measurement step failed");
    let keychain_us = start.elapsed().as_secs_f64() * 1e6;
    let start = Instant::now();
    let from_file = std::fs::read(&file).expect("measurement step failed");
    let file_us = start.elapsed().as_secs_f64() * 1e6;
    assert_eq!(read, from_file);
    store.delete("receipt-key").expect("measurement step failed");
    std::fs::remove_file(&file).expect("measurement step failed");
    println!("{{\"keychain_read_us\": {keychain_us:.1}, \"file_read_us\": {file_us:.1}}}");
}
