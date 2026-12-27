//! For the tests here: a core with all that memory stands on, and somebody who hears its news.

pub use deckhand_engine::engine::*;

pub mod testing {
    pub use deckhand_engine::engine::testing::*;
    use deckhand_launch::Launches;
    use deckhand_policy::{
        Policy,
        testing::{check_all, is_on},
    };
    use deckhand_settings::Settings;
    use deckhand_terminal::Terminals;

    use crate::{
        engine::Cx,
        ledger::{self, Ledger},
        memory::{self, Memory},
        model::{self, Domain, rows::state},
        workspace::{AllAbove, Workspace},
    };

    state! {
        /// Somebody above, who hears of it: `live["memory"]` has what was said.
        pub struct Listener {}
    }
    #[allow(dead_code, reason = "it tells nothing")]
    pub enum News {}
    impl Domain for Listener {
        fn hear(cx: &mut Cx<'_>, news: &model::News) {
            if let Some(news) = news.of::<memory::News>() {
                cx.model[probe::Probe].adds("memory", &format!("{news:?}"));
            }
        }
    }

    /// (nobody here keeps anything else for a project)
    const NOBODY_ABOVE: AllAbove = AllAbove::new(&[]);
    // (whoever asks git of a folder has it from `launch`, and that asks who speaks for the holder)
    static CAST: Cast = Cast { is_on, says: ledger::testing::says, at_the_end: check_all, ..cast!(Settings, Policy, Terminals, Launches, Workspace, Ledger, Memory, Listener; NOBODY_ABOVE) };
    deckhand_engine::desk!(CAST);
}
