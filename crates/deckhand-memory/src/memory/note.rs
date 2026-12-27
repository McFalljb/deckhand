//! Notes: a row for each, and to save one, to forget one, to pin, lock and move it, and to put one back. **All that is decided, the note and the
//! ledger's line about it are one unit.** So of two at once one is after the other, and a kill or a full disk leaves all of it, or nothing.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_files::secrets::hidden;
use deckhand_protocol::{
    authority::{Is, Target, offers},
    caller::{AgentRole, Caller},
    command::{
        CommandArgs, CommandName,
        desk::Done,
        library::{
            ForgetReply, LedgerKind, MemoryForget, MemoryLock, MemoryMove, MemoryNote, MemoryPin, MemoryUndo, NoteOwner, NoteReply, OwnedByEveryone, OwnedByFolder, OwnedByProject, OwnerUnknown,
        },
    },
    error::{Detail, ErrorCode, Refusal, RoomDetail},
    id::{AgentId, ChangeId, ConversationId, NoteId},
    memory::{NoteOrEntry, NoteRef, NoteRev},
    number::Count,
    policy::{Level, Reach},
    text::{HarnessId, Line, Text, Wall},
};
use serde::{Deserialize, Serialize};
use sha2::Digest;

use super::{
    Act, Chat, Memory, Owner, Row, Sees, SignIn, Those, What, Whose, asked,
    close::Runs,
    forget::{Prints, changed_note_id, folded, forgets, is_derived_from, may_be_saved},
    own_project,
    scan::{a_text, an_error},
    timeline, unasked,
};
use crate::{
    engine::{Cx, Handle, Outcome, tokens::Given},
    ledger,
    limits::{NOTES_A_DAY_BALANCED, NOTES_A_DAY_STRICT, NOTES_MAX, NOTES_OF_ONE_MAX, PINNED_CHARS_MAX},
    model::{Model, place::Place},
    policy,
    views::See,
    workspace,
};

/// A note, as it is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Note {
    pub owner: Owner,
    /// On one line, and `scan` has let it in.
    pub text: String,
    /// The change that made it what it is, also if that has put it back: so its name is never again what it was.
    pub version: ChangeId,
    /// When the text was written, and by whom.
    pub at: Wall,
    pub by: Author,
    /// The exact error that it answers.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The chats that it came from, the newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<From>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Author {
    pub source: Source,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub agent: Option<AgentId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub harness: Option<HarnessId>,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Source {
    User,
    Agent,
    Atlas,
    /// It stays a job's, whichever agent writes it anew.
    Job,
}
/// A chat that a note came from. That it is named says nothing of who may see that chat.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct From {
    pub conversation: ConversationId,
    /// `None`: nobody can tell with which account it was.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sign_in: Option<SignIn>,
    pub owner: Owner,
}
/// So many of them, the newest.
const CHATS_MAX: usize = 4;
/// What a change took the place of, for as long as the ledger has that change.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Replaced {
    pub(super) note: NoteId,
    /// `None`: it wasn't there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(super) was: Option<Note>,
    /// It had been forgotten, and this change brought it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    was_forgotten: bool,
}
/// A note kept only as history (archived or superseded): visible only to the user here and Atlas.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Archived {
    pub owner: Owner,
    pub text: String,
    pub at: Wall,
    pub by: Author,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chats: Vec<From>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<String>,
}
/// Outcome of bringing a note into the store.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Brought {
    /// Saved under its own id.
    Added(NoteId),
    /// A note with the same id already stood here with other text, so this one came in beside it under a deterministic id.
    Beside(NoteId),
    /// Already here under this id (with the same text, or unreadable from a newer Deckhand).
    AlreadyThere,
}

/// All that a note or an entry is, in short.
pub(super) fn rev_of(row: &impl Serialize) -> NoteRev {
    let hash = sha2::Sha256::digest(serde_json::to_vec(row).expect("a row is JSON"));
    NoteRev([hash[0], hash[1], hash[2], hash[3]])
}

impl Note {
    /// Its name with all that it is now: whoever changes it says that they have seen this.
    pub fn name(&self, id: &NoteId) -> NoteRef {
        NoteRef { note: id.clone(), rev: rev_of(self) }
    }
    fn may(&self, sees: &Sees, act: Act) -> bool {
        sees.may(act, &Row { owner: &self.owner, what: What::Note { locked: self.locked } })
    }
    fn may_change(&self, sees: &Sees) -> Result<(), Refusal> {
        match (self.may(sees, Act::Change), self.locked) {
            (true, _) => Ok(()),
            (_, true) => Err(Refusal::new(ErrorCode::Locked, "The user locked this note.")),
            _ => Err(Refusal::new(ErrorCode::UserOnly, "This note isn't your project's, so you can only read it.")),
        }
    }
    /// What it says, in a sentence for somebody who may see it.
    fn told(&self, id: &NoteId) -> String {
        format!("{} ({}{})", quoted(&self.text), self.name(id), if self.pinned { ", pinned" } else { "" })
    }
    /// The chats that it came from, as far as somebody sees them.
    pub(super) fn chats_for<'a>(&'a self, sees: &'a Sees) -> impl Iterator<Item = &'a ConversationId> {
        self.chats.iter().filter(move |it| chat_is_seen(it, sees)).map(|it| &it.conversation)
    }
}
pub(super) fn chat_is_seen(it: &From, sees: &Sees) -> bool {
    match &it.sign_in {
        Some(sign_in) => sees.may(Act::See, &Row { owner: &it.owner, what: What::Speech(&Chat { sign_in: sign_in.clone(), conversation: it.conversation.clone() }) }),
        None => sees.speech == Those::All && sees.sign_ins == Those::All,
    }
}

// ---- what others use

/// One of them, as it is now, to show it.
pub(super) fn seen<'a>(model: &'a Model, sees: &Sees, id: &NoteId) -> Option<&'a Note> {
    model[Memory].notes.get(id).filter(|note| note.may(sees, Act::See))
}
/// All notes that somebody sees, and to the user all there are.
pub fn notes<'a>(model: &'a Model, sees: &'a Sees) -> Result<impl Iterator<Item = (&'a NoteId, &'a Note)>, Refusal> {
    Ok(model[Memory].is_readable()?.notes.iter().filter(|(_, note)| note.may(sees, Act::See)))
}
/// Archived and superseded notes kept as history. Visible only to the user here and Atlas.
pub fn history<'a>(model: &'a Model, sees: &'a Sees) -> Result<impl Iterator<Item = (&'a NoteId, &'a Archived)>, Refusal> {
    let allow = sees.nobodys && sees.notes == Those::All;
    Ok(model[Memory].is_readable()?.history.iter().filter(move |_| allow))
}
/// What a pinned note takes of the text that each agent gets at its start: with what stands around it there.
pub fn takes_at_start(text: &str) -> usize {
    text.chars().count() + 30
}
/// Brings a note in as it was elsewhere, but for its version. All that was forgotten there came first.
/// If a note with this id is already here with different text, the new one comes in beside it under a deterministic id.
pub fn brings_note(cx: &mut Cx<'_>, id: &NoteId, note: Note) -> Result<Brought, Refusal> {
    brings_notes(cx, vec![(id.clone(), note)])?.into_iter().next().expect("one item")
}
/// Bulk-brings notes while indexing existing texts, per-owner counts, pinned budgets, and forgotten prints once.
/// Runs every validation, duplicate, capacity, pinned-budget, and forgotten check on each note.
pub fn brings_notes(cx: &mut Cx<'_>, items: Vec<(NoteId, Note)>) -> Result<Vec<Result<Brought, Refusal>>, Refusal> {
    cx.model[Memory].is_readable()?;
    let mut prints = Prints::of(&cx.model[Memory]);
    let unread = cx.model[Memory].notes.unread().count();
    let mut total = cx.model[Memory].notes.len() + unread;
    let mut per_owner: BTreeMap<Owner, usize> = BTreeMap::new();
    let mut seen_texts: BTreeMap<Owner, BTreeMap<String, NoteId>> = BTreeMap::new();
    let mut pinned_takes: BTreeMap<Owner, usize> = BTreeMap::new();
    for (id, note) in cx.model[Memory].notes.iter() {
        *per_owner.entry(note.owner.clone()).or_default() += 1;
        seen_texts.entry(note.owner.clone()).or_default().insert(folded(&note.text), id.clone());
        if note.pinned {
            *pinned_takes.entry(note.owner.clone()).or_default() += takes_at_start(&note.text);
        }
    }
    let mut out = Vec::with_capacity(items.len());
    for (id, note) in items {
        let (target_id, is_beside) = match cx.model[Memory].notes.find(&id) {
            Some(Err(_)) => {
                out.push(Ok(Brought::AlreadyThere));
                continue;
            }
            Some(Ok(existing)) => {
                if folded(&existing.text) == folded(&note.text) {
                    out.push(Ok(Brought::AlreadyThere));
                    continue;
                }
                let derived = changed_note_id(&id, &note.text);
                if cx.model[Memory].notes.find(&derived).is_some() {
                    out.push(Ok(Brought::AlreadyThere));
                    continue;
                }
                if prints.has_note(&id) || prints.has_note(&derived) {
                    out.push(Err(Refusal::new(ErrorCode::Forgotten, "The user has had this note forgotten.")));
                    continue;
                }
                (derived, true)
            }
            None => {
                if prints.has_note(&id) {
                    out.push(Err(Refusal::new(ErrorCode::Forgotten, "The user has had this note forgotten.")));
                    continue;
                }
                (id, false)
            }
        };
        let text = match a_text(&note.text) {
            Ok(text) => text,
            Err(why) => {
                out.push(Err(why));
                continue;
            }
        };
        if let Some(error) = note.error.as_deref()
            && let Err(why) = an_error(error)
        {
            out.push(Err(why));
            continue;
        }
        if prints.matches_text(&note.owner, &text) || note.error.as_deref().is_some_and(|error| prints.matches_text(&note.owner, error)) {
            out.push(Err(Refusal::new(ErrorCode::Forgotten, "The user has had this forgotten, or something that this text says again. Only undoing that brings it back.")));
            continue;
        }
        let key_folded = folded(&text);
        if let Some(dup_id) = seen_texts.get(&note.owner).and_then(|map| map.get(&key_folded)) {
            let dup = cx.model[Memory].notes.get(dup_id).expect("indexed note is present");
            out.push(Err(Refusal::new(ErrorCode::AlreadyExists, format!("This very note is there already: {}.", dup.told(dup_id)))));
            continue;
        }
        let owner_count = per_owner.get(&note.owner).copied().unwrap_or(0) + unread;
        if total >= NOTES_MAX || owner_count >= NOTES_OF_ONE_MAX {
            let why = format!("There can be {NOTES_MAX} notes in all, and {NOTES_OF_ONE_MAX} for one project, a folder or everyone. Have some forgotten that aren't needed any more, or replace one.");
            out.push(Err(Refusal::new(ErrorCode::NoRoom, why)));
            continue;
        }
        if note.pinned && note.owner != Owner::Unknown {
            let much = takes_at_start(&text);
            let mut exceeded = None;
            for who in pinned_takes.keys().chain(std::iter::once(&note.owner)) {
                if *who == Owner::Unknown || !note.owner.is_for(who) {
                    continue;
                }
                let used: usize = pinned_takes.iter().filter(|(owner, _)| owner.is_for(who)).map(|(_, sum)| *sum).sum();
                let would_be = used + much;
                if would_be > PINNED_CHARS_MAX && would_be > used {
                    exceeded = Some((used, would_be));
                    break;
                }
            }
            if let Some((used, would_be)) = exceeded {
                let why = format!("The pinned notes that one agent gets at its start would take {would_be} of {PINNED_CHARS_MAX} characters. Shorten one, or take a pin off.");
                let [used, would_be, limit] = [used, would_be, PINNED_CHARS_MAX].map(|n| Count::from(n as u32));
                out.push(Err(Refusal::new(ErrorCode::NoRoom, why).with(Detail::Room(RoomDetail { used, would_be, limit }))));
                continue;
            }
        }
        let version = cx.new_id();
        let saved = Note { text, version, ..note };
        total += 1;
        *per_owner.entry(saved.owner.clone()).or_default() += 1;
        seen_texts.entry(saved.owner.clone()).or_default().insert(key_folded, target_id.clone());
        if saved.pinned {
            *pinned_takes.entry(saved.owner.clone()).or_default() += takes_at_start(&saved.text);
        }
        cx.model[Memory].notes.insert(target_id.clone(), saved);
        out.push(Ok(if is_beside { Brought::Beside(target_id) } else { Brought::Added(target_id) }));
    }
    Ok(out)
}
/// Bulk-brings archived or superseded notes into history, checking text hygiene and forgotten fingerprints.
pub fn brings_history(cx: &mut Cx<'_>, items: Vec<(NoteId, Archived)>) -> Result<Vec<Result<bool, Refusal>>, Refusal> {
    cx.model[Memory].is_readable()?;
    let mut prints = Prints::of(&cx.model[Memory]);
    let mut out = Vec::with_capacity(items.len());
    for (id, item) in items {
        if cx.model[Memory].history.find(&id).is_some() {
            out.push(Ok(false));
            continue;
        }
        if prints.has_note(&id) {
            out.push(Err(Refusal::new(ErrorCode::Forgotten, "The user has had this note forgotten.")));
            continue;
        }
        let text = match a_text(&item.text) {
            Ok(text) => text,
            Err(why) => {
                out.push(Err(why));
                continue;
            }
        };
        if let Some(error) = item.error.as_deref()
            && let Err(why) = an_error(error)
        {
            out.push(Err(why));
            continue;
        }
        if prints.matches_text(&Owner::Everyone, &text) || item.error.as_deref().is_some_and(|error| prints.matches_text(&Owner::Everyone, error)) {
            out.push(Err(Refusal::new(ErrorCode::Forgotten, "The user has had this forgotten, or something that this text says again. Only undoing that brings it back.")));
            continue;
        }
        cx.model[Memory].history.insert(id, Archived { text, ..item });
        out.push(Ok(true));
    }
    Ok(out)
}
/// Over all agents together: so none fills the memory of the others.
pub fn is_within_the_day(cx: &Cx<'_>) -> Result<(), Refusal> {
    let most = match level_of(cx) {
        Some(Level::Strict) => NOTES_A_DAY_STRICT,
        Some(Level::Balanced) => NOTES_A_DAY_BALANCED,
        Some(Level::Free) | None => return Ok(()),
    };
    if ledger::made_since(cx.model, LedgerKind::Memory, Wall::at(cx.now().wall.ms() - 86_400_000)) < most {
        return Ok(());
    }
    Err(Refusal::new(ErrorCode::RateLimited, format!("Agents have changed notes {most} times within a day, which is the most that they may. Say it in your answer, or let the user save it.")))
}

/// `None`: it isn't an agent.
pub(super) fn level_of(cx: &Cx<'_>) -> Option<Level> {
    let Caller::Agent { agent, .. } = cx.caller else { return None };
    Some(policy::rights_of(cx.model, agent).map_or(Level::Strict, |rights| rights.level()))
}

// ---- what the commands share

/// What each of them is about. **Nobody is asked about what can't be:** `looks` says why at once, to whoever may do such a thing at all, and
/// hears of notes without a question. To whoever doesn't, nothing is said before the user has agreed: then `run` says it.
pub(super) fn about<C: CommandArgs>(cx: &Cx<'_>, is: Is, looks: impl FnOnce(&Sees) -> Result<(), Refusal>) -> Result<Target, Refusal> {
    let off = (!cx.model[Memory].is_on()).then_some(CommandName::MemorySetEnabled);
    let sees = asked(cx);
    if offers(cx.caller.asker(&Given(cx.model)), C::NAME) && (off.is_none() || cx.caller.is_user()) && hears_at_once(cx, &sees) {
        looks(&sees)?;
    }
    Ok(Target { off, ..Target::new(Reach::OwnSession, is) })
}
/// Whether nobody has to be asked before they hear of notes. `sees`: once somebody was.
fn hears_at_once(cx: &Cx<'_>, sees: &Sees) -> bool {
    unasked(cx.model, cx.caller) == *sees
}
/// The note that somebody has seen, to change it. **If it isn't there as they have seen it, nothing may be done to it.**
pub(super) fn find<'a>(model: &'a Model, sees: &Sees, seen: &NoteRef) -> Result<&'a Note, Refusal> {
    let id = &seen.note;
    let now = match model[Memory].is_readable()?.notes.find(id) {
        Some(Ok(now)) if now.may(sees, Act::See) => now,
        Some(Err(_)) if sees.notes == Those::All => return Err(Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote {id}, and this one can't read it. It stays as it is."))),
        _ => return Err(Refusal::new(ErrorCode::NotFound, format!("There is no {id}, or not any more."))),
    };
    if now.name(id) != *seen {
        return Err(Refusal::new(ErrorCode::Stale, format!("This note was changed since. Now it says: {}.", now.told(id))));
    }
    now.may_change(sees).map(|()| now)
}
/// **The one way to change a note:** with the ledger's line about it, and what was there before. `to`: `None` if it goes. `undoes`: the change
/// that this sets back, whoever asked for that.
pub(super) fn writes(cx: &mut Cx<'_>, action: &str, id: &NoteId, to: Option<Note>, undoes: Option<ChangeId>, was_forgotten: bool) -> ChangeId {
    let change = ledger::chosen(cx, LedgerKind::Memory, Line::cleaned(action), Line::cleaned(&id.to_string()), undoes, |change| MemoryUndo { change }.into());
    let memory = &mut cx.model[Memory];
    let was = memory.notes.get(id).cloned();
    // (what they did or agreed to, and all from before that, no agent undoes)
    if cx.caller.is_user() || action == "forgotten" || was.iter().chain(&to).any(|note| note.pinned) {
        memory.decided.insert((), change);
    }
    if let Some(to) = to {
        drop(memory.notes.insert(id.clone(), Note { version: change, ..to }))
    } else {
        drop(memory.notes.remove(id))
    }
    memory.replaced.insert(change, Replaced { note: id.clone(), was, was_forgotten });
    // (whoever is told so can rely on it, also after a power cut)
    cx.lasts();
    change
}
fn answers(cx: &mut Cx<'_>, action: &str, id: &NoteId, to: Note) -> Outcome<NoteReply> {
    is_within_the_day(cx)?;
    fits(cx.model, id, &to)?;
    let change = writes(cx, action, id, Some(to), None, false);
    reply(cx, id, Some(change))
}
fn reply(cx: &Cx<'_>, id: &NoteId, change: Option<ChangeId>) -> Outcome<NoteReply> {
    let note = cx.model[Memory].notes.get(id).expect("it stays");
    Ok(NoteReply { note: note.name(id), owner: told(&cx.see(), &note.owner), change }.into())
}

/// Whether this may be a note of theirs, whoever wants it there: its text, how many there are, and what the pinned ones take. Nobody is
/// refused what changes none of that.
fn fits(model: &Model, id: &NoteId, to: &Note) -> Result<(), Refusal> {
    let all = &model[Memory].notes;
    let was = all.get(id);
    if was.is_none_or(|was| (&was.owner, &was.text, &was.error) != (&to.owner, &to.text, &to.error)) {
        if model[Memory].is_forgotten_note(id) {
            return Err(Refusal::new(ErrorCode::Forgotten, "The user has had this note forgotten."));
        }
        a_text(&to.text)?;
        to.error.as_deref().map_or(Ok(()), an_error)?;
        [Some(&to.text), to.error.as_ref()].into_iter().flatten().try_for_each(|text| may_be_saved(model, &Whose::Of(to.owner.clone()), text))?;
        let text = folded(&to.text);
        if let Some((id, note)) = all.iter().find(|(its, note)| *its != id && note.owner == to.owner && folded(&note.text) == text) {
            return Err(Refusal::new(ErrorCode::AlreadyExists, format!("This very note is there already: {}.", note.told(id))));
        }
    }
    // (one that can't be read here can be anybody's)
    let unread = all.unread().count();
    let its = || all.iter().filter(|(_, note)| note.owner == to.owner).count() + unread;
    if was.is_none() && all.len() + unread >= NOTES_MAX || was.is_none_or(|was| was.owner != to.owner) && its() >= NOTES_OF_ONE_MAX {
        let why = format!("There can be {NOTES_MAX} notes in all, and {NOTES_OF_ONE_MAX} for one project, a folder or everyone. Have some forgotten that aren't needed any more, or replace one.");
        return Err(Refusal::new(ErrorCode::NoRoom, why));
    }
    if to.pinned && was.is_none_or(|was| !was.pinned || was.owner != to.owner || was.text != to.text) { has_room_for_pins(model, id, to) } else { Ok(()) }
}
/// All pinned notes that one agent gets have to fit, whole. Nobody is refused what makes them fewer. (What is nobody's no agent gets.)
fn has_room_for_pins(model: &Model, id: &NoteId, to: &Note) -> Result<(), Refusal> {
    // (what those of each owner take, before and after)
    let mut takes = BTreeMap::from([(&to.owner, [0, takes_at_start(&to.text)])]);
    for (its, note) in model[Memory].notes.iter().filter(|(_, note)| note.pinned) {
        let (sums, much) = (takes.entry(&note.owner).or_default(), takes_at_start(&note.text));
        *sums = [sums[0] + much, sums[1] + if its == id { 0 } else { much }];
    }
    for who in takes.keys().filter(|who| ***who != Owner::Unknown && to.owner.is_for(who)) {
        let [used, would_be] = [0, 1].map(|n| takes.iter().filter(|(owner, _)| owner.is_for(who)).map(|(_, sums)| sums[n]).sum::<usize>());
        if would_be > PINNED_CHARS_MAX && would_be > used {
            let why = format!("The pinned notes that one agent gets at its start would take {would_be} of {PINNED_CHARS_MAX} characters. Shorten one, or take a pin off.");
            let [used, would_be, limit] = [used, would_be, PINNED_CHARS_MAX].map(|n| Count::from(n as u32));
            return Err(Refusal::new(ErrorCode::NoRoom, why).with(Detail::Room(RoomDetail { used, would_be, limit })));
        }
    }
    Ok(())
}
fn may_pin(who: &Caller, pinned: bool, note: Option<&Note>) -> Result<(), Refusal> {
    let is_a_jobs = matches!(who, Caller::Agent { role: AgentRole::Job, .. }) || note.is_some_and(|note| note.by.source == Source::Job);
    if pinned && is_a_jobs && !who.is_user() { Err(Refusal::new(ErrorCode::UserOnly, "What a job wrote only the user can pin.")) } else { Ok(()) }
}

/// Projects went from one place to another, all at once, and their notes with them: what they had forgotten is there by now. Wherever
/// something came to, a note is there once, or not at all if it was forgotten there or by who came. **Who looks only at those that moved
/// misses what stood there before.**
pub(super) fn go_along(memory: &mut Memory, went: &[(Place, Place)], now: ChangeId) {
    let goes = |note: &mut Note| [&mut note.owner].into_iter().chain(note.chats.iter_mut().map(|it| &mut it.owner)).for_each(|owner| owner.went(went));
    let mut came = BTreeSet::new();
    memory.notes.change_each(|id, note| {
        let before = note.clone();
        goes(note);
        if note.owner != before.owner {
            came.insert(id.clone());
        }
        if *note != before {
            note.version = now;
        }
    });
    memory.replaced.change_each(|_, it| it.was.iter_mut().for_each(goes));
    memory.history.change_each(|_, it| {
        it.owner.went(went);
        it.chats.iter_mut().for_each(|chat| chat.owner.went(went));
    });
    let came_to = |owner: &Owner| went.iter().any(|(_, to)| matches!(owner, Owner::Folder(at) | Owner::Project(at) if at == to));
    // (of two that say the same the one stays that was there, also if one of its chats moved)
    let mut there: Vec<_> = memory.notes.iter().filter(|(_, note)| came_to(&note.owner)).map(|(id, _)| (!came.contains(id), id.clone())).collect();
    there.sort();
    for (_, id) in there {
        let note = memory.notes.get(&id).expect("each is there once");
        let is_twice = memory.notes.iter().any(|(its, it)| *its != id && it.owner == note.owner && folded(&it.text) == folded(&note.text));
        if is_twice || memory.is_forgotten(&note.owner, &note.text) {
            memory.notes.remove(&id);
        }
    }
}
pub(super) fn check(model: &Model) {
    let (memory, mut said) = (&model[Memory], BTreeSet::new());
    for (id, note) in memory.notes.iter() {
        assert!(!memory.is_forgotten(&note.owner, &note.text) && !memory.is_forgotten_note(id), "{id} was forgotten, and is there");
        assert!(said.insert((&note.owner, folded(&note.text))), "{id} is there twice");
    }
    for (id, item) in memory.history.iter() {
        assert!(!memory.is_forgotten(&item.owner, &item.text) && !memory.is_forgotten_note(id), "archived {id} was forgotten, and is there");
    }
}

// ---- the commands

/// What a new note, or a new text of one, is once all that can be said before the user is asked has let it in.
struct Checked<'a> {
    text: String,
    owner: Owner,
    old: Option<&'a Note>,
}
fn checked<'a>(new: &MemoryNote, cx: &'a Cx<'_>, sees: &Sees) -> Result<Checked<'a>, Refusal> {
    let text = a_text(new.text.as_str())?;
    new.error.as_ref().map_or(Ok(()), |error| an_error(error.as_str()))?;
    let old = new.replace.as_ref().map(|seen| find(cx.model, sees, seen)).transpose()?;
    may_pin(cx.caller, new.pin == Some(true), old)?;
    let owner = match (&new.owner, old) {
        (Some(_), Some(_)) => return Err(Refusal::new(ErrorCode::BadArguments, "A note is replaced where it is. Leave out for whom it is, or move it.")),
        (Some(owner), None) => gets_there(sees, meant(cx, owner))?,
        (None, Some(old)) => old.owner.clone(),
        (None, None) => gets_there(sees, Ok(whose_agent(cx, sees)?))?,
    };
    if !cx.caller.is_user() && new.pin.is_none() && old.is_some_and(|old| old.pinned) {
        return Err(Refusal::new(ErrorCode::NotNow, "This note is pinned, so each agent there would get the new text at its start. Say whether it stays pinned: with a pin the user is asked."));
    }
    [Some(&*text), new.error.as_ref().map(Text::as_str)].into_iter().flatten().try_for_each(|text| may_be_saved(cx.model, &Whose::Of(owner.clone()), text))?;
    Ok(Checked { text, owner, old })
}
/// Whom a note is to be for, if they may write for that one. Whoever may only write for their own project hears the same of every other,
/// also of one that isn't there: which there are is nothing for them.
fn gets_there(sees: &Sees, owner: Result<Owner, Refusal>) -> Result<Owner, Refusal> {
    match owner {
        Ok(owner) if sees.may(Act::Change, &Row { owner: &owner, what: What::Note { locked: false } }) => Ok(owner),
        Err(why) if sees.changes == Those::All => Err(why),
        _ => Err(Refusal::new(ErrorCode::UserOnly, "You can only save notes for your own project. For everyone, a folder or another project the user or Atlas does it.")),
    }
}
impl Handle<Memory> for MemoryNote {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        // (to take a pin off is to change it, too. Whoever names a note as it is has seen that it is pinned. To whoever doesn't hear of notes
        // at once it isn't said by this either: for them each note counts as pinned, there or not)
        let sees = asked(cx);
        let was_pinned = || self.replace.as_ref().is_some_and(|seen| !hears_at_once(cx, &sees) || find(cx.model, &sees, seen).is_ok_and(|old| old.pinned));
        let pinned = self.pin.is_some_and(|pin| pin || was_pinned());
        about::<Self>(cx, Is::NewNote { pinned }, |sees| checked(self, cx, sees).map(drop))
    }
    /// All of the text as it will stand there, whatever else has to be shorter for it.
    fn asks(&self, cx: &Cx<'_>) -> String {
        let Ok(Checked { text, owner, .. }) = checked(self, cx, &asked(cx)) else { return Self::NAME.about().into() };
        let whom = if self.owner.is_none() && self.replace.is_none() { "every agent of its project".into() } else { agents_of(cx, &owner) };
        let how = match self.pin {
            Some(true) => format!("Tell this to {whom} at its start"),
            Some(false) => format!("Save this, unpinned, for {whom}"),
            None => format!("Save this for {whom}"),
        };
        format!("{how}: {}", quoted(&text))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        let sees = asked(cx);
        let Checked { text, owner, old } = checked(&self, cx, &sees)?;
        if self.keep_both != Some(true) {
            let runs = Runs::of(&text);
            let replaces = |id: &NoteId| self.replace.as_ref().is_some_and(|seen| seen.note == *id);
            let mut others = cx.model[Memory].notes.iter().filter(|(id, note)| !replaces(id) && note.owner == owner && note.may(&sees, Act::Change));
            // (the very same is told as that)
            if let Some((id, note)) = others.find(|(_, note)| runs.are_close(&note.text) && folded(&note.text) != folded(&text)) {
                return Err(Refusal::new(ErrorCode::SimilarExists, format!("Nothing was saved, for nearly the same is there already: {}.", note.told(id))));
            }
        }
        let (by, chats) = by_whom(cx, old);
        let note = Note {
            owner,
            text,
            // (`writes` gives it its own)
            version: ChangeId::here(1),
            at: cx.now().wall,
            by,
            error: self.error.map(|error| error.as_str().into()).or_else(|| old?.error.clone()),
            chats,
            pinned: self.pin.unwrap_or(old.is_some_and(|old| old.pinned)),
            locked: old.is_some_and(|old| old.locked),
        };
        let action = if old.is_some() { "replaced" } else { "saved" };
        let id = self.replace.map_or_else(|| NoteId::named(&cx.nonce()[..12]).expect("letters and digits"), |seen| seen.note);
        answers(cx, action, &id, note)
    }
}
// A copy can have been locked, moved, or changed again. Check the whole cascade before writing anything.
fn may_forget_copies(model: &Model, sees: &Sees, id: &NoteId) -> Result<(), Refusal> {
    let mut pending = vec![id];
    let mut checked = BTreeSet::from([id]);
    while let Some(parent) = pending.pop() {
        for (child, note) in model[Memory].notes.iter() {
            if is_derived_from(child, parent) && checked.insert(child) {
                if !note.may(sees, Act::See) {
                    return Err(Refusal::new(ErrorCode::UserOnly, "Only the user can forget this note and all its copies."));
                }
                note.may_change(sees)?;
                pending.push(child);
            }
        }
    }
    Ok(())
}
impl Handle<Memory> for MemoryForget {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| match &self.what {
            NoteOrEntry::Note(note) => find(cx.model, sees, note).and_then(|_| may_forget_copies(cx.model, sees, &note.note)),
            NoteOrEntry::Entry(entry) => timeline::forget::finds(cx, sees, entry).map(drop),
        })
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ForgetReply> {
        let seen = match self.what {
            NoteOrEntry::Note(note) => note,
            NoteOrEntry::Entry(entry) => return timeline::forget::forgets_entry(cx, &entry),
        };
        is_within_the_day(cx)?;
        let (sees, id) = (asked(cx), seen.note.clone());
        let note = find(cx.model, &sees, &seen)?.clone();
        may_forget_copies(cx.model, &sees, &id)?;
        // (they stay: nobody has said that these are to be forgotten, too)
        let reaches = |its: &Owner| its.is_for(&note.owner) || note.owner.is_for(its);
        let same = notes(cx.model, &sees)?.filter(|(its, it)| **its != id && reaches(&it.owner) && folded(&it.text) == folded(&note.text));
        let (also, still_in): (Vec<_>, Vec<_>) = (same.map(|(id, it)| it.name(id)).collect(), note.chats_for(&sees).cloned().collect());
        let change = forgets(cx, &id, &note, None);
        let entries = cx.model[Memory].forgotten.get(&change).is_some_and(|it| it.text.is_some()).then(timeline::forget::others_go);
        Ok(ForgetReply { change, note: Some(id), still_in: Some(still_in).filter(|all| !all.is_empty()), also: Some(also).filter(|all| !all.is_empty()), entries }.into())
    }
}
impl Handle<Memory> for MemoryPin {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| find(cx.model, sees, &self.note).and_then(|note| may_pin(cx.caller, self.pinned, Some(note))))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let Ok(note) = find(cx.model, &asked(cx), &self.note) else { return Self::NAME.about().into() };
        let whom = if self.pinned { format!("{} at its start", agents_of(cx, &note.owner)) } else { "no agent at its start any more".into() };
        format!("Tell this to {whom}: {}", quoted(&note.text))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        let note = find(cx.model, &asked(cx), &self.note)?.clone();
        may_pin(cx.caller, self.pinned, Some(&note))?;
        if note.pinned == self.pinned {
            return reply(cx, &self.note.note, None);
        }
        answers(cx, if self.pinned { "pinned" } else { "unpinned" }, &self.note.note, Note { pinned: self.pinned, ..note })
    }
}
impl Handle<Memory> for MemoryLock {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Itself, |sees| find(cx.model, sees, &self.note).map(drop))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        let note = find(cx.model, &asked(cx), &self.note)?.clone();
        if note.locked == self.locked {
            return reply(cx, &self.note.note, None);
        }
        answers(cx, if self.locked { "locked" } else { "unlocked" }, &self.note.note, Note { locked: self.locked, ..note })
    }
}
/// The note as it is there then.
fn moved(command: &MemoryMove, cx: &Cx<'_>, sees: &Sees) -> Result<Note, Refusal> {
    let (note, owner) = (find(cx.model, sees, &command.note)?, gets_there(sees, meant(cx, &command.owner))?);
    if owner == note.owner {
        return Err(Refusal::new(ErrorCode::AlreadyDone, format!("This note is already for {}.", called(&cx.see(), &owner))));
    }
    // (others would get it at their start, and the user has only agreed for those before)
    if note.pinned && !cx.caller.is_user() {
        return Err(Refusal::new(ErrorCode::NotNow, "This note is pinned. Take the pin off first, and pin it again where it is then."));
    }
    Ok(Note { owner, ..note.clone() })
}
impl Handle<Memory> for MemoryMove {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| moved(self, cx, sees).map(drop))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        let Ok(note) = moved(self, cx, &asked(cx)) else { return Self::NAME.about().into() };
        format!("Give this note to {}: {}", called_shortly(cx, &note.owner), quoted(&note.text))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<NoteReply> {
        let note = moved(&self, cx, &asked(cx))?;
        answers(cx, "moved", &self.note.note, note)
    }
}

/// Whether whoever asks may undo this. What the user decided or agreed to, and all from before that, no agent does.
pub(super) fn is_theirs_to_undo(cx: &Cx<'_>, id: ChangeId) -> Result<(), Refusal> {
    let decided = &cx.model[Memory].decided;
    let is_the_users = decided.has_unread() || decided.get(&()).is_some_and(|last| *last >= id);
    if is_the_users && !cx.caller.is_user() { Err(Refusal::new(ErrorCode::UserOnly, "This is the user's to undo.")) } else { Ok(()) }
}
/// What this change replaced, for whoever may put it back.
fn replaced<'a>(id: ChangeId, cx: &'a Cx<'_>, sees: &Sees) -> Result<&'a Replaced, Refusal> {
    let memory = cx.model[Memory].is_readable()?;
    // (before all else: of a change that is none of a note's, or that they don't hear of, nobody learns anything by its number)
    let it = memory.replaced.get(&id).ok_or_else(|| ledger::unknown(id))?;
    ledger::can_go_back(cx.model, cx.caller, id)?;
    let ends = || it.was.iter().chain(memory.notes.get(&it.note));
    if !ends().all(|note| note.may(sees, Act::See)) {
        return Err(ledger::unknown(id));
    }
    is_theirs_to_undo(cx, id)?;
    // (its project came to where the same was said, or forgotten: `go_along`)
    if ends().next().is_none() {
        return Err(Refusal::new(ErrorCode::Gone, "This note isn't there any more, so nothing was undone. If another one says the same, have that forgotten."));
    }
    ends().try_for_each(|note| note.may_change(sees))?;
    if it.was_forgotten {
        may_forget_copies(cx.model, sees, &it.note)?;
    }
    Ok(it)
}
/// The ledger has this done, for whoever undoes a change of a note there.
impl Handle<Memory> for MemoryUndo {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| timeline::forget::may_go_back(cx, sees, self.change).unwrap_or_else(|| replaced(self.change, cx, sees).map(drop)))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if let Some(may) = timeline::forget::may_go_back(cx, &asked(cx), self.change) {
            may?;
            timeline::forget::goes_back(cx, self.change)?;
            return Ok(Done {}.into());
        }
        let Replaced { note: id, was, was_forgotten } = replaced(self.change, cx, &asked(cx))?.clone();
        let now = cx.model[Memory].notes.get(&id).cloned();
        match (was, now) {
            (Some(was), _) => {
                // **A forgotten text comes back only so.** (If the note doesn't, this stays, too: the whole unit goes)
                let was_forgotten = cx.model[Memory].forgotten.remove(&self.change).is_some();
                timeline::forget::remembered(cx, self.change);
                fits(cx.model, &id, &was)?;
                writes(cx, "undone", &id, Some(was), Some(self.change), was_forgotten);
            }
            (None, Some(now)) if was_forgotten => _ = forgets(cx, &id, &now, Some(self.change)),
            (None, Some(_)) => _ = writes(cx, "undone", &id, None, Some(self.change), false),
            (None, None) => unreachable!("`replaced` says that it is gone"),
        }
        Ok(Done {}.into())
    }
}

// ---- who writes it, and whose it is

/// All that is said of a text's author. They don't say it themselves.
pub(super) fn by_whom(cx: &Cx<'_>, old: Option<&Note>) -> (Author, Vec<From>) {
    let mut chats = old.map(|old| old.chats.clone()).unwrap_or_default();
    let Caller::Agent { agent, role } = cx.caller else { return (Author { source: Source::User, agent: None, harness: None }, chats) };
    // (an agent that writes a job's note anew doesn't make it somebody else's)
    let source = match role {
        _ if old.is_some_and(|old| old.by.source == Source::Job) => Source::Job,
        AgentRole::Atlas => Source::Atlas,
        AgentRole::TabAgent => Source::Agent,
        AgentRole::Job => Source::Job,
    };
    let runs = cx.model[Memory].runs.get(agent);
    if let Some((conversation, sign_in)) = runs.and_then(|runs| Some((runs.conversation.clone()?, runs.sign_in.clone()))) {
        // (under one id another account has another chat)
        chats.retain(|it| (&it.conversation, it.sign_in.as_ref()) != (&conversation, Some(&sign_in)));
        chats.drain(..(chats.len() + 1).saturating_sub(CHATS_MAX));
        chats.push(From { conversation, sign_in: Some(sign_in), owner: own_project(cx.model, agent).map_or(Owner::Unknown, Owner::Project) });
    }
    (Author { source, agent: Some(*agent), harness: runs.map(|runs| runs.sign_in.harness.clone()) }, chats)
}
/// Without a word of whose it is to be: an agent's is its project's.
fn whose_agent(cx: &Cx<'_>, sees: &Sees) -> Result<Owner, Refusal> {
    let project = if let Caller::Agent { agent, .. } = cx.caller { own_project(cx.model, agent) } else { None };
    project.map(Owner::Project).ok_or_else(|| match sees.changes {
        Those::All => Refusal::new(ErrorCode::BadArguments, "Say for whom this is: for everyone, a folder or a project."),
        Those::These(_) => Refusal::new(ErrorCode::UserOnly, "You aren't in a project, so this would be nobody's note. Say it in your answer, and the user or Atlas can save it."),
    })
}
pub(super) fn meant(cx: &Cx<'_>, owner: &NoteOwner) -> Result<Owner, Refusal> {
    match owner {
        NoteOwner::Everyone(_) => Ok(Owner::Everyone),
        NoteOwner::Project(OwnedByProject { project }) => {
            workspace::is_listed(cx.model, *project)?;
            workspace::main_of(cx.model, *project).cloned().map(Owner::Project).ok_or_else(|| Refusal::new(ErrorCode::NotNow, format!("Nobody could look at the folder of {project} yet.")))
        }
        NoteOwner::Folder(OwnedByFolder { folder }) => {
            let at = cx.place(folder, None)?;
            // (by another way to it no agent would ever get the note)
            let why = || Refusal::new(ErrorCode::NotFound, format!("There is no project in {} that Deckhand knows. Name the folder by its real path, without a link in it.", cx.see().named(&at)));
            if workspace::is_around_a_project(cx.model, &at) { Ok(Owner::Folder(at)) } else { Err(why()) }
        }
        NoteOwner::Unknown(_) => Err(Refusal::new(ErrorCode::BadArguments, "Say whose it is to be. Nobody can give a note to nobody.")),
    }
}
/// For whoever may see the note.
pub fn told(see: &See<'_>, owner: &Owner) -> NoteOwner {
    let folder = |at: &Place| NoteOwner::Folder(OwnedByFolder { folder: see.file(at) });
    match owner {
        Owner::Everyone => NoteOwner::Everyone(OwnedByEveryone {}),
        Owner::Folder(at) => folder(at),
        // (one that isn't in the list any more is still that folder's)
        Owner::Project(at) => workspace::project_at(see.model, at).map_or_else(|| folder(at), |project| NoteOwner::Project(OwnedByProject { project })),
        Owner::Unknown => NoteOwner::Unknown(OwnerUnknown {}),
    }
}
pub(super) fn called(see: &See<'_>, owner: &Owner) -> String {
    match owner {
        Owner::Everyone => "everyone".into(),
        Owner::Folder(at) => format!("all projects in {}", see.named(at)),
        Owner::Project(at) => see.named(at),
        Owner::Unknown => "nobody that is known".into(),
    }
}
/// The end of it, so that a question has room for all of a text beside it: 4 KiB, of which that can take 4,000 bytes. A folder's name is a
/// text of somebody's, too. (First it is cleaned, and then cut: half a secret isn't seen)
fn called_shortly(cx: &Cx<'_>, owner: &Owner) -> String {
    let whose = Line::cleaned(&hidden(&called(&cx.see(), owner))).as_str().replace(['“', '”'], "\"");
    if whose.len() <= 40 { whose } else { format!("…{}", &whose[whose.ceil_char_boundary(whose.len() - 37)..]) }
}
fn agents_of(cx: &Cx<'_>, owner: &Owner) -> String {
    if *owner == Owner::Everyone { "every agent".into() } else { format!("every agent of {}", called_shortly(cx, owner)) }
}
/// A text of somebody's in a sentence: as data, and without secrets.
fn quoted(text: &str) -> String {
    format!("“{}”", hidden(text).replace(['“', '”'], "\""))
}
