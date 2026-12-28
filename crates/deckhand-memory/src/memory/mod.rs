//! Notes and chats: files, search, start-up text and forgetting.
//!
//! **A note that was forgotten is never found, told or written again, by nobody and on no way back** (an undo, a move, a kill in the middle,
//! a full disk, another machine's text); **and one that wasn't is never lost.**
//!
//! **What others use** is in this file.
//! - **Who may see and change what** is `Sees`, for every route. A command has it from `asked`; whoever tells an agent something by itself
//!   from `unasked` or `at_start`. A query takes its sets, and `Sees::may` answers for a single row. It holds for one step. After a wait it
//!   is asked again, and `Sees::covers` says whether what was found may still be shown. The library goes by the same rules of who gets how far:
//!   `looks_after_all`, `gets_to_its_project`.
//! - **What `harness` knows is told beforehand:** which accounts the user has chosen (`signs_in`), and with which one each agent runs,
//!   in which chat (`works_as`).
//! - **The index of the chats** is told where they are (`chats_are_in`) and that somebody says more (`has_more`). What is asked of it, it
//!   is asked with `finds`.
//! - **Notes** are rows, and the store is all the truth there is. `notes` has all that somebody sees; what isn't in it is forgotten, or was never
//!   said. The index follows by each one's `version` whenever somebody asks it something: `ask`. What each pinned one takes at a start is `takes_at_start`, and `owner_told` says whose a note is.
//! - **Timelines** are what happened, entry by entry. `timelines`, `entries`, `block` and `cover` tell what somebody sees of them, and `brings` takes in one
//!   that was elsewhere. An entry, like a note, is what the store says now: read it anew before it is shown.
//! - **Whoever writes something else down for later agents** asks first: whether its text may be there at all (`a_text`; of a
//!   whole file, `is_harmless`), whether it says something that was forgotten (`may_be_saved`), and whether agents may write any more today (`is_within_the_day`). `News::Forgotten` comes with
//!   each forgetting, and `is_forgotten_by` says whether a text says that.
//! - **Whoever brings notes in** says first what was forgotten (`brings_forgotten`), and then brings each note with its id (`brings_note`).

mod access;
mod ask;
mod close;
mod export;
mod forget;
mod index;
mod links;
mod note;
mod open;
#[cfg(test)]
mod proofs;
mod scan;
mod search;
mod sql;
mod timeline;

use std::collections::BTreeSet;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::Done,
        library::{MemorySetEnabled, MemorySetRetention},
    },
    id::{AgentId, ChangeId, ConversationId, NoteId, TimelineId},
    view::{SettingsView, ViewName, Views},
};
use serde::{Deserialize, Deserializer, Serialize, de::Error};

use crate::{
    engine::{Cx, Handle, Now, Outcome, command::commands, tokens::Given},
    ledger,
    model::{self, Domain, Model, place::Place, rows::state},
    policy,
    views::See,
    workspace,
};
pub use access::{Act, Chat, Owner, Row, Sees, SignIn, Those, What, Whose, gets_to_its_project, looks_after_all};
use access::{At, Route, Who};
pub use forget::{Forgotten, brings_forgotten, brings_forgotten_row, changed_note_id, forgotten, is_forgotten_by, may_be_saved};
pub use index::{LINE_MAX, chats_are_in, finds, has_more, indexed, is_indexing, searched};
use links::{Link, Pair};
pub use links::{brings_links, in_projects, linked_pairs};
pub use note::{Archived, Author, Brought, From, Note, Replaced, Source, brings_history, brings_note, brings_notes, history, is_within_the_day, notes, takes_at_start, told as owner_told};
pub use scan::{a_text, is_harmless};
pub use timeline::{Block, Cover, Entry, Span, Timeline, block, brings, cover, entries, key as timeline_key, timelines};

state! {
    pub struct Memory {
        /// What the user set, in one row.
        set: Kept<(), Set> = "memory",
        links: Kept<Pair, Link> = "memory_links",
        /// What the next round of the index has to do first.
        owed: Kept<(), index::Owed> = "memory_index",
        notes: Kept<NoteId, Note> = "notes",
        /// Archived and superseded notes kept as history, visible only to the user here and Atlas.
        history: Kept<NoteId, Archived> = "notes_history",
        /// What each change of a note replaced.
        replaced: Kept<ChangeId, Replaced> = "notes_replaced",
        /// The last thing that the user decided about any note, or was asked about.
        decided: Kept<(), ChangeId> = "notes_decided",
        /// What was forgotten, by the change that did it.
        forgotten: Kept<ChangeId, Forgotten> = "forgotten_notes",
        timelines: Kept<TimelineId, Timeline> = "timelines",
        /// By the timeline and the number, and blocks also by their width.
        entries: Far<String, Entry> = "far/entries",
        blocks: Far<String, Block> = "far/blocks",
        /// What each change of an entry did.
        entries_went: Kept<ChangeId, timeline::forget::Went> = "entries_went",

        /// Told: the sign-in that the user has chosen for each harness.
        chosen: Live<SignIn, ()>,
        /// Told: how each agent runs.
        runs: Live<AgentId, RunsAs>,
        /// How it stands with the index.
        index: Live<(), index::Builds>,
        looking: Live<(), timeline::forget::Looking>,
    }
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Set {
    #[serde(default)]
    on: bool,
    /// How long chats stay in the index, in days, and 0 is for ever. `None`: the user hasn't said.
    #[serde(default, skip_serializing_if = "Option::is_none", deserialize_with = "not_too_many")]
    days: Option<u32>,
}
/// (A row that says more was never written here: it can't be read.)
fn not_too_many<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u32>, D::Error> {
    let days = Option::deserialize(from)?;
    if days > Some(DAYS_MAX) { Err(D::Error::custom("chats are kept for more days than there can be")) } else { Ok(days) }
}
/// How an agent runs. `conversation`: once it has one.
#[derive(Debug, Clone, PartialEq)]
pub struct RunsAs {
    pub sign_in: SignIn,
    pub conversation: Option<ConversationId>,
}
/// (v1: `MEMORY_TRANSCRIPT_FTS_RETENTION_DAYS`, and `…_MAX_DAYS`)
const DAYS: u32 = 365;
const DAYS_MAX: u32 = 36_500;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// Agents have a memory from now on, or none any more.
    On(bool),
    /// The index keeps chats for so many days now, and 0 is for ever. `wider`: longer than before, so chats that were too old for it are
    /// read anew. It is said once for each time that the user makes it so.
    Keeps { days: u32, wider: bool },
    /// Two projects find each other's from now on, or don't any more.
    Links,
    /// A text was forgotten by this change: `is_forgotten_by`.
    Forgotten(ChangeId),
}
impl Domain for Memory {
    commands! {
        MemorySearch MemoryOpen MemoryNote MemoryLog MemoryTimeline MemoryNap MemoryForget MemoryForgetBlock MemoryPin MemoryLock MemoryMove MemoryUndo
        MemorySql MemoryExport MemoryRebuild MemorySetEnabled MemorySetRetention MemoryLinkProjects ConversationSearch
    }
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        match view {
            ViewName::Projects => into.projects.iter_mut().for_each(|view| in_projects(see, view)),
            ViewName::Settings => into.settings.iter_mut().for_each(|view| in_settings(see, view)),
            _ => {}
        }
    }
    fn start(cx: &mut Cx<'_>) {
        let is_on = cx.model[Memory].is_on();
        ledger::notes_are_heard(cx, is_on);
        links::tells(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if news.of::<ledger::News>().is_some() {
            // (what a change replaced stays as long as that can be undone)
            let over: Vec<_> = cx.model[Memory].replaced.iter().map(|(id, _)| *id).filter(|id| !ledger::is_there(cx.model, *id)).collect();
            over.iter().for_each(|id| drop(cx.model[Memory].replaced.remove(id)));
            timeline::forget::ledger_changed(cx);
        }
        let Some(news) = news.of() else { return };
        if let workspace::News::Stands { went } = news {
            let now = cx.new_id();
            cx.model[Memory].go_along(went, now);
            timeline::forget::go_along(&mut cx.model[Memory], went);
            index::go_along(cx, went);
        }
        links::tells(cx);
    }
    fn next(model: &Model, now: Now) -> Option<Moment> {
        [index::next(&model[Memory]), timeline::forget::next(&model[Memory], now)].into_iter().flatten().min()
    }
    fn due(cx: &mut Cx<'_>) {
        index::due(cx);
        timeline::forget::due(cx);
    }
    fn check(model: &Model) {
        links::check(model);
        note::check(model);
        timeline::check(model);
    }
}

impl Memory {
    /// Whether *Agent memory* is on. It is off until the user says so, and where nobody can read what they said.
    pub fn is_on(&self) -> bool {
        self.set.get(&()).is_some_and(|set| set.on)
    }
    /// For how many days a chat stays in the index. 0: for ever.
    pub fn days(&self) -> u32 {
        self.set.get(&()).and_then(|set| set.days).unwrap_or(DAYS)
    }
    /// (Of a row that nobody can read here nothing is left: the user has just decided anew.)
    fn sets(&mut self, change: impl FnOnce(&mut Set)) {
        let mut set = self.set.get(&()).cloned().unwrap_or_default();
        change(&mut set);
        self.set.let_go_of(|_| true);
        self.set.insert((), set);
    }
}

// ---- what others tell

/// The sign-in that the user has chosen for each harness, in place of those before. Of one that isn't among them nobody but the user
/// here and Atlas sees chats. So Pi and Copilot are, too, each with its own.
pub fn signs_in(cx: &mut Cx<'_>, chosen: impl IntoIterator<Item = SignIn>) {
    let chosen: BTreeSet<_> = chosen.into_iter().collect();
    let told = &mut cx.model[Memory].chosen;
    told.remove_each(|it, ()| !chosen.contains(it));
    for it in chosen {
        told.insert(it, ());
    }
}
/// How this agent runs, in the unit in which it starts, gets its chat or another account, and again when a core starts. `None`: it can
/// never go on. Until it is told, the agent sees no chats.
pub fn works_as(cx: &mut Cx<'_>, agent: AgentId, runs: Option<RunsAs>) {
    let told = &mut cx.model[Memory].runs;
    if let Some(runs) = runs { drop(told.insert(agent, runs)) } else { drop(told.remove(&agent)) }
}

// ---- what others ask

/// What whoever sent this command may see and change now. The policy has let the command in, and the user has agreed if they had to. Only
/// for the commands of `memory`: another one that asks this gets around what the policy says of them.
pub fn asked(cx: &Cx<'_>) -> Sees {
    sees(cx.model, cx.caller, Route::Asked)
}
/// What somebody is told without asking for it, like a hint after an error. The user can't be asked either, so what needs their yes is left
/// out.
pub fn unasked(model: &Model, who: &Caller) -> Sees {
    sees(model, who, Route::Unasked)
}
/// The same at the start of an agent, where only what is its own counts: nothing of linked projects, and for Atlas not all there is.
pub fn at_start(model: &Model, who: &Caller) -> Sees {
    sees(model, who, Route::AtStart)
}
fn sees(model: &Model, who: &Caller, route: Route) -> Sees {
    let memory = &model[Memory];
    let mut place = At::default();
    if let Caller::Agent { agent, .. } = who {
        // (where nobody can say which project it is, it is none: a note would go astray)
        place.project = own_project(model, agent);
        place.linked = place.project.as_ref().map(|project| memory.linked_to(project)).unwrap_or_default();
        if let Some(runs) = memory.runs.get(agent) {
            (place.sign_in, place.conversation) = (Some(runs.sign_in.clone()), runs.conversation.clone());
        }
    }
    let chosen = memory.chosen.iter().map(|(it, ())| it.clone()).collect();
    Sees::of(&Who { caller: who, asker: who.asker(&Given(model)), route, is_on: memory.is_on(), chosen, place })
}
fn own_project(model: &Model, agent: &AgentId) -> Option<Place> {
    policy::origin(model, agent).and_then(|origin| workspace::main_of(model, origin.project?)).cloned()
}
/// Whose the chats and notes are of somebody who works in this real folder. It is the same whoever asks, and says nothing of whether they
/// get in there.
pub fn owner_of(model: &Model, folder: &Place) -> Owner {
    workspace::main_at(model, folder).map_or(Owner::Unknown, Owner::Project)
}

// ---- commands

impl Handle<Memory> for MemorySetEnabled {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let before = cx.model[Memory].is_on();
        cx.model[Memory].sets(|set| set.on = self.on);
        ledger::notes_are_heard(cx, self.on);
        if self.on != before {
            cx.tell(News::On(self.on));
        }
        Ok(Done {}.into())
    }
}
impl Handle<Memory> for MemorySetRetention {
    fn asks(&self, _: &Cx<'_>) -> String {
        match self.days.min(DAYS_MAX) {
            0 => "Let old chats be searched for ever.".into(),
            days => format!("Let old chats be searched for {days} days."),
        }
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let (before, days) = (cx.model[Memory].days(), self.days.min(DAYS_MAX));
        cx.model[Memory].sets(|set| set.days = Some(days));
        if days != before {
            index::keeps_otherwise(cx);
            cx.tell(News::Keeps { days, wider: before != 0 && (days == 0 || days > before) });
        }
        Ok(Done {}.into())
    }
}

// ---- views

pub fn in_settings(see: &See<'_>, view: &mut SettingsView) {
    (view.memory_on, view.memory_days) = (see.model[Memory].is_on(), see.model[Memory].days());
    links::in_settings(see, view);
}
