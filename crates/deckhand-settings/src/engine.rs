//! For the tests here: a core with the settings and nothing else.

pub use deckhand_engine::engine::*;

pub mod testing {
    pub use deckhand_engine::engine::testing::{probe::may, *};

    use crate::{
        engine::Cx,
        model::{Domain, News, rows::state},
        settings::{self, Settings},
    };

    state! {
        /// Somebody above, who hears of it: with a row `listens`, `live["settings"]` has what was said.
        pub struct Listener {}
    }
    impl Domain for Listener {
        fn hear(cx: &mut Cx<'_>, news: &News) {
            if let Some(news) = news.of::<settings::News>().filter(|_| cx.model[probe::Probe].row("listens").is_some()) {
                cx.model[probe::Probe].adds("settings", &format!("{news:?}"));
            }
        }
    }

    static CAST: Cast = cast!(Settings, Listener);
    deckhand_engine::desk!(CAST);
}
