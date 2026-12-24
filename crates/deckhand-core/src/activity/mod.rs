//! What each agent is doing, and whom to tell: one record per agent, its news with `wait`, and notices. What a domain above has
//! to tell an agent, it puts among those news.

mod notices;

use deckhand_protocol::{
    agent::AgentRow,
    id::{AgentId, AskId, NoticeId},
    message::NewsSeen,
    table::Table,
    view::AskRow,
};

pub use notices::{Notice, bell, post};

use crate::{
    engine::{Cx, command::stubs},
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Activity {
        notices: Kept<NoticeId, Notice> = "notices",
    }
}
#[derive(Debug)]
pub enum News {}
impl Domain for Activity {}

pub fn agents(_: &See<'_>) -> Option<Table<AgentId, AgentRow>> {
    None
}
/// The agent whose link this is was shown its news.
pub fn news_seen(_: &mut Cx<'_>, _: NewsSeen) {}

/// What agents ask: with `ask_user`, and in their own terminals.
pub fn in_confirmations(_: &See<'_>, _: &mut Table<AskId, AskRow>) {}

stubs! {
    desk: NoticeClear NoticePost AskAnswer;
    agents: AgentReport AgentStatus AgentList AgentWatch AgentUnwatch AskUser Wait;
}
