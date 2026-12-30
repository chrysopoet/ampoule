//! Profile a pinned warm pack through the original tree path or direct mapping.
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::time::Instant;

use ampoule_carboy::{sha256_of, CarboyWriter};
use ampoule_sandbox::DiskWriter;
use potion::{from_hex, Store};
use potion_store::FolderStore;

fn main() {
    let args: Vec<_> = std::env::args().skip(1).collect();
    let [mode, root, pin, volume] = args.as_slice() else {
        panic!("warm seed|tree|direct STORE DIGEST SOURCE_OR_VOLUME");
    };
    let digest = from_hex(pin).expect("a 64-digit pin");
    let store = FolderStore::new(root);
    if mode == "seed" {
        assert_eq!(store.keep(Path::new(volume)).expect("seed pack"), digest);
        return;
    }
    let ms = |start: Instant| start.elapsed().as_secs_f64() * 1000.0;
    let work = tempfile::tempdir_in(volume).expect("private scratch");
    let start = Instant::now();
    store.check(&digest).expect("check pin");
    let fetch = ms(start);
    let at = Instant::now();
    let path = store.image_path(&digest);
    let size = path.metadata().expect("store image").len();
    let (tree, image, bytes) = match mode.as_str() {
        "tree" => {
            let folder = work.path().join("tree");
            store.write_tree(&digest, &folder).expect("verified tree");
            let tree = ms(at);
            let image = work.path().join("world.img");
            let now = Instant::now();
            let disk = CarboyWriter
                .write(&folder, &image, &AtomicBool::new(false))
                .expect("disk and sidecar");
            let elapsed = ms(now);
            let mapped = carboy_fs::MappedImage::open(&image).expect("rebuilt image");
            assert_eq!(mapped.image().digest(), digest);
            (tree, elapsed, disk.bytes + disk.sidecar_bytes)
        }
        "direct" => {
            let mapped = store.verified_image(&digest).expect("verified pack");
            let tree = ms(at);
            let now = Instant::now();
            let side = work.path().join("world.img.sidecar");
            carboy_erofs::write_sidecar(&mapped.image(), &side).expect("sidecar");
            let (_, image_bytes) = sha256_of(&path).expect("hash pack");
            let (_, side_bytes) = sha256_of(&side).expect("hash sidecar");
            assert_eq!(image_bytes, mapped.bytes().len() as u64);
            (tree, ms(now), image_bytes + side_bytes)
        }
        _ => panic!("unknown mode"),
    };
    work.close().expect("remove temporary outputs");
    let wall = ms(start);
    println!(
        r#"{{"digest":"{pin}","passed":true,"store_bytes":{size},"image_bytes":{bytes},"install_ms":{fetch},"tree_ms":{tree},"image_ms":{image},"total_ms":{wall}}}"#
    );
}
