//! **Who may see and change which note, chat and skill** (plan §3.16 C). Nobody else decides that. All of it follows from what it is
//! given, so nothing in here asks the model.
//!
//! [`Sees::of`] works out once what somebody may, as sets of owners and sign-ins. A query takes these sets as its parameters, and
//! [`Sees::may`] answers from the same ones for a single row. So the two can't differ, and nothing has to be taken out of an answer.

use std::collections::BTreeSet;

use deckhand_protocol::{
    authority::{Asker, offers},
    caller::{AgentRole, Caller},
    command::CommandName,
    id::ConversationId,
    policy::{AgentRights, Capability, Control, Decision, Reach},
    text::HarnessId,
};

use crate::model::place::Place;

/// Whose a note, a chat or a skill is.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum Owner {
    Everyone,
    /// A folder's, with all projects in it.
    Folder(Place),
    /// A project's, by its folder in the main checkout: a worktree has none of its own (`memory::owner_of`).
    Project(Place),
    /// Nobody can say whose.
    Unknown,
}
/// An account of a harness, by the real folder of its sign-in and never by its name. `None`: the harness's own, and the only one that
/// Pi and Copilot have.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct SignIn {
    pub harness: HarnessId,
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
    fn none() -> Self {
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
    /// In whose chats they see what was said, and in whose also the calls. It has to be with one of `sign_ins`, too.
    pub speech: Those<Owner>,
    pub calls: Those<Owner>,
    pub sign_ins: Those<SignIn>,
    /// The chat that they are in themselves. They see all of it, whosever it is.
    pub own: Option<Chat>,
    /// Whose notes they may change, and whether also those that are locked.
    pub changes: Those<Owner>,
    pub changes_locked: bool,
}

/// How something gets to somebody.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Route {
    /// They asked for it.
    Asked,
    /// Nobody asked, like a hint after an error. The user can't be asked either, so what needs their yes is left out.
    Unasked,
    /// The same at the start of an agent, where only what is its own counts: nothing of linked projects, and for Atlas not all there is.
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
    fn everything() -> Self {
        let (notes, skills, speech, calls, changes) = (Those::All, Those::All, Those::All, Those::All, Those::All);
        Self { notes, skills, speech, calls, sign_ins: Those::All, own: None, changes, changes_locked: true }
    }
    fn nothing() -> Self {
        let none = Those::none;
        Self { notes: none(), skills: none(), speech: none(), calls: none(), sign_ins: Those::none(), own: None, changes: none(), changes_locked: false }
    }

    pub fn of(who: &Who<'_>) -> Self {
        // (the policy first: whoever may send none of these commands sees and changes nothing by any other way)
        let may_send = |commands: &[CommandName]| commands.iter().any(|command| offers(who.asker, *command));
        if !may_send(&[CommandName::MemorySearch]) || !who.is_on && !who.caller.is_user() {
            return Self::nothing();
        }
        let mut sees = match (who.caller, who.asker) {
            (Caller::UserHere {}, _) => Self::everything(),
            // What is locked was locked at this machine's window. A browser had the chosen accounts' chats in v1, and no others.
            (Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. }, _) => Self { sign_ins: Those::These(who.chosen.clone()), changes_locked: false, ..Self::everything() },
            (Caller::Agent { agent, .. }, Asker::Agent(rights)) if agent.machine.is_none() => Self::of_agent(who, rights),
            // (an agent of another machine is a guest, whatever it is at home)
            (Caller::Agent { .. } | Caller::Script {} | Caller::Plugin { .. }, _) => Self { notes: Those::These([Owner::Everyone].into()), ..Self::nothing() },
            // What the core does for somebody, it asks for them.
            (Caller::Sandboxed { .. } | Caller::App { .. } | Caller::TabHost { .. } | Caller::Core {}, _) => Self::nothing(),
        };
        if !may_send(&[CommandName::MemoryNote, CommandName::MemoryForget]) {
            sees.changes = Those::none();
        }
        sees.check();
        sees
    }

    fn of_agent(who: &Who<'_>, rights: &AgentRights) -> Self {
        let (reach, at) = (rights.reach(), &who.place);
        if who.route != Route::Asked && rights.capability(Capability::Memory) != Decision::Allow {
            return Self::nothing();
        }
        let looks_after_all = rights.role == AgentRole::Atlas && rights.control() == Control::Deckhand && reach >= Reach::AllLocal;
        if looks_after_all && who.route != Route::AtStart {
            return Self { changes_locked: false, ..Self::everything() };
        }
        let project = at.project.as_ref().filter(|_| reach >= Reach::SameProject);
        let linked = at.linked.iter().filter(|_| project.is_some() && reach >= Reach::LinkedProjects && who.route != Route::AtStart);
        let own: BTreeSet<_> = project.cloned().map(Owner::Project).into_iter().collect();
        let folders = std::iter::successors(project.cloned(), Place::folder).map(Owner::Folder);
        let near: BTreeSet<_> = [Owner::Everyone].into_iter().chain(folders).chain(own.clone()).collect();
        let linked: BTreeSet<_> = linked.cloned().map(Owner::Project).collect();
        let sign_ins = at.sign_in.iter().flat_map(|own| who.chosen.iter().filter(|it| it.harness != own.harness).chain([own]));
        // (a job without a project has the notes for everyone, and nothing else)
        let is_nowhere = rights.role == AgentRole::Job && at.project.is_none();
        let chat = at.sign_in.clone().zip(at.conversation.clone()).filter(|_| !is_nowhere);
        Self {
            notes: Those::These(&near | &linked),
            skills: Those::These(near),
            speech: Those::These(&own | &linked),
            calls: Those::These(own.clone()),
            sign_ins: Those::These(sign_ins.cloned().collect()),
            own: chat.map(|(sign_in, conversation)| Chat { sign_in, conversation }),
            changes: Those::These(own),
            changes_locked: false,
        }
    }

    /// The one answer about a single row.
    pub fn may(&self, act: Act, row: &Row<'_>) -> bool {
        let is_in = |owners: &Those<Owner>, chat: &Chat| self.own.as_ref() == Some(chat) || owners.has(row.owner) && self.sign_ins.has(&chat.sign_in);
        match (act, row.what) {
            (Act::See, What::Note { .. }) => self.notes.has(row.owner),
            (Act::See, What::Skill) => self.skills.has(row.owner),
            (Act::See, What::Speech(chat)) => is_in(&self.speech, chat),
            (Act::See, What::Call(chat)) => is_in(&self.calls, chat),
            (Act::Change, What::Note { locked }) => self.changes.has(row.owner) && (self.changes_locked || !locked),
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
            && (before.own.is_none() || self.own == before.own || every_chat)
            && (self.changes_locked || !before.changes_locked)
    }

    fn check(&self) {
        assert!(self.speech.covers(&self.calls), "somebody sees the calls of a chat, and not what was said");
        assert!(self.notes.covers(&self.changes), "somebody changes notes that they don't see");
        for owners in [&self.notes, &self.skills, &self.speech, &self.calls, &self.changes] {
            assert!(*owners == Those::All || !owners.has(&Owner::Unknown), "only who sees everything sees what is nobody's");
        }
    }
}
