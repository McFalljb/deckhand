//! Claude Code's hooks and terminal feed Activity. Only what the user sees beside that record lives here.

mod accounts;
mod cards;
mod disk;
mod history;
mod lists;
mod mode;
#[cfg(test)]
mod proofs;
mod report;
mod screen;
mod start;
mod tasks;

pub(crate) use history::in_status;
#[cfg(test)]
pub(crate) use proofs::StandIn;
pub(crate) use report::Hooks;
pub(crate) use start::Code;

use crate::{
    activity,
    engine::{Cx, Now, command::stubs},
    harness,
    model::{self, Domain, Model, rows::state},
    terminal,
    views::See,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    id::{AgentId, TabId},
    table::Table,
    version::Release,
    view::{TabRow, TabShows},
};

state! {
    pub struct Claude {
        runs: Kept<AgentId, screen::Run> = "claude_runs",
        dismissed: Kept<(), Release> = "claude_version",
        cards: Live<AgentId, cards::Cards>,
        later: Live<(), Release>,
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Claude {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        match news.of() {
            Some(harness::News::Accounts(id)) => accounts::changed(cx, id),
            Some(harness::News::PutOff { harness, offer: deckhand_protocol::command::agents::OfferKind::Version }) if harness.as_str() == "claude" => {
                if let Some(version) = harness::installed(cx.model, harness).and_then(|it| it.program?.version) {
                    cx.model[Claude].later.insert((), version);
                }
            }
            _ => {}
        }
        if let Some(terminal::News::Status(child)) = news.of() {
            screen::changed(cx, *child);
        }
        match news.of() {
            Some(activity::News::Saw { agent, seen }) if report::ours(cx.model, *agent) => {
                screen::heard(cx, *agent, seen);
                cards::heard(cx, *agent, seen);
            }
            Some(activity::News::Changed { agent, from, to }) if report::ours(cx.model, *agent) => report::changed(cx, *agent, from, to),
            Some(activity::News::Gone(agent)) => {
                cx.model[Claude].runs.remove(agent);
                cx.model[Claude].cards.remove(agent);
            }
            Some(activity::News::Apart(agent)) => _ = cx.model[Claude].cards.remove(agent),
            _ => {}
        }
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        model[Claude].runs.iter().filter_map(|(_, run)| run.due()).min()
    }
    fn due(cx: &mut Cx<'_>) {
        screen::due(cx);
    }
    fn check(model: &Model) {
        for (_, cards) in model[Claude].cards.iter() {
            cards.check();
        }
    }
}

/// The user alone sees a harness's private lists. These are appended after the agent's own panels.
pub(crate) fn in_tabs(see: &See<'_>, tabs: &mut Table<TabId, TabRow>) {
    if !see.who.is_user() {
        return;
    }
    for row in tabs.0.values_mut() {
        let TabShows::Agent(tab) = &mut row.shows else { continue };
        if !report::ours(see.model, tab.agent) || !activity::is_shown(see, tab.agent) {
            continue;
        }
        if tab.banner.is_none() {
            tab.banner = screen::banner(see.model, tab.agent);
        }
        cards::show(see, tab);
        mode::show(see.model, tab);
        history::show(see.model, tab);
    }
}

stubs! {
Claude;}
