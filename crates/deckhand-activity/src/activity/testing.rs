//! Agents, for the tests of this domain and of those above it.

use deckhand_protocol::{
    activity::Reporter,
    caller::{AgentRole, Placement},
    id::{SessionId, TabId},
};

use super::{Known, New, Title};
pub use crate::limits::{ENDED_AGENTS_KEPT_MAX, NOTICE_POSTS_EVERY, RESULT_WAIT};
use crate::model::place::Words;

/// Agent `n` is in the tab and the session of that number, and reports over a link.
pub fn new(n: u64) -> New {
    let title = Title { text: Words::new(&format!("no {n}")), by_user: false };
    let known = Known { tab: Some(TabId::here(n)), session: Some(SessionId::here(n)), placement: Placement::Host, account: None, folder: None, title: Some(title), result_file: None };
    New { role: AgentRole::TabAgent, harness: "pi".parse().unwrap(), parent: None, reporter: Reporter::Link, answers: false, known }
}
