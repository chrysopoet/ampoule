//! The fake disk writer passes the contract of the port.

use poet_sandbox::DiskWriter;
use poet_sandbox_testkit::disk_contract::Subject;
use poet_sandbox_testkit::FakeDiskWriter;

struct Fake;

impl Subject for Fake {
    fn writer(&self) -> Box<dyn DiskWriter> {
        Box::new(FakeDiskWriter::default())
    }
}

poet_sandbox_testkit::disk_contract!(Fake);
