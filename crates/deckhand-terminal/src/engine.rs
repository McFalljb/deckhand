//! For the tests here: a core with terminals, the settings that they go by, and whoever wants the children (`launch`).

pub use deckhand_engine::engine::*;

pub mod testing {
    use deckhand_protocol::command::Command;

    pub use deckhand_engine::engine::testing::*;

    use crate::{
        engine::{
            above::Above,
            command::{AnyCommand, by},
        },
        launch::Launches,
        model::{Domains, Part},
        settings::{self, Settings},
        terminal::{self, Terminals},
    };

    static DOMAINS: Domains = Domains {
        parts: &[Part::of::<Settings>(), Part::of::<Terminals>(), Part::of::<Launches>(), Part::of::<probe::Probe>()],
        commands,
        views: probe::view,
        names_agents: probe::names_agents,
        above: Above { keeping: settings::FOR_ENGINE, terminals: terminal::FOR_ENGINE, ..probe::ABOVE },
    };
    fn commands(command: &Command) -> Box<dyn AnyCommand + '_> {
        match command {
            Command::SettingSet(it) => by::<Settings, _>(it),
            other => probe::command(other).unwrap_or(Box::new(probe::Nobodys)),
        }
    }
    static CAST: Cast = Cast { domains: &DOMAINS, is_on: probe::is_on, says: probe::says, at_the_end: |_| {}, at_first: |_| {} };
    deckhand_engine::desk!(CAST);
}
