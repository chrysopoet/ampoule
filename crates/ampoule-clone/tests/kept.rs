//! The kept-copy contract (ADR 0053) against `DiskKept`, cloning and copying.

use std::path::Path;

use ampoule_clone::{DiskCloner, DiskKept, Strategy};
use ampoule_sandbox::{Cloner, KeptCopies};

struct With(Strategy);

impl ampoule_testkit::kept_contract::Subject for With {
    fn cloner(&self, base: &Path, kept: &Path) -> Box<dyn Cloner> {
        Box::new(DiskCloner::with_strategy(base, self.0).with_kept(kept))
    }

    fn kept(&self, kept: &Path) -> Box<dyn KeptCopies> {
        Box::new(DiskKept::with_strategy(kept, self.0))
    }
}

mod cloning {
    use super::*;
    ampoule_testkit::kept_contract!(With(Strategy::Clone));
}

mod copying {
    use super::*;
    ampoule_testkit::kept_contract!(With(Strategy::Copy));
}
