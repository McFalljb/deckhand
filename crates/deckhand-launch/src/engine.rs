//! For the tests here: a core with what `launch` stands on, and whoever wants its programs (`launch::testing`).

pub use deckhand_engine::engine::*;

pub mod testing {
    use deckhand_protocol::command::Command;

    pub use deckhand_engine::engine::testing::*;
    use deckhand_settings::{self as settings, Settings};

    pub use crate::policy::testing::{check_all, is_on, may};
    use crate::{
        engine::{
            Cx,
            above::Above,
            command::AnyCommand,
            testing::probe::{Probe, Word},
        },
        launch::{self, Launches},
        model::{Domain, Domains, News, Part, rows::state},
        policy::{self, Policy},
        terminal::{self, Terminals},
    };

    state! {
        /// It owns what a test has started.
        pub struct Owners {}
    }
    impl Domain for Owners {
        fn hear(cx: &mut Cx<'_>, news: &News) {
            if let Some(news) = news.of() {
                launch::testing::launched(cx, news, |_, _| false);
            }
        }
    }

    static DOMAINS: Domains = Domains {
        parts: &[Part::of::<Settings>(), Part::of::<Policy>(), Part::of::<Terminals>(), Part::of::<Launches>(), Part::of::<Probe>(), Part::of::<Owners>()],
        commands,
        views: probe::view,
        names_agents: probe::names_agents,
        above: Above { keeping: settings::FOR_ENGINE, rights: policy::FOR_ENGINE, terminals: terminal::FOR_ENGINE, programs: launch::FOR_ENGINE, ..probe::ABOVE },
    };
    fn commands(command: &Command) -> Box<dyn AnyCommand + '_> {
        probe::command(command).unwrap_or(Box::new(probe::Nobodys))
    }
    fn says(cx: &mut Cx<'_>, what: &str, with: &str, rest: &str) -> Word {
        if what == "start" { Word::Ends(launch::testing::starts(cx, with)) } else { probe::says(cx, what, with, rest) }
    }
    static CAST: Cast = Cast { domains: &DOMAINS, is_on, says, at_the_end: check_all };
    deckhand_engine::desk!(CAST);
}
