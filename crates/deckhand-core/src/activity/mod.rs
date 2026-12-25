//! What each agent is doing, and whom to tell: one record per agent, its news with `wait`, and notices. What a domain above has
//! to tell an agent, it puts among those news.
//!
//! **The door for the domains above:**
//!
//! | Who | When | Says |
//! |---|---|---|
//! | whoever makes an agent | in that unit, after `policy::begins` | `comes`, and with its program `began` |
//! | whoever has one go on, or has its tab again | in that unit | `again`, and with its program `began` |
//! | whoever has its tab | its program was let go of; it goes for good; it moves, is renamed, or the user types there | `ended`, `forgotten`, `known`, `taken_over` |
//! | whoever reads what one without a terminal prints | as it comes, and at its end | `saw`, as an integration says it with `agent.report`, and `was_read` |
//! | whoever gives it a prompt, or ends it | in that unit | `prompted`, `stops` |
//! | whoever has something to tell it | in the unit in which it happened | `tell` |
//! | whoever asks the user for it | when the question comes, and when it goes | `asked`, `answered` |
//! | whoever has a command that names one | in its `about` | `find` and `target`; `goes_on` for one that ended |
//! | whoever tells somebody something of one, or of a tab | first | `is_shown`, `is_tab_shown` |
//!
//! That a program ended, `launch` tells this domain itself. What an integration saw, and that an agent does something else, is
//! `News` for the domains above.

mod agents;
mod news;
mod notices;
#[cfg(test)]
pub(crate) mod proofs;
mod report;
mod shown;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::{ActivityState, Seen},
    id::{AgentId, AskId, NoticeId, TabId},
    news::Queue,
    table::Table,
    view::AskRow,
};

pub use agents::{Account, Known, New, Title, again, answered, asked, began, comes, does, ended, forgotten, known, mute, prompted, stops, taken_over, warned, was_read};
pub use news::{seen as news_seen, tell};
#[cfg(test)]
pub(crate) use notices::proofs::the_bell_holds_so_many_and_takes_one_post_in_so_long;
pub use notices::{InFront, Notice, Turn, bell, clear, in_front, kind_of, mark_read, post, posted, ring};
pub use report::{AtItsStart, flags_are_the_users, saw};
pub use shown::{agents, event_for, find, goes_on, in_tab, is_shown, is_tab_shown, target};

use crate::{
    engine::{Cx, Now, command::stubs},
    model::{self, Domain, Model, rows::state},
    views::See,
};

state! {
    pub struct Activity {
        /// Who each agent is, and what nobody would say again.
        agents: Kept<AgentId, agents::Agent> = "agents",
        /// What it does. Each has both.
        doing: Live<AgentId, agents::Doing>,
        /// Whom it started, by what those say themselves (`Agent::whose`).
        children: Live<AgentId, std::collections::BTreeSet<AgentId>>,
        /// What it was started for, once it is there.
        results: Kept<AgentId, agents::Said> = "agent_results",
        /// What it has to be told. (Part 2 puts it into the store.)
        news: Live<AgentId, Queue>,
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
    /// What its integration saw, all of one report, without the secrets in its texts. What the agent does by it is known here already:
    /// this is for whoever needs more of it.
    Saw { agent: AgentId, seen: Seen },
    /// It does something else than before.
    Changed { agent: AgentId, from: ActivityState, to: ActivityState },
    /// Another conversation runs in it now. What was for the one before isn't for this one.
    Apart(AgentId),
    /// It is gone for good.
    Gone(AgentId),
    /// Something for a banner or a sound. `again`: the same thing rang for the same a moment ago.
    Rang { id: NoticeId, notice: Box<Notice>, again: bool },
}
impl Domain for Activity {
    fn start(cx: &mut Cx<'_>) {
        agents::start(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        agents::hear(cx, news);
    }
    fn next(&self, now: Now) -> Option<Moment> {
        agents::next(self, now)
    }
    fn due(cx: &mut Cx<'_>) {
        agents::due(cx);
    }
    fn check(model: &Model) {
        agents::check(model);
        notices::check(model);
    }
}

/// What agents ask: with `ask_user`, and in their own terminals.
pub fn in_confirmations(_: &See<'_>, _: &mut Table<AskId, AskRow>) {}

stubs! {
    desk: AskAnswer;
    agents: AgentWatch AgentUnwatch AskUser Wait;
}
