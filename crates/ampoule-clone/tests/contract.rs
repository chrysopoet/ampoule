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

/// ADR 494k: a copy whose snapshots carboy's walk reads keeps the core's rule, on the contract's
/// model of generated edits (the case the `cloning` module also runs, named here as a claim's check).
#[test]
fn a_copy_read_with_carboys_walk_matches_the_model_of_generated_edits() {
    ampoule_testkit::workspace_contract::the_changes_match_a_model_of_generated_edits(&With(
        Strategy::Clone,
    ));
}
