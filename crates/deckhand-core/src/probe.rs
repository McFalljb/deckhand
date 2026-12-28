//! What the domains do for a script of the tests (`engine::testing::probe`), and whoever owns programs there.

use deckhand_protocol::{
    command::{Command, desk::NoticeKind},
    view::{ViewName, Views},
};

use crate::{
    activity,
    engine::{self, Cx, command::AnyCommand},
    launch::{
        Owner,
        testing::{launched, starts},
    },
    ledger,
    model::{Domain, Model, News as AnyNews, rows::state},
    sessions::Sessions,
    tables, terminal,
    views::See,
};
pub use crate::{
    engine::testing::probe::*,
    launch::testing::{AGENT, closes, gone, launch, owner, plan, spec},
};

state! {
    /// It hears the domains for the scripts, and what they own is in `Probe`.
    pub struct Owners {}
}
pub enum News {}
impl Domain for Owners {
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        if let Some(news) = news.of::<terminal::News>() {
            match news {
                terminal::News::StdioOutput { child, offset, bytes } => cx.model[Probe].adds("holder", &format!("StdioOutput({child:?}, {offset}, {}B)", bytes.len())),
                terminal::News::StdioErrors { child, offset, bytes } => cx.model[Probe].adds("holder", &format!("StdioErrors({child:?}, {offset}, {}B)", bytes.len())),
                _ => cx.model[Probe].adds("holder", &format!("{news:?}")),
            }
        }
        if let Some(news) = news.of() {
            let has_owner = |model: &Model, whose: &Owner| match whose {
                Owner::Tab(tab) => {
                    model[Sessions].tab(*tab).is_ok_and(|tab| tab.agent.is_some() || tab.kind == crate::sessions::Kind::Shell) || crate::harness::installer(model).is_some_and(|it| it.tab == *tab)
                }
                Owner::Agent(agent) => {
                    // The holder proofs start native channels through Harnesses without a session.
                    // Only the exact running child belongs to that standalone launch.
                    model[Sessions].has_child(*agent)
                        || matches!(news, crate::launch::News::Runs { child, .. } | crate::launch::News::Over { child, .. }
                            if crate::harness::started(model, *agent).is_some_and(|it| !it.terminal && it.child == *child))
                }
                Owner::Run(run) => crate::jobs::owns_child(model, run),
                Owner::Service(service) => crate::services::lookup(model, service).ok().flatten().is_some(),
                _ => false,
            };
            launched(cx, news, has_owner);
        }
        if let Some(news) = news.of::<ledger::News>() {
            cx.model[Probe].adds("ledger", &format!("{news:?}"));
        }
    }
}
/// One view is there or isn't, and `engine::stand_in` shows its own.
pub fn comes_or_goes(view: ViewName, see: &See<'_>, into: &mut Views) {
    engine::stand_in::shows(view, see, into);
    engine::testing::probe::comes_or_goes(view, see, into);
}

/// Every command as it is, but for those that are a script.
pub(crate) fn handlers(command: &Command) -> Box<dyn AnyCommand + '_> {
    is_a_script(command).map_or_else(|| tables::handlers(command), |it| it as _)
}
/// The words of a script that are about a domain.
pub fn says(cx: &mut Cx<'_>, what: &str, with: &str, rest: &str) -> Word {
    match what {
        "bell" => activity::post(cx, NoticeKind::Finished, with, None),
        "start" => return Word::Ends(starts(cx, with)),
        _ => return ledger::testing::says(cx, what, with, rest),
    }
    Word::Said
}
