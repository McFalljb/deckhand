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
//! | whoever has something to tell it | in the unit in which it happened, and when it isn't wanted any more | `tell`, `withdraw` |
//! | whoever says something to it for another agent | in that unit. Whether that still waits, and for what, it can ask at any time | `says`, `held_up` |
//! | whoever speaks with its harness themselves | they hear `News::Untold`, and then when it was shown, or couldn't be | `takes`, `was_shown`, `wasnt_shown` |
//! | whoever keeps what it asked another agent | when it waits (`AllAbove`) | `Answered` |
//! | whoever has news that is for one place in its conversation | in each report that says where it is, before that takes any news along (`AllAbove`) | `Follows`, `revoke`, `is_held` |
//! | whoever has the tabs | one without an agent is looked at (`AllAbove`), changes, or goes | `Tabs`, `tab_changed`, `tab_went` |
//! | whoever asks the user for it | when the question comes, and when it goes | `asked`, `answered` |
//! | whoever has a command that names one | in its `about` | `find` and `target`; `goes_on` for one that ended |
//! | whoever tells somebody something of one, or of a tab | first | `is_shown`, `is_tab_shown` |
//!
//! That a program ended, `launch` tells this domain itself. What an integration saw, and that an agent does something else, is
//! `News` for the domains above.

mod agents;
mod asks;
mod fits;
mod news;
mod notices;
#[cfg(test)]
mod proofs;
mod report;
mod results;
mod shown;
mod stall;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod wait;
mod watch;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::{ActivityState, Seen},
    command::agents::WatchRow,
    id::{AgentId, AskId, MailId, NoticeId, TabId, TaskId},
    news::{Piece, Queue},
    number::Count,
    view::{ViewName, Views},
};

pub use agents::{
    Account, Known, New, Title, address, again, answered, asked, asks_there, began, comes, does, does_behind, ended, forgotten, interrupt_link, is_at, is_ending, is_linked, is_there, known, link,
    mute, never_ran, prompt_failed, prompted, stops, taken_over, warned, was_read,
};
pub use asks::{AskHandler, in_confirmations};
pub use news::{Voice, bind_sender, can_tell, has_unread_news, held_up, is_held, revoke, says, seen as news_seen, takes, tell, was_shown, wasnt_shown, withdraw};
pub use notices::{InFront, Notice, Turn, bell, clear, in_front, kind_of, mark_read, post, posted, ring, ring_with_banner};
pub use report::{AtItsStart, Follows, Hooks, as_it_is_kept, flags_are_the_users, record, saw, screen};
pub use shown::{account_of, agents, event_for, find, goes_on, harness_of, in_tab, is_shown, is_tab_shown, is_taken_over, no_such_agent, runs_on, signed_in, starter, target};
pub use wait::{Answer, Answered};
pub use watch::{Tab, Tabs, more_comes, tab_changed, tab_went};

use crate::{
    engine::{
        Cx, Now,
        above::{self, ForEngine},
        command::{commands, stubs},
        links,
    },
    model::{self, Domain, Model, rows::state},
    views::See,
};

stubs! {
Activity;}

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
        /// Who has files of results.
        files: Kept<AgentId, ()> = "agent_files",
        /// What each agent is to be told, by its number, and how far that is. The last that it was shown stay for a while.
        news: Kept<(AgentId, Count), Piece> = "agent_news",
        told: Kept<AgentId, news::Numbers> = "agent_told",
        /// All that a task gave of whose end such a piece tells.
        gave: Kept<(AgentId, TaskId), agents::Said> = "agent_task_results",
        /// What else there is to its news, and ends with the core: who takes some there now, and whether a turn runs.
        queues: Live<AgentId, Queue<news::By>>,
        waits: Live<wait::Reader, wait::Open>,
        /// What it asks the user.
        asks: Live<AskId, asks::Question>,
        watches: Kept<AgentId, Vec<WatchRow>> = "agent_watches",
        /// Something is still to come for these: `more_comes`.
        to_come: Live<(AgentId, &'static str), ()>,
        notices: Kept<NoticeId, Notice> = "notices",
        /// The tabs that the user sees now.
        in_front: Live<TabId, InFront>,
        /// When each came that is there since a moment ago.
        rang: Live<NoticeId, Moment>,
        posted: Live<(), notices::Posted>,
        /// The process that a task of its harness is.
        programs: Kept<(AgentId, TaskId), stall::Runs> = "agent_task_programs",
        /// What the last look at each of those found that could stand still. And whether somebody looks now.
        evidence: Live<stall::Who, stall::Evidence>,
        looks: Live<(), stall::Looks>,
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
    /// It sits idle and has to be told something, and nothing takes it there by itself. Once, until there is more, or until an attempt has
    /// ended (`was_shown`, `wasnt_shown`) and something is left. **That is a fact with a time:** ask what it `does` right before you do
    /// anything about it.
    Untold(AgentId),
    /// It says that it was shown news, up to some piece. How far each is now, `is_held` knows.
    Shown(AgentId, Vec<Count>),
    /// Which messages it actually saw (the last outstanding piece of each was acknowledged).
    MailShown(AgentId, Vec<MailId>),
    /// Something that it was to be told was taken back (`withdraw`, `revoke`). Whoever did that can have told it something else in the same
    /// unit, so only once that is done one can say whether anything is left for it to go on with.
    TakenBack(AgentId),
    /// A turn failed, also if something else still runs and its dot stays the same.
    FailedTurn { agent: AgentId, from: ActivityState },
    /// Something for a banner or a sound. No id if it wasn't collected. `again`: the same thing rang for the same a moment ago.
    Rang { id: Option<NoticeId>, notice: Box<Notice>, again: bool },
}
/// What it does for the engine.
pub const FOR_ENGINE: above::Agents = above::Agents { in_tab, is_shown, is_tab_shown, event_for, asked, answered, news_seen };
impl Domain for Activity {
    const FOR_ENGINE: ForEngine = ForEngine::Agents(FOR_ENGINE);
    commands! { AgentReport AgentStatus AgentList AgentWatch AgentUnwatch AskAnswer AskUser Wait }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        match view {
            ViewName::Agents => into.agents = agents(see),
            ViewName::Confirmations => into.confirmations.iter_mut().for_each(|all| in_confirmations(see, all)),
            _ => {}
        }
    }
    fn names_agents(view: ViewName) -> bool {
        view == ViewName::Agents
    }
    fn start(cx: &mut Cx<'_>) {
        agents::start(cx);
        results::start(cx);
        news::start(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        agents::hear(cx, news);
        if let Some(links::News::Went(link)) = news.of() {
            news::went(cx, *link);
        }
        if let Some(News::TakenBack(agent)) = news.of() {
            watch::looks(cx, *agent, None);
        }
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        let its = &model[Activity];
        [agents::next(its, now), asks::next(its), wait::next(model, now), news::next(its, now), stall::next(model, now)].into_iter().flatten().min()
    }
    fn due(cx: &mut Cx<'_>) {
        let now = cx.now();
        agents::due(cx);
        asks::due(cx, now);
        wait::due(cx, now);
        stall::due(cx, now);
        // (last: so what has just happened goes along)
        news::due(cx, now);
    }
    fn check(model: &Model) {
        agents::check(model);
        news::check(model);
        asks::check(model);
        watch::check(model);
        notices::check(model);
        stall::check(model);
    }
}

pub type NoteLoaded = fn(&mut Cx<'_>, AgentId, deckhand_holder_wire::ChildKey, deckhand_protocol::text::Sha256) -> Result<(), deckhand_protocol::error::Refusal>;

/// Those that stand above this domain and that it asks: whoever has something to tell an agent at its start, in the order in which it is
/// told it, whoever goes by where in its conversation it is, whoever keeps what an agent asked somebody else, and whoever has the tabs. One
/// of `engine::above::Above::others`. Whoever puts a core together makes it, and only this domain sees who is in it.
pub struct AllAbove {
    note_loaded: Option<NoteLoaded>,
    told_at_start: &'static [&'static dyn AtItsStart],
    follow: &'static [&'static dyn Follows],
    answered: &'static [&'static dyn Answered],
    tabs: &'static [&'static dyn Tabs],
    hooks: &'static [&'static dyn Hooks],
    asks: &'static [&'static dyn AskHandler],
}
impl AllAbove {
    pub const fn new(
        told_at_start: &'static [&'static dyn AtItsStart],
        follow: &'static [&'static dyn Follows],
        answered: &'static [&'static dyn Answered],
        tabs: &'static [&'static dyn Tabs],
    ) -> Self {
        Self { told_at_start, follow, answered, tabs, hooks: &[], asks: &[], note_loaded: None }
    }
    /// Adapters that have to reconcile what their hooks say with other evidence before it is told.
    pub const fn with_hooks(mut self, hooks: &'static [&'static dyn Hooks]) -> Self {
        self.hooks = hooks;
        self
    }
    pub const fn with_library(mut self, note_loaded: NoteLoaded) -> Self {
        self.note_loaded = Some(note_loaded);
        self
    }
    pub const fn with_asks(mut self, asks: &'static [&'static dyn AskHandler]) -> Self {
        self.asks = asks;
        self
    }
}
fn above(model: &Model) -> &'static AllAbove {
    model.given()
}
