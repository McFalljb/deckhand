//! For the tests here: a core with what `launch` stands on, and whoever wants its programs (`launch::testing`).

pub use deckhand_engine::engine::*;

pub mod testing {
    pub use deckhand_engine::engine::testing::*;
    use deckhand_settings::Settings;

    pub use crate::policy::testing::{check_all, is_on, may};
    use crate::{
        engine::{Cx, testing::probe::Word},
        launch::{self, Launches},
        model::{self, Domain, rows::state},
        policy::Policy,
        terminal::Terminals,
    };

    state! {
        /// It owns what a test has started.
        pub struct Owners {}
    }
    #[allow(dead_code, reason = "it tells nothing")]
    pub enum News {}
    impl Domain for Owners {
        fn hear(cx: &mut Cx<'_>, news: &model::News) {
            if let Some(news) = news.of() {
                launch::testing::launched(cx, news, |_, _| false);
            }
        }
    }

    fn says(cx: &mut Cx<'_>, what: &str, with: &str, rest: &str) -> Word {
        if what == "start" { Word::Ends(launch::testing::starts(cx, with)) } else { probe::says(cx, what, with, rest) }
    }
    static CAST: Cast = Cast { is_on, says, at_the_end: check_all, ..cast!(Settings, Policy, Terminals, Launches, Owners) };
    deckhand_engine::desk!(CAST);
}
