//! What an agent changed under one grant, of one thing and in one go, is a group: twenty saves are one undo.
//!
//! **A change goes on with the group that is open** as long as it follows on the last one of it: nobody changed the thing in between, here or
//! past Deckhand, no more than [`GROUP_IDLE`] went by, and it is the same core. Else a new one begins. A group is named by its first change.
//!
//! **An undo of a group writes nothing if somebody changed the thing since.** It says then what was there before, what the agent left and what
//! is there now. Everything is looked at before the first change goes back.
//!
//! **An agent whose work is undone again and again loses that one grant** until the user lets it go on. Groups are counted and not changes, so
//! one long run counts once, however it was undone. What was made before the user let it go on doesn't count any more.

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::library::{GrantGroupRow, GrantGroupState, GrantState, UndoConflict, UndoReply},
    error::{ErrorCode, Refusal},
    id::{ChangeId, GrantId},
    policy::Level,
    text::{Line, Sha256, Wall},
};
use serde::{Deserialize, Serialize};

use super::{
    Image, Ledger, News, Piece, Row, Stands,
    check::{Compare, Differs, expected},
    grants::{Item, Under},
    undo::{self, Part, Undoes},
};
use crate::{
    engine::{Cx, Outcome, Step, on},
    limits::{GROUP_IDLE, GROUPS_MAX},
    model::Model,
    policy,
};

/// A group, as it is stored. Which changes are in it, each of those says (`Row::group`).
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Group {
    grant: Option<GrantId>,
    item: Item,
    opened: Wall,
    last: Wall,
    changes: u32,
    /// The grant's [`round`](super::grants::Grant::round) when it began: only in that one it counts.
    #[serde(default)]
    round: u32,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    undone: bool,
    /// That it was undone was once too often for its grant.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    suspended: bool,
}
/// The group with which a grant goes on for one thing.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Open {
    group: ChangeId,
    last: ChangeId,
    at: Moment,
}

fn make_room(ledger: &mut Ledger) {
    if ledger.groups.len() >= GROUPS_MAX {
        let is_open = |id: &ChangeId| ledger.open.iter().any(|(_, open)| open.group == *id);
        let oldest = ledger.groups.iter().min_by_key(|(id, group)| (is_open(id), group.last)).map(|(id, _)| *id).expect("it is full");
        ledger.open.remove_each(|_, open| open.group == oldest);
        ledger.groups.remove(&oldest);
    }
}

/// A producer records its receipt in the unit that hears `News::Changed`, even if the request was cancelled.
pub fn pending_change(cx: &Cx<'_>) -> Option<ChangeId> {
    Some(cx.model[Ledger].bound.get(&cx.request()?)?.0)
}

/// Outstanding library changes that may still need their producer's receipt.
pub fn pending_changes(model: &Model) -> impl Iterator<Item = ChangeId> + '_ {
    model[Ledger].begun.iter().map(|(id, _)| *id)
}

/// Join one newly committed adoption to its explicit batch. A group under a grant is never a batch.
pub fn join_batch(cx: &mut Cx<'_>, first: ChangeId, change: ChangeId, item: Item) {
    let ledger = &mut cx.model[Ledger];
    let row = ledger.changes.get(&change).expect("just committed");
    assert!(row.group.is_none() && row.under.is_none() && row.stands == Stands::Done);
    let at = row.at;
    if first == change {
        make_room(ledger);
        ledger.groups.insert(first, Group { grant: None, item, opened: at, last: at, changes: 0, round: 0, undone: false, suspended: false });
    }
    let Some(group) = ledger.groups.change(&first) else { return };
    assert!(group.grant.is_none());
    group.changes += 1;
    group.last = at;
    group.undone = false;
    ledger.changes.change(&change).expect("just committed").group = Some(first);
}

/// In the unit in which a change is done that was made under a grant.
pub(super) fn joins(cx: &mut Cx<'_>, id: ChangeId, under: Under) {
    let (now, Under { grant, item }) = (cx.now(), under);
    let key = (grant, item);
    let open = cx.model[Ledger].open.get(&key).filter(|open| now.mono.since(open.at) <= GROUP_IDLE && follows(cx.model, id, open));
    let group = open.map_or(id, |open| open.group);
    let ledger = &mut cx.model[Ledger];
    if group == id {
        make_room(ledger);
        let round = ledger.grants.change(&key.0).map_or(0, |grant| {
            grant.groups += 1;
            grant.round
        });
        ledger.groups.insert(id, Group { grant: Some(key.0.clone()), item: key.1.clone(), opened: now.wall, last: now.wall, changes: 0, round, undone: false, suspended: false });
    }
    let its = ledger.groups.change(&group).expect("it is open");
    (its.changes, its.last) = (its.changes + 1, now.wall);
    ledger.changes.change(&id).expect("it is done").group = Some(group);
    // (one that was taken away in the last moment, or was for one time, has no more to come)
    if ledger.grants.get(&key.0).is_some_and(|grant| grant.state == GrantState::Active) {
        ledger.open.insert(key, Open { group, last: id, at: now.mono });
    } else {
        ledger.open.remove(&key);
    }
}
/// Whether this change found what the last one of the group had left, and nobody else's in between.
fn follows(model: &Model, id: ChangeId, open: &Open) -> bool {
    let changes = &model[Ledger].changes;
    let new = &changes.get(&id).expect("it is done").parts;
    let is_as_left = |left: &Piece| {
        new.iter().all(|it| match (left, it) {
            (Piece::Whole { at, is, .. }, Piece::Whole { at: there, was, .. }) => at != there || is == was,
            _ => true,
        })
    };
    let is_right = |other: ChangeId, row: &Row, n: u32| if row.group == Some(open.group) { is_as_left(&row.parts[n as usize]) } else { other < open.last };
    changes.iter().all(|(other, row)| row.over.iter().filter(|(_, over)| **over == id).all(|(n, _)| is_right(*other, row, *n)))
}

/// In the unit in which a change of a group is undone, however that came. With the last one of them the group is.
pub(super) fn is_undone(cx: &mut Cx<'_>, id: ChangeId) {
    let level = cx.model[policy::Policy].everywhere().level;
    let ledger = &mut cx.model[Ledger];
    let Some(of) = ledger.changes.get(&id).and_then(|row| row.group) else { return };
    // (somebody has looked at it. What the agent does then is something new)
    ledger.open.remove_each(|_, open| open.group == of);
    if members(ledger, of).any(|(_, row)| !matches!(row.stands, Stands::Undone { .. })) {
        return;
    }
    let Some(group) = ledger.groups.change(&of).filter(|group| !group.undone) else { return };
    group.undone = true;
    // (what was made before the user let it go on is no reason to hold it again)
    let Some(id) = &group.grant else { return };
    let Some(grant) = ledger.grants.change(id).filter(|grant| grant.round == group.round) else { return };
    grant.undone += 1;
    let is_too_much = match level {
        Level::Strict => grant.groups >= 5 && grant.undone * 10 > grant.groups * 3,
        Level::Balanced => grant.groups >= 10 && grant.undone * 2 > grant.groups,
        Level::Free => false,
    };
    if is_too_much && grant.state == GrantState::Active {
        (grant.state, group.suspended) = (GrantState::Suspended, true);
        let grant = id.clone();
        ledger.open.remove_each(|(of, _), _| *of == grant);
        cx.lasts();
        cx.tell(News::Suspended(grant));
    }
}
/// The grant that is held since this group was undone.
pub(super) fn suspended(model: &Model, group: ChangeId) -> Option<GrantId> {
    model[Ledger].groups.get(&group).filter(|group| group.suspended).and_then(|group| group.grant.clone())
}
/// Its changes that are remembered, the oldest first.
fn members(ledger: &Ledger, group: ChangeId) -> impl DoubleEndedIterator<Item = (ChangeId, &Row)> {
    ledger.changes.iter().filter(move |(_, row)| row.group == Some(group)).map(|(id, row)| (*id, row))
}
/// A part of the group over which somebody else's change lies.
fn foreign(ledger: &Ledger, group: ChangeId) -> Option<Part> {
    let is_ours = |id: &ChangeId| ledger.changes.get(id).is_some_and(|row| row.group == Some(group));
    members(ledger, group).rev().find_map(|(id, row)| row.over.iter().find(|(_, over)| !is_ours(over)).map(|(n, _)| (id, *n)))
}

pub(super) fn listed(cx: &Cx<'_>, with_undone: bool) -> Vec<GrantGroupRow> {
    let ledger = &cx.model[Ledger];
    let is_open = |id: ChangeId| ledger.open.iter().any(|(_, open)| open.group == id && cx.now().mono.since(open.at) <= GROUP_IDLE);
    let state = |id: ChangeId, group: &Group| match () {
        () if group.undone => GrantGroupState::Undone,
        () if foreign(ledger, id).is_some() => GrantGroupState::Conflict,
        () if is_open(id) => GrantGroupState::Open,
        () => GrantGroupState::Closed,
    };
    let row = |(id, it): (&ChangeId, &Group)| {
        Some(GrantGroupRow { group: *id, grant: it.grant.clone()?, target: it.item.told(), opened: it.opened, last: it.last, changes: it.changes, state: state(*id, it) })
    };
    ledger.groups.iter().filter(|(_, group)| with_undone || !group.undone).filter_map(row).collect()
}

// ---- its undo
/// All of a group goes back, as one undo: for `grant.undo_group`. Nothing is written if somebody has changed the thing since: then it says
/// what they would lose.
pub fn undo_group(cx: &mut Cx<'_>, group: ChangeId) -> Outcome<UndoReply> {
    match plan(cx, group)? {
        Plan::Foreign { part, on_top } => {
            let looks = Looks { group, parts: vec![part], foreign: Some(on_top) };
            match expected(cx.model, on_top) {
                Some(place) => cx.wait(on::work(Compare(vec![place])), looks),
                None => looks.goes_on(cx, &[]),
            }
        }
        Plan::Undo(changes) => {
            let in_effect = undo::in_effect(cx.model);
            let (parts, places): (Vec<_>, Vec<_>) = in_effect.into_iter().filter(|(id, _)| changes.contains(id)).filter_map(|part| Some((part, expected(cx.model, part)?))).unzip();
            let looks = Looks { group, parts, foreign: None };
            if places.is_empty() { looks.goes_on(cx, &[]) } else { cx.wait(on::work(Compare(places)), looks) }
        }
    }
}
enum Plan {
    /// These, one after the other.
    Undo(Vec<ChangeId>),
    /// Somebody else was there: compare what that newest change left with the disk before reporting what is there now.
    Foreign { part: Part, on_top: Part },
}
fn plan(cx: &Cx<'_>, id: ChangeId) -> Result<Plan, Refusal> {
    let ledger = &cx.model[Ledger];
    let group = ledger.groups.get(&id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("There is no group of changes {id}, or not any more.")))?;
    if group.undone {
        return Err(Refusal::new(ErrorCode::AlreadyDone, "It is undone already."));
    }
    let can_go_back = |row: &Row| row.kept.is_some() || matches!(row.parts[..], [Piece::Choice { back: Some(_), .. }]) || matches!(row.stands, Stands::Undone { .. });
    // (what was there before the first of them is what this is about, and not what was there in the middle)
    if members(ledger, id).count() < group.changes as usize || !members(ledger, id).all(|(_, row)| can_go_back(row)) {
        return Err(Refusal::new(ErrorCode::Gone, "Not all of its changes are kept any more, so it can't go back as one."));
    }
    if let Some(part) = foreign(ledger, id) {
        // (not the first that somebody did after it, but what is there now)
        let on_top = undo::on_top(cx.model, part).ok_or_else(|| undo::why_not(cx.model, part.0).expect("something lies over it"))?;
        return Ok(Plan::Foreign { part, on_top });
    }
    Ok(Plan::Undo(members(ledger, id).rev().filter(|(_, row)| row.stands == Stands::Done).map(|(id, _)| id).collect()))
}
/// What was there before the group, what it left and what is there now.
fn compared(cx: &Cx<'_>, group: ChangeId, (id, n): Part, now: Sha256, why: &str) -> UndoReply {
    let (see, ledger, nothing) = (cx.see(), &cx.model[Ledger], Image::Nothing.hash());
    let left = &ledger.changes.get(&id).expect("it is of the group").parts[n as usize];
    let first = members(ledger, group).flat_map(|(_, row)| &row.parts).find(|part| part.covers(left)).expect("at least that one");
    let conflict = UndoConflict {
        target: ledger.groups.get(&group).expect("just looked").item.told(),
        why: Line::cleaned(why),
        before: first.hashes().0.and_then(|it| see.here(it)).unwrap_or(nothing),
        by_agent: left.hashes().1,
        now,
    };
    UndoReply { undone: vec![], skipped: vec![], conflict: Some(conflict), suspended: None }
}
/// A worker looks whether all is as the group left it. (Each undo looks once more, while nobody else can be at its places.)
#[derive(Debug, Clone, PartialEq)]
struct Looks {
    group: ChangeId,
    parts: Vec<Part>,
    /// When `Some`, `came` compared that newest tracked change on top of `parts[0]` against the disk.
    foreign: Option<Part>,
}
impl Step for Looks {
    type Came = Vec<Differs>;
    type Reply = UndoReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Differs>, Refusal>) -> Outcome<UndoReply> {
        self.goes_on(cx, &came?)
    }
}
impl Looks {
    fn goes_on(self, cx: &mut Cx<'_>, came: &[Differs]) -> Outcome<UndoReply> {
        let changes = match plan(cx, self.group)? {
            Plan::Foreign { part, on_top } => {
                if self.foreign == Some(on_top)
                    && let Some(differs) = came.first()
                    && let Some(now) = differs.as_ref().map_err(Refusal::clone)?
                {
                    return Ok(compared(cx, self.group, part, now.hash(), "Somebody has changed it since, and not here. Compare the two before you put anything back.").into());
                }
                let (by, n) = on_top;
                let row = cx.model[Ledger].changes.get(&by).expect("just found");
                let (was, is) = row.parts[n as usize].hashes();
                let now = if self.foreign == Some(on_top) && row.is_theirs() { was.and_then(|it| cx.see().here(it)).unwrap_or(Image::Nothing.hash()) } else { is };
                let why = format!("It was changed again since, by {by}. Undo that first, or leave it.");
                return Ok(compared(cx, self.group, part, now, &why).into());
            }
            Plan::Undo(changes) => changes,
        };
        if self.foreign.is_some() {
            return Err(Refusal::new(ErrorCode::Stale, "It was changed again in the meantime."));
        }
        let in_effect = undo::in_effect(cx.model);
        for (part, differs) in self.parts.iter().zip(came).filter(|(part, _)| in_effect.contains(part)) {
            if let Some(now) = differs.as_ref().map_err(Refusal::clone)? {
                return Ok(compared(cx, self.group, *part, now.hash(), "Somebody has changed it since, and not here. Compare the two before you put anything back.").into());
            }
        }
        Undoes::group(self.group, &changes).goes_on(cx)
    }
}

/// What always holds.
pub(super) fn check(model: &Model) {
    let ledger = &model[Ledger];
    assert!(ledger.groups.len() <= GROUPS_MAX, "more groups than are kept");
    for (id, group) in ledger.groups.iter() {
        let its = members(ledger, *id).count();
        assert!(group.changes > 0 && its <= group.changes as usize, "{id} has {its} changes, and says that it has {}", group.changes);
    }
    for (id, grant) in ledger.grants.iter() {
        // (the oldest are forgotten, and stay counted)
        let its = || ledger.groups.iter().filter(|(_, group)| group.grant.as_ref() == Some(id) && group.round == grant.round);
        assert!(its().count() <= grant.groups as usize && its().filter(|(_, group)| group.undone).count() <= grant.undone as usize, "{id} has more groups than it counts");
    }
    for ((grant, item), open) in ledger.open.iter() {
        let its = ledger.groups.get(&open.group).expect("an open group that isn't there");
        assert!(its.grant.as_ref() == Some(grant) && its.item == *item && !its.undone, "{} is open for something else, or is undone", open.group);
        assert!(ledger.grants.get(grant).is_some_and(|grant| matches!(grant.state, GrantState::Active | GrantState::Paused)), "{} is open, and its grant is over", open.group);
    }
}
