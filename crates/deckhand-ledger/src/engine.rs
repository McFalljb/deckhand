//! For the tests here: a core with the ledger, and with the policy, by which agents may change something.

pub use deckhand_engine::engine::*;

pub mod testing {
    pub use deckhand_engine::engine::testing::*;
    pub use deckhand_policy::testing::is_on;
    use deckhand_policy::{Policy, testing::check_all};

    use crate::{
        engine::{Cx, testing::probe::Word},
        ledger::{self, Ledger},
    };

    fn says(cx: &mut Cx<'_>, what: &str, with: &str, rest: &str) -> Word {
        match ledger::testing::says(cx, what, with, rest) {
            Word::Unknown => probe::says(cx, what, with, rest),
            it => it,
        }
    }
    static CAST: Cast = Cast { is_on, says, at_the_end: check_all, ..cast!(Policy, Ledger) };
    deckhand_engine::desk!(CAST);
}
