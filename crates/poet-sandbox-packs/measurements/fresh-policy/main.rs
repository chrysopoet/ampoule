//! Count install requests when a second workspace first asks for a kept pack.
use poet_sandbox_packs::testkit::{Behaviour, FakeWorld};
use poet_sandbox_packs::{read_lock, PackRef, Packs};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let dir = tempfile::tempdir()?;
    let packs = Packs::new(dir.path().join("store"));
    let node = PackRef::parse("node@26.14.0")?;
    let seed = dir.path().join("seed/policy.lock");
    let new = dir.path().join("fresh/policy.lock");
    let world = FakeWorld::new(Behaviour::Writes(vec![(
        "bin/node".into(),
        b"sample".to_vec(),
    )]));
    let writer = poet_sandbox_image::CarboyWriter;
    let first = packs.ensure(&node, Some(&seed), Some(&world), &writer, &|_| {})?;
    let before = world.plans().len();
    assert_eq!(before, 1);
    assert!(!new.exists());
    let fresh = packs.ensure(&node, Some(&new), Some(&world), &writer, &|_| {})?;
    assert_eq!(fresh, first);
    assert_eq!(read_lock(&seed)?.packs(), read_lock(&new)?.packs());
    let installs = world.plans().len() - before;
    println!(r#"{{"seed":{before},"fresh":{installs}}}"#);
    Ok(())
}
