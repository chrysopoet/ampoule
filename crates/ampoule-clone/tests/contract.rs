//! The workspace contract, for each strategy of the adapter.

use std::path::Path;

use ampoule_clone::{DiskCloner, Strategy};
use ampoule_sandbox::Cloner;

struct With(Strategy);

impl ampoule_testkit::workspace_contract::Subject for With {
    fn cloner(&self, base: &Path) -> Box<dyn Cloner> {
        Box::new(DiskCloner::with_strategy(base, self.0))
    }
}

mod cloning {
    use super::*;
    ampoule_testkit::workspace_contract!(With(Strategy::Clone));
}

mod copying {
    use super::*;
    ampoule_testkit::workspace_contract!(With(Strategy::Copy));
}
