//! For the tests here: a core with the policy, and with the settings: their view has it.

pub use deckhand_engine::engine::*;

pub mod testing {
    use deckhand_protocol::{
        command::Command,
        view::{ViewName, Views},
    };

    pub use deckhand_engine::engine::testing::*;
    use deckhand_settings::{self as settings, Settings};

    pub use crate::policy::testing::{check_all, is_on, may};
    use crate::{
        engine::{
            above::Above,
            command::{AnyCommand, by},
        },
        model::{Domains, Part},
        policy::{self, Policy},
        views::See,
    };

    pub const OF_POLICY: Domains = Domains {
        parts: &[Part::of::<Settings>(), Part::of::<Policy>(), Part::of::<probe::Probe>()],
        commands,
        views,
        names_agents: probe::names_agents,
        above: Above { keeping: settings::FOR_ENGINE, rights: policy::FOR_ENGINE, ..probe::ABOVE },
    };
    static DOMAINS: Domains = OF_POLICY;
    fn views(view: ViewName, see: &See<'_>, into: &mut Views) {
        if view == ViewName::Settings {
            let mut all = settings::settings(see);
            policy::in_settings(see, &mut all);
            into.settings = Some(all);
        }
        probe::view(view, see, into);
    }
    pub fn commands(command: &Command) -> Box<dyn AnyCommand + '_> {
        match command {
            Command::PolicySet(it) => by::<Policy, _>(it),
            Command::StandingApprovalAdd(it) => by::<Policy, _>(it),
            Command::StandingApprovalRevoke(it) => by::<Policy, _>(it),
            other => probe::command(other).unwrap_or(Box::new(probe::Nobodys)),
        }
    }
    static CAST: Cast = Cast { domains: &DOMAINS, is_on, says: probe::says, at_the_end: check_all, at_first: |_| {} };
    deckhand_engine::desk!(CAST);
}
