//! What each agent is doing, and whom to tell: one record per agent, `wait`, notices.

mod notices;

use deckhand_protocol::{
    agent::AgentRow,
    id::{AgentId, NoticeId},
    message::NewsSeen,
    table::Table,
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

stubs! {
    desk: NoticeClear NoticePost AskAnswer;
    agents: AgentReport AgentStatus AgentList AgentWatch AgentUnwatch Wait AskUser;
}
