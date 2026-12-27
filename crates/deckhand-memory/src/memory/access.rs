//! **Who may see and change which note, chat and skill** (plan §3.16 C). Nobody else decides that. All of it follows from what it is
//! given, so nothing in here asks the model.
//!
//! [`Sees::of`] works out once what somebody may, as sets of owners and sign-ins. A query takes these sets as its parameters, and
//! [`Sees::may`] answers from the same ones for a single row. So the two can't differ, and nothing has to be taken out of an answer.

use std::collections::BTreeSet;

use deckhand_protocol::{
    authority::{Asker, Target, Verdict, decide, offers},
    caller::{AgentRole, Caller},
    command::CommandName,
    id::ConversationId,
    policy::{AgentRights, Control, Reach},
    text::HarnessId,
};
use serde::{Deserialize, Serialize};

use crate::model::place::Place;

/// Whose a note, a chat or a skill is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Owner {
    Everyone,
    /// A folder's, with all projects in it.
    Folder(Place),
    /// A project's, by its folder in the main checkout: a worktree has none of its own (`memory::owner_of`).
    Project(Place),
    /// Nobody can say whose.
    Unknown,
}
impl Owner {
    /// Whether whoever works for the other one gets this one's, too, at a start and when they search: one's own, everyone's, and that of
    /// a folder around it.
    pub fn is_for(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::Everyone, _) => true,
            (Self::Folder(folder), Self::Folder(at) | Self::Project(at)) => folder.way_to(at).is_some(),
            _ => self == other,
        }
    }
    /// Projects went from one place to another, all at once.
    pub fn went(&mut self, went: &[(Place, Place)]) {
        if let Self::Folder(at) | Self::Project(at) = self
            && let Some((_, to)) = went.iter().find(|(from, _)| from == at)
        {
            *at = to.clone();
        }
    }
}
/// Whose a timeline is. Atlas's is a word of its own, so that nothing whose owner nobody knows can ever become Atlas's.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Whose {
    Atlas,
    /// A project's, also if its folder is no project any more.
    #[serde(untagged)]
    Of(Owner),
}
impl Whose {
    /// Projects went from one place to another, all at once.
    pub fn went(&mut self, went: &[(Place, Place)]) {
        if let Self::Of(owner) = self {
            owner.went(went);
        }
    }
}
/// An account of a harness, by the real folder of its sign-in and never by its name. `None`: the harness's own, and the only one that
/// Pi and Copilot have.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct SignIn {
    pub harness: HarnessId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub folder: Option<Place>,
}
/// A chat. Under one id two accounts can have different ones.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct Chat {
    pub sign_in: SignIn,
    pub conversation: ConversationId,
}

/// Something that somebody may see or change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Row<'a> {
    pub owner: &'a Owner,
    pub what: What<'a>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum What<'a> {
    /// `locked`: by the user.
    Note {
        locked: bool,
    },
    Skill,
    /// What was said in a chat, its title and that it is there.
    Speech(&'a Chat),
    /// What a tool was called with there, and what came of it.
    Call(&'a Chat),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Act {
    See,
    /// Replace, pin, move or forget it. A new note is one that isn't locked, of the owner that it is to have.
    Change,
}

/// All there are, or these.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Those<T> {
    All,
    These(BTreeSet<T>),
}
impl<T: Ord> Those<T> {
    pub(super) fn none() -> Self {
        Self::These(BTreeSet::new())
    }
    pub fn has(&self, it: &T) -> bool {
        match self {
            Self::All => true,
            Self::These(these) => these.contains(it),
        }
    }
    fn covers(&self, other: &Self) -> bool {
        match (self, other) {
            (Self::All, _) => true,
            (Self::These(_), Self::All) => false,
            (Self::These(these), Self::These(others)) => these.is_superset(others),
        }
    }
}

/// What somebody may see and change now. Ask for it each time, and keep it no longer than one step: it changes with a link, a setting
/// or an account.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Sees {
    /// Whose notes.
    pub notes: Those<Owner>,
    pub skills: Those<Owner>,
    /// Whether of these also what nobody can say whose it is.
    pub nobodys: bool,
    /// In whose chats they see what was said, and in whose also the calls. It has to be with one of `sign_ins`, too.
    pub speech: Those<Owner>,
    pub calls: Those<Owner>,
    pub sign_ins: Those<SignIn>,
    /// The chat that they are in themselves. They see all of it as long as it is nobody's. (That it is theirs is only their own word, and
    /// opens nothing of anybody else's.)
    pub own: Option<Chat>,
    /// Whose notes they may change, and whether also those that are locked.
    pub changes: Those<Owner>,
    pub changes_locked: bool,
    /// Which timelines they read, with all in them; to which of them they add, and which they sum up; and in which they have something
    /// forgotten or summed up anew. Each is a right of its own: on Strict Atlas has only the last one.
    pub timelines: Those<Whose>,
    pub logs: Those<Whose>,
    pub naps: Those<Whose>,
    pub curates: Those<Whose>,
}

/// Whether an agent of this machine looks after all that is the user's: Atlas, as far as they let it.
pub fn looks_after_all(rights: &AgentRights) -> bool {
    rights.role == AgentRole::Atlas && rights.control() == Control::Deckhand && rights.reach() >= Reach::AllLocal
}
/// Whether it gets to what is its project's, and not only to what is its session's own.
pub fn gets_to_its_project(rights: &AgentRights) -> bool {
    rights.reach() >= Reach::SameProject
}

/// How something gets to somebody: `memory::{asked, unasked, at_start}`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    Asked,
    Unasked,
    AtStart,
}
/// Whom it is about, as they are now.
#[derive(Debug, Clone)]
pub struct Who<'a> {
    pub caller: &'a Caller,
    /// The same with what the policy gives them.
    pub asker: Asker<'a>,
    pub route: Route,
    /// Whether the user has *Agent memory* on.
    pub is_on: bool,
    /// The sign-in that the user has chosen for each harness.
    pub chosen: BTreeSet<SignIn>,
    pub place: At,
}
/// Where an agent is. Nobody else is anywhere.
#[derive(Debug, Clone, Default)]
pub struct At {
    pub project: Option<Place>,
    /// Those that the user linked to it.
    pub linked: BTreeSet<Place>,
    /// `None`: nobody knows it, and so it sees no chats.
    pub sign_in: Option<SignIn>,
    /// Its own chat, once it has one.
    pub conversation: Option<ConversationId>,
}

impl Sees {
    pub(super) fn everything() -> Self {
        let (notes, skills, speech, calls, changes) = (Those::All, Those::All, Those::All, Those::All, Those::All);
        let (timelines, logs, naps, curates) = (Those::All, Those::All, Those::All, Those::All);
        Self { notes, skills, nobodys: true, speech, calls, sign_ins: Those::All, own: None, changes, changes_locked: true, timelines, logs, naps, curates }
    }
    /// What isn't a chat, and is for everyone.
    fn for_everyone() -> Self {
        let everyone = || Those::These([Owner::Everyone].into());
        Self { notes: everyone(), skills: everyone(), ..Self::nothing() }
    }
    pub(super) fn nothing() -> Self {
        let none = Those::none;
        Self {
            notes: none(),
            skills: none(),
            nobodys: false,
            speech: none(),
            calls: none(),
            sign_ins: Those::none(),
            own: None,
            changes: none(),
            changes_locked: false,
            timelines: Those::none(),
            logs: Those::none(),
            naps: Those::none(),
            curates: Those::none(),
        }
    }

    pub(super) fn of(who: &Who<'_>) -> Self {
        // (the policy first, for everybody: whoever may not search sees nothing by any other way, and nobody is asked where nobody asked)
        let may_look = match decide(who.asker, CommandName::MemorySearch, &Target::easiest(CommandName::MemorySearch)) {
            Verdict::Allow | Verdict::Granted => true,
            Verdict::Ask => who.route == Route::Asked,
            Verdict::Refuse(_) => false,
        };
        if !may_look || !who.is_on && !who.caller.is_user() {
            return Self::nothing();
        }
        let mut sees = match (who.caller, who.asker) {
            (Caller::UserHere {}, _) => Self::everything(),
            // Of chats they have what was said, with the accounts that the user has chosen, as in v1. What is locked was locked at this
            // machine's window, and timelines are read there, too.
            (Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. }, _) => {
                let Self { calls, timelines, logs, naps, curates, .. } = Self::nothing();
                Self { nobodys: false, calls, sign_ins: Those::These(who.chosen.clone()), changes_locked: false, timelines, logs, naps, curates, ..Self::everything() }
            }
            (Caller::Agent { agent, .. }, Asker::Agent(rights)) if agent.machine.is_none() => Self::of_agent(who, rights),
            // (an agent of another machine is a guest, whatever it is at home)
            (Caller::Agent { .. } | Caller::Script {} | Caller::Plugin { .. }, _) => Self::for_everyone(),
            // What the core does for somebody, it asks for them.
            (Caller::Sandboxed { .. } | Caller::App { .. } | Caller::TabHost { .. } | Caller::Core {}, _) => Self::nothing(),
        };
        if ![CommandName::MemoryNote, CommandName::MemoryForget].into_iter().any(|command| offers(who.asker, command)) {
            sees.changes = Those::none();
        }
        for (command, its) in [(CommandName::MemoryLog, &mut sees.logs), (CommandName::MemoryNap, &mut sees.naps), (CommandName::MemoryForget, &mut sees.curates)] {
            if !offers(who.asker, command) {
                *its = Those::none();
            }
        }
        sees.check();
        sees
    }

    fn of_agent(who: &Who<'_>, rights: &AgentRights) -> Self {
        let (reach, at) = (rights.reach(), &who.place);
        if looks_after_all(rights) && who.route != Route::AtStart {
            return Self { changes_locked: false, ..Self::everything() };
        }
        let project = at.project.as_ref().filter(|_| gets_to_its_project(rights));
        let linked = at.linked.iter().filter(|_| project.is_some() && reach >= Reach::LinkedProjects && who.route != Route::AtStart);
        let own: BTreeSet<_> = project.cloned().map(Owner::Project).into_iter().collect();
        let folders = std::iter::successors(project.cloned(), Place::folder).map(Owner::Folder);
        let near: BTreeSet<_> = [Owner::Everyone].into_iter().chain(folders).chain(own.clone()).collect();
        let linked: BTreeSet<_> = linked.cloned().map(Owner::Project).collect();
        let sign_ins = at.sign_in.iter().flat_map(|own| who.chosen.iter().filter(|it| it.harness != own.harness).chain([own]));
        if rights.role == AgentRole::Job && at.project.is_none() {
            return Self::for_everyone();
        }
        let chat = at.sign_in.clone().zip(at.conversation.clone());
        let logs: BTreeSet<_> = own.iter().cloned().map(Whose::Of).chain((rights.role == AgentRole::Atlas).then_some(Whose::Atlas)).collect();
        Self {
            notes: Those::These(&near | &linked),
            skills: Those::These(near),
            nobodys: false,
            speech: Those::These(&own | &linked),
            calls: Those::These(own.clone()),
            sign_ins: Those::These(sign_ins.cloned().collect()),
            own: chat.map(|(sign_in, conversation)| Chat { sign_in, conversation }),
            changes: Those::These(own),
            changes_locked: false,
            timelines: Those::These(linked.into_iter().map(Whose::Of).chain(logs.clone()).collect()),
            naps: Those::These(logs.clone()),
            curates: Those::These(logs.clone()),
            logs: Those::These(logs),
        }
    }

    /// The one answer about a single row.
    pub fn may(&self, act: Act, row: &Row<'_>) -> bool {
        let is_nobodys = *row.owner == Owner::Unknown;
        let is_of = |owners: &Those<Owner>| owners.has(row.owner) && (self.nobodys || !is_nobodys);
        let is_in = |owners: &Those<Owner>, chat: &Chat| is_nobodys && self.own.as_ref() == Some(chat) || owners.has(row.owner) && self.sign_ins.has(&chat.sign_in);
        match (act, row.what) {
            (Act::See, What::Note { .. }) => is_of(&self.notes),
            (Act::See, What::Skill) => is_of(&self.skills),
            (Act::See, What::Speech(chat)) => is_in(&self.speech, chat),
            (Act::See, What::Call(chat)) => is_in(&self.calls, chat),
            (Act::Change, What::Note { locked }) => is_of(&self.changes) && (self.changes_locked || !locked),
            // A chat stays as it was, and skills are the library's.
            (Act::Change, What::Skill | What::Speech(_) | What::Call(_)) => false,
        }
    }

    /// Whether this is all that `before` was. If not, whatever was found with that isn't shown.
    pub fn covers(&self, before: &Self) -> bool {
        let owners = [(&self.notes, &before.notes), (&self.skills, &before.skills), (&self.speech, &before.speech), (&self.calls, &before.calls), (&self.changes, &before.changes)];
        let every_chat = self.calls == Those::All && self.sign_ins == Those::All;
        owners.into_iter().all(|(now, before)| now.covers(before))
            && self.sign_ins.covers(&before.sign_ins)
            && self.timelines.covers(&before.timelines)
            && self.logs.covers(&before.logs)
            && self.naps.covers(&before.naps)
            && self.curates.covers(&before.curates)
            && (before.own.is_none() || self.own == before.own || every_chat)
            && (self.nobodys || !before.nobodys)
            && (self.changes_locked || !before.changes_locked)
    }

    fn check(&self) {
        assert!(self.speech.covers(&self.calls), "somebody sees the calls of a chat, and not what was said");
        assert!(self.notes.covers(&self.changes), "somebody changes notes that they don't see");
        assert!([&self.logs, &self.naps, &self.curates].iter().all(|its| self.timelines.covers(its)), "somebody changes a timeline that they don't see");
        for owners in [&self.notes, &self.skills, &self.speech, &self.calls, &self.changes] {
            assert!(*owners == Those::All || !owners.has(&Owner::Unknown), "only who sees everything sees what is nobody's");
        }
    }
}
