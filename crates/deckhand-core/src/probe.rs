//! What the domains do for a script of the tests (`engine::testing::probe`), and whoever owns programs there.

use deckhand_protocol::{
    command::{Command, desk::NoticeKind},
    view::{ViewName, Views},
};

use crate::{
    activity,
    engine::{self, Cx, command::AnyCommand},
    harness,
    launch::{
        Owner,
        testing::{launched, starts},
    },
    ledger, memory,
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
            cx.model[Probe].adds("holder", &format!("{news:?}"));
        }
        if let Some(news) = news.of() {
            let is_an_agents = |model: &Model, whose: &Owner| match whose {
                Owner::Tab(tab) => model[Sessions].tab(*tab).is_ok_and(|tab| tab.agent.is_some()),
                Owner::Agent(agent) => model[Sessions].has_child(*agent),
                _ => false,
            };
            launched(cx, news, is_an_agents);
        }
        if let Some(news) = news.of::<ledger::News>() {
            cx.model[Probe].adds("ledger", &format!("{news:?}"));
        }
        if let Some(news) = news.of::<memory::News>() {
            cx.model[Probe].adds("memory", &format!("{news:?}"));
        }
        if let Some(activity::News::Rang { notice, again, .. }) = news.of()
            && cx.model[Probe].row("listens").is_some()
        {
            cx.model[Probe].adds("rang", &format!("{:?}{}", notice.kind, if *again { " again" } else { "" }));
        }
        if let Some(harness::News::Composed { held, how }) = news.of() {
            cx.model[Probe].adds("composed", &format!("{} {how:?}", held.1));
        }
    }
}
/// What was said of texts for an agent's terminal, each by its number.
#[cfg(test)]
pub fn composed(model: &Model) -> Vec<(u64, harness::How)> {
    use harness::How::{Dropped, Taken, Unsure};
    let how = |how: &str| [Taken, Dropped, Unsure].into_iter().find(|it| format!("{it:?}") == how).expect("one of them");
    model[Probe].live("composed").unwrap_or_default().lines().map(|line| line.split_once(' ').map(|(n, is)| (n.parse().unwrap(), how(is))).unwrap()).collect()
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
