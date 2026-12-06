//! The fake disk writer passes the contract of the port.

use ampoule_sandbox::DiskWriter;
use ampoule_testkit::disk_contract::Subject;
use ampoule_testkit::FakeDiskWriter;

struct Fake;

impl Subject for Fake {
    fn writer(&self) -> Box<dyn DiskWriter> {
        Box::new(FakeDiskWriter::default())
    }
}

ampoule_testkit::disk_contract!(Fake);
