//! For the tests here: a core with the settings and nothing else.

pub use deckhand_engine::engine::*;

pub mod testing {
    use deckhand_protocol::{command::Command, view::ViewName};

    pub use deckhand_engine::engine::testing::{probe::may, *};

    use crate::{
        engine::{
            Cx,
            above::Above,
            command::{AnyCommand, by},
        },
        model::{Domain, Domains, News, Part, rows::state},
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

    static DOMAINS: Domains = Domains {
        parts: &[Part::of::<Settings>(), Part::of::<probe::Probe>(), Part::of::<Listener>()],
        commands,
        views: |view, see, into| {
            if view == ViewName::Settings {
                into.settings = settings::settings(see).into();
            }
            probe::view(view, see, into);
        },
        names_agents: probe::names_agents,
        above: Above { keeping: settings::FOR_ENGINE, ..probe::ABOVE },
    };
    fn commands(command: &Command) -> Box<dyn AnyCommand + '_> {
        match command {
            Command::SettingSet(it) => by::<Settings, _>(it),
            Command::TokenCopyControl(it) => by::<Settings, _>(it),
            other => probe::command(other).unwrap_or(Box::new(probe::Nobodys)),
        }
    }
    static CAST: Cast = Cast { domains: &DOMAINS, is_on: probe::is_on, says: probe::says, at_the_end: |_| {}, at_first: |_| {} };
    deckhand_engine::desk!(CAST);
}
