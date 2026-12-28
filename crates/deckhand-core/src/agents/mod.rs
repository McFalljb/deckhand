//! The adapters of Codex, Antigravity and Copilot.

mod antigravity;
mod codex;
mod copilot;
pub use antigravity::{Antigravity, AuthAtStart};

pub(crate) use codex::DIALECT;
pub use codex::{Codex, codex_titles};
pub use copilot::{Copilot, copilot_skills};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{activity::Seen, id::AgentId};

#[derive(Debug, Clone, PartialEq)]
struct Startup {
    agent: AgentId,
    until: Moment,
    latest: u64,
    auth: Option<Seen>,
}

state! {
    pub struct Agents {
        /// Only the terminal that we just started, never one that we adopted.
        signing_in: Live<ChildKey, Startup>,
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Agents {
    fn hear(cx: &mut crate::engine::Cx<'_>, news: &crate::model::News) {
        if let Some(news) = news.of() {
            antigravity::hear(cx, news);
        }
    }
    fn next(model: &crate::model::Model, now: crate::engine::Now) -> Option<deckhand_holder_wire::Moment> {
        antigravity::next(model, now).into_iter().chain(model[Agents].signing_in.iter().map(|(_, start)| start.until)).min()
    }
    fn due(cx: &mut crate::engine::Cx<'_>) {
        antigravity::due(cx);
        let gone: Vec<_> = cx.model[Agents].signing_in.iter().filter(|(_, start)| start.until <= cx.now().mono).map(|(k, _)| *k).collect();
        for child in gone {
            if let Some(Startup { agent, auth: Some(seen), .. }) = cx.model[Agents].signing_in.remove(&child)
                && crate::launch::runs_now(cx.model, child)
                && crate::harness::started(cx.model, agent).is_some_and(|it| it.child == child && it.terminal)
                && crate::activity::record(cx.model, agent).is_some_and(|it| it.dialogs().next().is_none())
            {
                let _ = crate::activity::saw(cx, agent, child, seen);
            }
        }
    }
}

stubs! {
Agents;}
