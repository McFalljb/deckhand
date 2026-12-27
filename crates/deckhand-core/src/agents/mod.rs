//! The adapters of Codex, Antigravity and Copilot.

mod antigravity;
mod copilot;
pub use antigravity::{Antigravity, AuthAtStart};

pub use copilot::{Copilot, copilot_skills};

use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
};
use deckhand_holder_wire::{ChildKey, Moment};

state! {
    pub struct Agents {
        /// Only the terminal that we just started, never one that we adopted.
        signing_in: Live<ChildKey, Moment>,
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
        antigravity::next(model, now).into_iter().chain(model[Agents].signing_in.iter().map(|(_, at)| *at)).min()
    }
    fn due(cx: &mut crate::engine::Cx<'_>) {
        antigravity::due(cx);
        let gone: Vec<_> = cx.model[Agents].signing_in.iter().filter(|(_, at)| **at <= cx.now().mono).map(|(k, _)| *k).collect();
        for child in gone {
            cx.model[Agents].signing_in.remove(&child);
        }
    }
}

stubs! {
Agents;}
