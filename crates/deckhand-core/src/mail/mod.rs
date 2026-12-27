//! Mail between agents of every harness, and what an agent asks its user for. What an agent is told of it goes to its news in
//! `activity`, where `wait` finds it.
//!
//! The gate proposes `agent.send` with `propose_send`. `Questions` answers `wait` from the same record as `agent.inbox`.
//! **What others use:** `opens`, for whoever shows a file. A row of an agent's panel can open one, and whoever pressed that row is taken
//! to it (`panels`). What an agent leaves for its user to answer is in `items`.

mod admit;
mod ends;
mod inbox;
mod items;
mod message;
mod panels;
#[cfg(test)]
pub(crate) mod proofs;

use deckhand_files::secrets;
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    agent::AgentRef,
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::{AgentId, MailId, TabId},
    number::Count,
    table::Table,
    text::{Line, Wall, unseen},
    view::{AttentionView, TabRow, TabShows},
};

pub use admit::propose_send;
pub use ends::Questions;
pub use panels::opens;

use crate::{
    activity,
    engine::{Cx, Now, links},
    harness,
    model::{self, Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Mail {
        messages: Kept<MailId, message::Message> = "mail",
        rates: Kept<AgentId, (Wall, u64)> = "mail_rates",
        /// What agents ask, by the revision of the question.
        items: Kept<(AgentId, Count), items::Item> = "action_items",
        /// What there is to know of whoever asks.
        askers: Kept<AgentId, items::Asker> = "action_item_agents",
        panels: Live<(AgentId, Line), panels::Panel>,
        /// What the user pressed in one, as long as its integration is at it.
        presses: Live<Count, panels::Press>,
        /// The last number that a panel or a press got.
        last: Live<(), Count>,
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Mail {
    fn start(cx: &mut Cx<'_>) {
        ends::start(cx);
        let agents: Vec<_> = cx.model[Mail].askers.iter().map(|(id, _)| *id).collect();
        for agent in agents {
            items::mark(cx, agent);
        }
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        ends::next(model, now)
    }
    fn due(cx: &mut Cx<'_>) {
        ends::expire(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(harness::News::Composed { held, .. }) = news.of() {
            ends::composed(cx, *held);
        }
        if let Some(it) = news.of() {
            ends::hear(cx, it);
        }
        if let Some(activity::News::Gone(agent)) = news.of() {
            items::forgotten(cx, *agent);
            panels::go(cx, |whose, _| whose == *agent);
        }
        if let Some(activity::News::Shown(agent, revs)) = news.of() {
            items::tidies(cx, *agent, revs);
        }
        if let Some(links::News::Went(link)) = news.of() {
            panels::go(cx, |_, over| over == *link);
        }
    }
    fn check(model: &Model) {
        ends::check(model);
        items::check(model);
        panels::check(model);
    }
}

/// A question is of the place in its conversation where the agent asked it, and so is its answer.
pub struct WhereItAsked;
impl activity::Follows for WhereItAsked {
    fn is_at(&self, cx: &mut Cx<'_>, agent: AgentId, position: Option<&Line>) {
        if let Some(position) = position {
            items::is_at(cx, agent, position)
        } else {
            items::ends(cx, agent);
            ends::left(cx, agent);
        }
    }
}

/// An agent's panels, what it asks its user to do, and the texts and mail that wait for it.
pub fn in_tabs(see: &See<'_>, tabs: &mut Table<TabId, TabRow>) {
    for row in tabs.0.values_mut() {
        if let TabShows::Agent(it) = &mut row.shows {
            it.waiting_mail = inbox::waiting(see, it.agent);
            it.panels = Some(panels::shown(see, it.agent)).filter(|all| !all.is_empty());
            it.action_items = Some(items::shown(see, it.agent)).filter(|all| !all.is_empty());
        }
    }
}
pub fn in_attention(see: &See<'_>, into: &mut AttentionView) {
    if see.who.is_user() {
        into.mail = see.model[Mail].messages.iter().filter(|(_, m)| m.state == deckhand_protocol::command::agents::MailState::AwaitingApproval).count() as u32;
    }
}

// ---- what both parts need

/// The agent that asks, if it has a tab: what it leaves for the user is shown there and nowhere else.
fn in_its_tab(cx: &Cx<'_>) -> Result<AgentId, Refusal> {
    let own = if let Caller::Agent { agent, .. } = cx.caller { Some(*agent) } else { None };
    let is_in = |agent: &AgentId| cx.at().0.is_some_and(|tab| activity::in_tab(cx.model, tab) == Some(*agent));
    own.filter(is_in).ok_or_else(|| Refusal::new(ErrorCode::Unsupported, "You have no tab in which the user would see it. If you can't go on without an answer, use ask_user."))
}
/// The agent that the user means.
fn find(cx: &Cx<'_>, which: AgentRef) -> Result<AgentId, Refusal> {
    let agent = activity::find(&cx.see(), which)?;
    if activity::is_shown(&cx.see(), agent) { Ok(agent) } else { Err(activity::no_such_agent()) }
}
/// The number after this one. **No two are the same, not even of two cores, or once an older store was put back:** then the clock is
/// further on. (Set back, it only makes what the user saw before too new, and that is refused.)
fn next(last: Count, now: Now) -> Count {
    last.plus(1).max(Count::new(now.wall.ms().max(0).cast_unsigned()).unwrap_or_default())
}
/// What an agent wrote, as it is kept: without its secrets, and without what nobody sees.
fn cleaned(text: &str) -> String {
    secrets::hidden(text).chars().filter(|c| ['\n', '\t'].contains(c) || !unseen(*c)).collect()
}
fn line(it: &Line) -> Line {
    Line::cleaned(&cleaned(it.as_str()))
}
/// A name that an agent gives something, by which it is found.
fn is_name(name: &Line, most: usize, signs: &str) -> bool {
    let is_one = |c: char| c.is_ascii_alphanumeric() || signs.contains(c);
    (1..=most).contains(&name.as_str().len()) && name.as_str().chars().all(is_one)
}
fn refuse<T>(why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::new(ErrorCode::BadArguments, why))
}
