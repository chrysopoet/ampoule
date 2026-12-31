//! The kept-copy contract against `DiskKept`, cloning and copying.

use std::path::Path;

use poet_sandbox::{Cloner, KeptCopies};
use poet_sandbox_clone::{DiskCloner, DiskKept, Strategy};

struct With(Strategy);

impl poet_sandbox_testkit::kept_contract::Subject for With {
    fn cloner(&self, base: &Path, kept: &Path) -> Box<dyn Cloner> {
        Box::new(DiskCloner::with_strategy(base, self.0).with_kept(kept))
    }

    fn kept(&self, kept: &Path) -> Box<dyn KeptCopies> {
        Box::new(DiskKept::new(kept))
    }
}

mod cloning {
    use super::*;
    poet_sandbox_testkit::kept_contract!(With(Strategy::Clone));
}

mod copying {
    use super::*;
    poet_sandbox_testkit::kept_contract!(With(Strategy::Copy));
}
