//! What each agent is doing, and whom to tell: one record per agent, its news with `wait`, and notices. What a domain above has
//! to tell an agent, it puts among those news.

mod notices;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    agent::AgentRow,
    id::{AgentId, AskId, NoticeId, TabId},
    message::NewsSeen,
    table::Table,
    view::AskRow,
};

#[cfg(test)]
pub(crate) use notices::proofs::the_bell_holds_so_many_and_takes_one_post_in_so_long;
pub use notices::{InFront, Notice, Turn, bell, clear, in_front, is_agent_shown, kind_of, mark_read, post, posted, ring};

use crate::{
    engine::{Cx, command::stubs},
    model::{Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Activity {
        notices: Kept<NoticeId, Notice> = "notices",
        /// The tabs that the user sees now.
        in_front: Live<TabId, InFront>,
        /// When each came that is there since a moment ago.
        rang: Live<NoticeId, Moment>,
        posted: Live<(), notices::Posted>,
    }
}
#[derive(Debug)]
pub enum News {
    /// Something for a banner or a sound. `again`: the same thing rang for the same a moment ago.
    Rang { id: NoticeId, notice: Box<Notice>, again: bool },
}
impl Domain for Activity {
    fn check(model: &Model) {
        notices::check(model);
    }
}

pub fn agents(_: &See<'_>) -> Option<Table<AgentId, AgentRow>> {
    None
}
/// The agent whose link this is was shown its news.
pub fn news_seen(_: &mut Cx<'_>, _: NewsSeen) {}

/// What agents ask: with `ask_user`, and in their own terminals.
pub fn in_confirmations(_: &See<'_>, _: &mut Table<AskId, AskRow>) {}

stubs! {
    desk: AskAnswer;
    agents: AgentReport AgentStatus AgentList AgentWatch AgentUnwatch AskUser Wait;
}
