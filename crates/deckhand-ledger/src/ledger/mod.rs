//! What was changed for the user, by whom, and how it goes back: undo, proposals, grants.
//!
//! **There is one way to change a file here: [`change`].** Whoever wants it says all parts at once, each with what they saw there, and
//! waits. It is done whole or not at all, also if the core is killed or the disk is full in the middle. An undo is such a change, too,
//! whose *after* is the old *before*.
//!
//! | When | The store | The disk |
//! |---|---|---|
//! | [`change`] | the name of its folder, among those that go | |
//! | everything was looked at | | the folder, with every text that is about to be replaced, and each new one |
//! | then | the change as *under way*, with all its places, and that its first part begins: on the drive before the work leaves | |
//! | the work | | the first part, by a job of its own. What is to go is moved into the folder |
//! | then | what that put there, and that the next part begins: on the drive before that | |
//! | after the last one | the change as *done* | |
//!
//! **The row says how far a change is, and nothing else does** ([`Came`]). Whatever ends it in the middle, `work::back` puts back what the
//! change wrote, and the core does that by itself when it starts. What somebody else changed meanwhile stays: then the change stays open and
//! says so, until the user undoes it once more or says that it is right as it is (`ledger.record`).
//!
//! **Whoever changes something, or judges it, holds it:** a change by `change::holds`, and a place by being the only one that is open there
//! ([`is_open`]). A look without that, as `ledger.check` begins with, only says where to look again.
//!
//! **If somebody changes a file later, past Deckhand, that is a change like any other** once a look has found it: a row of its own, by nobody
//! that is known. It lies over ours in that one place, so it is undone first, by its own number, and nothing of theirs is lost by it. The
//! same thing seen again is the same row, something new takes its place, and if ours is there again the row is gone.
//!
//! **Each part says which later change lies over it** (`Row::over`). So an undo knows what has to go first, and a look knows what should be
//! there.
//!
//! What is kept is in `<data>/v2/ledger/<change>-<number>/`, and goes with the change's row. Nothing there is ever the only copy of
//! something that a user may still look for elsewhere: what was taken away can be undone as long as the row says so.

mod change;
mod check;
mod grants;
mod groups;
mod history;
mod image;
mod line;
mod list;
#[cfg(test)]
mod proofs;
mod propose;
mod purge;
mod rejected;
mod spot;
#[cfg(any(test, feature = "testing"))]
pub mod testing;
mod undo;
mod work;

use std::{collections::BTreeMap, os::unix::ffi::OsStrExt};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::{AgentRole, Caller},
    command::{Command, CommandName, library::LedgerKind},
    error::Refusal,
    id::{ChangeId, GrantId, ProposalId, RejectionId, RequestId},
    text::{Line, Sha256, Wall},
};
use serde::{Deserialize, Serialize};

pub use change::{Change, Part, change, chosen, chosen_for_good, is_open};
pub use grants::{Above, Item, change_item, chosen_item, covers};
pub use groups::{join_batch, pending_change, pending_changes, undo_group};
pub use image::{Image, Seen, look, look_folder_with_file};
pub use propose::{AdoptionInventory, ProposalDecision, Proposed, ProposedBy, adoption_review, canonicalize_scope, in_attention, proposals, propose, propose_adoption};
pub use undo::{undo, unknown};

use crate::{
    engine::{
        Cx, Now, UnitNo,
        command::{commands, stubs},
        io::files::{Id, Kind},
    },
    model::{
        Domain, Model, News as AnyNews,
        place::{Place, Words},
        rows::state,
    },
    policy,
};
use line::Stood;
use spot::Known;

state! {
    pub struct Ledger {
        /// Every change that is remembered, by its number.
        changes: Kept<ChangeId, Row> = "changes",
        /// Files whose last transaction cannot be proved complete. No undo work is scheduled for them.
        review: Kept<(), Review> = "ledger_review",
        /// Folders in the ledger's own that no change needs, by their names. A row goes once its folder is gone.
        unneeded: Kept<String, ()> = "ledger_unneeded",
        /// Changes that this core is at. Each has one who is at it, who holds it: `change::holds`.
        begun: Live<ChangeId, change::Begun>,
        /// When something is to be tried again.
        due: Live<Due, Moment>,
        /// Changes that couldn't begin, as long as somebody still has to hear of it: nothing of them was done. With what a look found at its
        /// place, as a change of whoever did that. (That one's own row can be gone by then.)
        unbegun: Live<ChangeId, Option<Row>>,
        /// What the user lets agents change without being asked, also what they have taken back.
        grants: Kept<GrantId, grants::Grant> = "grants",
        /// Which request has taken a grant for one time. It answers for that until the request is over.
        takers: Live<GrantId, RequestId>,
        /// Which request has an open library change under way, and under which grant (if any).
        bound: Live<RequestId, (ChangeId, Option<grants::Under>)>,
        /// What was changed under one grant in one go, by its first change.
        groups: Kept<ChangeId, groups::Group> = "grant_groups",
        /// Those that a next change can still join. None does in another core.
        open: Live<(GrantId, Item), groups::Open>,
        /// Told: agents hear of changes of notes now.
        notes_are_heard: Live<(), ()>,
        /// Proposals from agents waiting for the user in the Inbox.
        proposals: Kept<ProposalId, propose::Proposal> = "proposals",
        /// Proposals the user turned down with *remember*.
        rejections: Kept<RejectionId, rejected::Rejection> = "rejections",
        /// Proposals whose change finished in this core, until `ProposalApprove` replies.
        approved: Live<ProposalId, ChangeId>,
    }
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Due {
    /// This change goes back.
    Back(ChangeId),
    /// What no change needs goes.
    Clear,
}

/// A change, as it is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Row {
    kind: LedgerKind,
    /// A word for what was done: *saved*, *archived*.
    action: Line,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    summary: Option<Words>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    why: Option<Words>,
    /// Nobody: somebody has changed this one place past Deckhand, and `at` is when that was seen.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    by: Option<Caller>,
    at: Wall,
    stands: Stands,
    parts: Vec<Piece>,
    /// Its folder in the ledger's own, as long as it can be undone from that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    kept: Option<String>,
    /// The change that this one undid.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    undoes: Option<ChangeId>,
    /// A plugin version was set aside. Its source is still there, so the file change itself remains undoable.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    set_aside_by: Option<ChangeId>,
    /// A choice that a command has set back: in which unit the undo that has this done began to wait for it. That one goes on, and any other
    /// that waits is refused. (None waits any more once the core has ended.)
    #[serde(skip)]
    undone_for: Option<UnitNo>,
    /// What it left is what was there before that change: the one that it undid. So it lies over nothing that was there before that one. An
    /// undo of an undo has none, for it is as the first one was, and whatever undoes that has the first one's: `undo::takes_effect`. (The
    /// other one can be forgotten by now.)
    #[serde(default, skip_serializing_if = "Option::is_none")]
    as_before: Option<ChangeId>,
    /// Which later change lies over which part, so that what is there now is what that one left. It is written once that one is done, and
    /// taken away once it is undone, or turns out to be no more. If it is forgotten, it still lies there: nobody says any more what it left.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    over: BTreeMap<u32, ChangeId>,
    /// The grant that answered for the user, and for what.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    under: Option<grants::Under>,
    /// Once it is done: the group that it belongs to.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<ChangeId>,
    /// Who proposed this change, if it came from an approved proposal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proposed: Option<ProposedBy>,
    /// Which proposal this change came from, if any.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    proposal: Option<ProposalId>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stands {
    /// A worker can have written some of it. `came`: how far each part is. **One that isn't there never began, or is back,** and nobody
    /// touches its place. `left`: why those didn't go back when it was last tried.
    UnderWay {
        #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
        came: BTreeMap<u32, Came>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        left: Vec<Left>,
        /// Which things were at its places when it began.
        #[serde(default, skip_serializing_if = "Known::is_empty")]
        known: Known,
    },
    Done,
    /// By which change, if that is still known.
    Undone {
        #[serde(default, skip_serializing_if = "Option::is_none")]
        by: Option<ChangeId>,
    },
}
/// How far a part came.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Came {
    /// Nobody has heard what became of it. Here, and only here, content decides what is ours. At most one part is so.
    Begun,
    /// It is done, and this is what it put there, if anything was to come.
    Did(Option<Box<Put>>),
    /// It broke off, and something is where nobody meant it: somebody moved a folder in that very moment.
    Astray(Box<Put>),
}
/// Something that a part put somewhere.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Put {
    at: Place,
    /// **That very one goes back, and nothing else that is there by then.** `None`: nobody could tell which it is. So whatever is there stays,
    /// and is named.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    id: Option<Id>,
    /// Which things are in it, if it is a folder: the digest of their names and ids. (Somebody can put their own file into it, with the very
    /// text that ours had.) Not of one that was only moved: with that goes whatever is in it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    holds: Option<Sha256>,
}
impl Came {
    fn put(&self) -> Option<&Put> {
        match self {
            Self::Astray(put) => Some(put),
            Self::Did(put) => put.as_deref(),
            Self::Begun => None,
        }
    }
    /// Where something of it was last seen.
    fn at(&self) -> Option<&Place> {
        self.put().map(|put| &put.at)
    }
}
/// A part that couldn't go back.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Left {
    part: u32,
    why: Words,
    /// Somebody else changed it: only they, or the user, can say what is to be there. Else it is tried again.
    theirs: bool,
}
/// One part, as it is stored. Each place is the real one, without a link on the way.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Piece {
    /// All of what is at a place. If it was only [`Seen`](How::Seen), and `was` as it `is`, nobody knows what was there before.
    Whole {
        at: Place,
        was: Image,
        is: Image,
        how: How,
        /// The place in the ledger's keeping where that came from.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        from: Option<Place>,
        /// Folders above it that weren't there, the outermost first.
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        folders: Vec<Place>,
    },
    /// By the hashes of the line.
    Line {
        at: Place,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        was: Option<Sha256>,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        is: Option<Sha256>,
        /// Of the old one.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        stood: Option<Stood>,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        folders: Vec<Place>,
    },
    Moved {
        from: Place,
        to: Place,
        id: Id,
        kind: Kind,
        #[serde(default, skip_serializing_if = "Vec::is_empty")]
        folders: Vec<Place>,
    },
    /// Nothing on the disk: something in the store.
    Choice {
        what: Line,
        /// It sets that back, by the rights of whoever undoes it. `None`: nothing or no single command does.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        back: Option<Box<Command>>,
    },
}
/// How one thing came to be in the place of another, and so what is kept of the first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum How {
    /// A text took the place of a text, and the file stays. The old text is kept.
    Saved,
    /// What was there was moved into the ledger, if anything was, and something new came.
    Moved,
    /// A second copy which the user keeps when undoing the change that made it.
    Archived,
    /// Nobody here did it: it was seen there. The text that was there before is kept, if it is known.
    Seen,
}
impl Piece {
    fn places(&self) -> impl Iterator<Item = &Place> {
        let (one, other) = match self {
            Self::Whole { at, .. } | Self::Line { at, .. } => (Some(at), None),
            Self::Moved { from, to, .. } => (Some(from), Some(to)),
            Self::Choice { .. } => (None, None),
        };
        one.into_iter().chain(other)
    }
    fn folders(&self) -> &[Place] {
        match self {
            Self::Whole { folders, .. } | Self::Line { folders, .. } | Self::Moved { folders, .. } => folders,
            Self::Choice { .. } => &[],
        }
    }
    /// Nobody knows what was there before. (Whoever saves the same text once more knows it: that is a change like any other.)
    fn is_unknown_before(&self) -> bool {
        matches!(self, Self::Whole { was, is, how: How::Seen, .. } if was == is)
    }
    /// What it was before, if anything was there, and what it is since. For whoever is told of numbers.
    fn hashes(&self) -> (Option<Sha256>, Sha256) {
        let none = Image::Nothing.hash();
        match self {
            Self::Whole { was, is, .. } => ((*was != Image::Nothing && !self.is_unknown_before()).then(|| was.hash()), is.hash()),
            Self::Line { was, is, .. } => (*was, is.unwrap_or(none)),
            Self::Moved { .. } | Self::Choice { .. } => (None, none),
        }
    }
    /// What it is about: the way to what that is in, and its name there. A line is in its file, as a file is in its folder.
    fn subjects(&self) -> impl Iterator<Item = (&[u8], &[u8])> {
        fn way(at: &Place) -> &[u8] {
            at.path().as_os_str().as_bytes()
        }
        fn one(at: &Place) -> (&[u8], &[u8]) {
            let (outer, name) = way(at).split_at(way(at).iter().rposition(|byte| *byte == b'/').expect("a whole path"));
            (outer, &name[1..])
        }
        let (one, other) = match self {
            Self::Whole { at, .. } => (Some(one(at)), None),
            Self::Line { at, was, is, .. } => (was.as_ref().map(|line| (way(at), &line.0[..])), is.as_ref().map(|line| (way(at), &line.0[..]))),
            Self::Moved { from, to, .. } => (Some(one(from)), Some(one(to))),
            Self::Choice { what, .. } => (Some((&b"a choice"[..], what.as_str().as_bytes())), None),
        };
        one.into_iter().chain(other)
    }
    /// Whether the later of two parts takes the ground from under the earlier one's undo: both are about the same, or one is about something in
    /// what the other is about.
    fn covers(&self, other: &Self) -> bool {
        let names = |(outer, name)| <[u8]>::split(outer, |byte| *byte == b'/').chain([name]);
        self.subjects().any(|one| other.subjects().any(|other| names(one).zip(names(other)).all(|(one, other)| one == other)))
    }
}
fn is_within(folder: &Place, other: &Place) -> bool {
    folder.way_to(other).is_some()
}
impl Row {
    fn is_under_way(&self) -> bool {
        matches!(self.stands, Stands::UnderWay { .. })
    }
    /// How far each part of a change under way is.
    fn came(&self) -> impl Iterator<Item = (u32, &Came)> {
        let came = if let Stands::UnderWay { came, .. } = &self.stands { Some(came) } else { None };
        came.into_iter().flatten().map(|(n, came)| (*n, came))
    }
    /// The places that a change under way still has to see to: all of them, or once it went back those of what is left. (The others are free
    /// since, and somebody can have changed them.) And wherever something of it is.
    fn open(&self) -> impl Iterator<Item = &Place> {
        let is_open = |n: u32| match &self.stands {
            Stands::UnderWay { came, left, .. } => left.is_empty() || came.contains_key(&n),
            _ => false,
        };
        let parts = (0..).zip(&self.parts).filter(move |(n, _)| is_open(*n)).flat_map(|(_, part)| part.places());
        parts.chain(self.came().filter_map(|(_, came)| came.at()))
    }
    /// Its parts that no later change lies over, if it is done.
    fn in_effect(&self) -> impl Iterator<Item = u32> {
        (0..self.parts.len() as u32).filter(|n| self.stands == Stands::Done && !self.over.contains_key(n))
    }
    /// Somebody past Deckhand did it.
    fn is_theirs(&self) -> bool {
        self.by.is_none()
    }
}
impl Ledger {
    /// Where this change's folder is.
    fn folder(model: &Model, name: &str) -> Place {
        folder(model).inside(name).expect("a short name")
    }
}
/// The ledger's own.
fn folder(model: &Model) -> Place {
    model.engine.data().inside("v2/ledger").expect("a short name")
}

#[derive(Debug)]
pub enum News {
    /// It is done, in this very unit.
    Changed(ChangeId),
    /// This change isn't in effect any more. `by`: the one that undid it, which is one that can be undone like any other.
    Undone { change: ChangeId, by: Option<ChangeId> },
    /// Too much of what was changed under this grant was undone. It answers nobody until the user lets it go on.
    Suspended(GrantId),
    /// The user approved or dismissed a waiting proposal.
    Decided { proposal: ProposalId, command: CommandName, proposed_by: ProposedBy, by: Caller, decision: ProposalDecision },
}
impl Domain for Ledger {
    commands! {
        LedgerList LedgerCheck LedgerRecord LedgerUndo ProposalList ProposalApprove ProposalDismiss ProposalRejected ProposalRestore GrantCreate GrantList
        GrantPause GrantResume GrantRevoke GrantNarrow
    }
    fn start(cx: &mut Cx<'_>) {
        change::start(cx);
        grants::start(cx);
    }
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        if let Some(news) = news.of::<policy::News>() {
            history::hears(cx, news);
        }
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        model[Ledger].due.iter().map(|(_, at)| *at).min()
    }
    fn due(cx: &mut Cx<'_>) {
        change::due(cx);
    }
    fn check(model: &Model) {
        change::check(model);
        grants::check(model);
        groups::check(model);
        propose::check(model);
        rejected::check(model);
    }
}

// ---- what others ask

/// The real places of a change, for whoever invalidates a cached read on `News::Changed`, including an undo.
pub fn places_of(model: &Model, change: ChangeId) -> impl Iterator<Item = &Place> {
    model[Ledger].changes.get(&change).into_iter().flat_map(|row| &row.parts).flat_map(Piece::places)
}
/// Whether this change is remembered, undone or not.
pub fn is_there(model: &Model, change: ChangeId) -> bool {
    model[Ledger].changes.find(&change).is_some()
}
/// Whether something that is only in the store can go back by this change now, for `who`: else why not. For its own command, that somebody
/// can send without an undo.
pub fn can_go_back(model: &Model, who: &Caller, change: ChangeId) -> Result<(), Refusal> {
    let is_heard = model[Ledger].changes.get(&change).is_some_and(|row| hears_of(model, who, row));
    if is_heard { undo::why_not(model, change).map_or(Ok(()), Err) } else { Err(unknown(change)) }
}
/// Folders absent because of a change still in effect, whose contents the ledger keeps for undo.
pub fn removed_folders(model: &Model, kind: LedgerKind) -> impl Iterator<Item = &Place> {
    model[Ledger].changes.iter().filter(move |(_, row)| row.kind == kind && row.kept.is_some()).flat_map(|(_, row)| {
        row.in_effect().filter_map(|n| match &row.parts[n as usize] {
            Piece::Whole { at, was: Image::Folder(_), is: Image::Nothing, .. } => Some(at),
            _ => None,
        })
    })
}
/// How many changes of this kind agents and programs have made since then. What was undone counts, and an undo doesn't.
pub fn made_since(model: &Model, kind: LedgerKind, since: Wall) -> usize {
    let is_one = |row: &Row| row.kind == kind && row.at >= since && row.undoes.is_none() && row.by.as_ref().is_some_and(|by| !by.is_user());
    model[Ledger].changes.iter().filter(|(_, row)| is_one(row)).count()
}
/// The user went back to a previous approved copy. Count the decision once, independently of undoing a source edit.
pub fn set_aside(cx: &mut Cx<'_>, source: ChangeId, by: ChangeId) {
    if let Some(row) = cx.model[Ledger].changes.change(&source)
        && row.kind == LedgerKind::Plugin
    {
        row.set_aside_by.get_or_insert(by);
    }
}
/// Agent changes since the cutoff, those undone, and the latest timestamp. A grant has its own brake.
pub fn agent_changes(model: &Model, kind: LedgerKind, since: Wall) -> (usize, usize, Option<Wall>) {
    let mut count = (0, 0, None);
    for (_, row) in model[Ledger].changes.iter() {
        if row.kind == kind && row.at >= since && row.undoes.is_none() && row.under.is_none() && matches!(row.by, Some(Caller::Agent { .. })) && !matches!(row.stands, Stands::UnderWay { .. }) {
            count.0 += 1;
            count.1 += usize::from(row.set_aside_by.is_some() || matches!(row.stands, Stands::Undone { .. }));
            count.2 = count.2.max(Some(row.at));
        }
    }
    count
}
/// Whose notes were changed, and when, is for the user and Atlas. Everybody else hears of what they did themselves, and of the others what
/// they hear of a change that isn't there. As long as agents have no memory, that is so for all of them, and all changes.
fn hears_of(model: &Model, who: &Caller, row: &Row) -> bool {
    let is_atlas = matches!(who, Caller::Agent { agent, role: AgentRole::Atlas } if agent.machine.is_none());
    row.kind != LedgerKind::Memory || who.is_user() || model[Ledger].notes_are_heard.get(&()).is_some() && (is_atlas || row.by.as_ref() == Some(who))
}
/// Whether agents hear of changes of notes: `memory` says so when it starts, and whenever that changes. Until then they don't.
pub fn notes_are_heard(cx: &mut Cx<'_>, yes: bool) {
    let told = &mut cx.model[Ledger].notes_are_heard;
    _ = if yes { told.insert((), ()) } else { told.remove(&()) };
}

/// Who proposed this change, if it came from an approved proposal.
pub fn proposed_by(model: &Model, change: ChangeId) -> Option<&ProposedBy> {
    model[Ledger].changes.get(&change)?.proposed.as_ref()
}

/// The latest change ID that `who` may hear of, if any.
pub fn last_change(model: &Model, who: &Caller) -> Option<ChangeId> {
    model[Ledger].changes.iter().rev().find(|(_, row)| hears_of(model, who, row)).map(|(id, _)| *id)
}

stubs! {}

/// A read-only record never confers the power to undo another program's changes.
#[derive(Debug, Clone, PartialEq)]
pub struct PastChange {
    pub kind: LedgerKind,
    pub action: Line,
    pub subject: Line,
    pub summary: Option<Words>,
    pub why: Option<Words>,
    pub by: Option<Caller>,
    pub at: Wall,
}
#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Review {
    pub all: bool,
    pub files: std::collections::BTreeSet<Place>,
}
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Past {
    pub changes: Vec<PastChange>,
    pub review: Review,
}
pub fn brings_past(cx: &mut Cx<'_>, past: Past) -> Result<(), Refusal> {
    use deckhand_protocol::error::ErrorCode;
    let ledger = &cx.model[Ledger];
    if ledger.review.has_unread() || !ledger.review.is_empty() || ledger.changes.has_unread() || !ledger.changes.is_empty() {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "A change history already exists."));
    }
    if past.review != Review::default() {
        cx.model[Ledger].review.insert((), past.review);
    }
    for item in past.changes {
        let row = Row { at: item.at, summary: item.summary, why: item.why, by: item.by, ..Row::new(cx, item.kind, item.action.as_str()) };
        change::chooses(cx, row, item.subject, None, |_| None);
    }
    change::check(cx.model);
    Ok(())
}
pub fn stored_past(model: &Model) -> Past {
    let ledger = &model[Ledger];
    let changes = ledger
        .changes
        .iter()
        .filter_map(|(_, row)| {
            let [Piece::Choice { what, back: None }] = row.parts.as_slice() else { return None };
            Some(PastChange { kind: row.kind, action: row.action.clone(), subject: what.clone(), summary: row.summary.clone(), why: row.why.clone(), by: row.by.clone(), at: row.at })
        })
        .collect();
    Past { changes, review: ledger.review.get(&()).cloned().unwrap_or_default() }
}
