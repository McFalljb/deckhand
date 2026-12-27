//! What was forgotten is told by no route from that very unit on. The entry that somebody names goes at once. Others can say the same, and summaries
//! can be made of them, and nobody has read ten years of text yet: so as long as a timeline [`looks`](super::Timeline) for something, each text is
//! compared before it is told, no summary is, and none is made. Meanwhile it is looked through, some entries at a time.
//!
//! An entry that goes keeps its number, and its text for as long as the ledger can undo that. It comes back once no change holds it any more. Whatever
//! goes or comes back, the blocks above it are summed up anew.

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    authority::{Is, Target},
    command::library::{ForgetBlockReply, ForgetReply, LedgerKind, MemoryForgetBlock, MemoryUndo},
    error::{ErrorCode, Refusal},
    id::{ChangeId, TimelineId},
    memory::{BlockRef, EntryRef},
    text::Line,
};
use serde::{Deserialize, Serialize};

use super::{Block, Span, Timeline, find_mine, key, opens, read_block, read_entry, span_of};
use crate::{
    engine::{Cx, Handle, Now, Outcome},
    ledger,
    memory::{
        Memory, News, Owner, Sees, Whose, asked,
        forget::{Forgotten, Print, folded, says_one_of},
        note::{about, chat_is_seen, is_theirs_to_undo, is_within_the_day, rev_of},
    },
    model::{Model, place::Place, rows::Kept},
};

/// What a change has all entries of a timeline looked through for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Look {
    /// Those that say what it has forgotten go.
    Takes,
    /// It was undone: those that it took come back.
    GivesBack,
    /// Nobody can undo it any more: the texts that it took leave the store.
    Clears,
}
/// What a change did to the one entry that it is about, for as long as the ledger has it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Went {
    timeline: TimelineId,
    number: u32,
    /// It was an undo, and brought it back.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    is_back: bool,
}
/// How far somebody has looked. A core that starts begins anew: to look twice changes nothing.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Looking {
    until: Moment,
    /// Which timeline, from which entry on, and what for.
    at: At,
    /// Those in which something couldn't be read, and until when each waits. The others go on meanwhile.
    later: BTreeMap<TimelineId, Moment>,
}
type At = Option<(TimelineId, u32, BTreeMap<ChangeId, Look>)>;
/// So many entries at a time: some milliseconds, and then everybody else is served.
const ENTRIES: u32 = if cfg!(test) { 8 } else { 200 };
/// With so many texts to compare with. With more of them there are fewer entries.
const TEXTS: u32 = 20;
const APART: Duration = Duration::from_millis(20);
/// After something couldn't be read.
const LATER: Duration = Duration::from_secs(15 * 60);

impl Timeline {
    /// What is still looked for in it.
    pub(super) fn takes<'a>(&'a self, model: &'a Model) -> impl Iterator<Item = (ChangeId, Print)> + 'a {
        let takes = self.looks.iter().filter(|(_, look)| **look == Look::Takes);
        takes.filter_map(|(change, _)| Some((*change, model[Memory].forgotten.get(change)?.text?)))
    }
    /// By which changes something may be gone from it: those that count for it, and those that hold an entry.
    pub(in crate::memory) fn gone_by<'a>(&'a self, model: &'a Model, id: &'a TimelineId) -> impl Iterator<Item = ChangeId> + 'a {
        let count =
            model[Memory].forgotten.iter().filter(move |(_, it)| it.entry.as_ref().is_some_and(|(of, _)| of == id) || it.text.is_some() && it.counts_for(&self.owner)).map(|(change, _)| *change);
        count.chain(self.holds.iter().copied())
    }
    /// Entries still go or come back.
    pub(in crate::memory) fn is_changing(&self) -> bool {
        self.looks.values().any(|look| *look != Look::Clears)
    }
    fn looks_for(&mut self, change: ChangeId, it: &Forgotten) {
        if it.text.is_some() && it.counts_for(&self.owner) && self.length > 0 && !self.holds.contains(&change) {
            self.looks.insert(change, Look::Takes);
        }
    }
    pub(super) fn looks_for_all(&mut self, all: &Kept<ChangeId, Forgotten>) {
        all.iter().for_each(|(change, it)| self.looks_for(*change, it));
    }
}

// ---- what the rest of `memory` tells

/// This change has something forgotten.
pub(in crate::memory) fn forgotten(cx: &mut Cx<'_>, change: ChangeId) {
    let memory = &mut cx.model[Memory];
    let it = memory.forgotten.get(&change).expect("just forgotten");
    memory.timelines.change_each(|_, timeline| timeline.looks_for(change, it));
}
/// What these changes took out of a timeline: whatever says one of these, and these entries.
pub(in crate::memory) fn gone(model: &Model, id: &TimelineId, changes: &[ChangeId]) -> (Vec<Print>, BTreeSet<u32>) {
    let memory = &model[Memory];
    let named = changes.iter().filter_map(|change| memory.forgotten.get(change)?.entry.as_ref()).filter(|(of, _)| of == id);
    (changes.iter().filter_map(|change| memory.forgotten.get(change)?.text).collect(), named.map(|(_, number)| *number).collect())
}
/// It was undone.
pub(in crate::memory) fn remembered(cx: &mut Cx<'_>, change: ChangeId) {
    cx.model[Memory].timelines.change_each(|_, it| {
        it.looks.remove(&change);
        if it.holds.contains(&change) {
            it.looks.insert(change, Look::GivesBack);
        }
    });
}
/// Something is no longer in the ledger, maybe.
pub(in crate::memory) fn ledger_changed(cx: &mut Cx<'_>) {
    let is_over = |change: &ChangeId| !ledger::is_there(cx.model, *change);
    let memory = &cx.model[Memory];
    let went: Vec<_> = memory.entries_went.iter().map(|(change, _)| *change).filter(is_over).collect();
    let held: BTreeSet<_> = memory.timelines.iter().flat_map(|(_, it)| it.holds.iter().copied()).filter(is_over).collect();
    let memory = &mut cx.model[Memory];
    went.iter().for_each(|change| drop(memory.entries_went.remove(change)));
    // (one that is still looked for is cleared after that)
    memory.timelines.change_each(|_, it| it.holds.intersection(&held).for_each(|change| _ = it.looks.entry(*change).or_insert(Look::Clears)));
}
/// Projects went from one place to another, all at once. What they had forgotten did, too: so whoever came to a place, or was there, is looked
/// through for all that is forgotten there now. Two that meet both stay as they are.
pub(in crate::memory) fn go_along(memory: &mut Memory, went: &[(Place, Place)]) {
    let came_to: Vec<_> = went.iter().map(|(_, to)| to).collect();
    let forgotten = &memory.forgotten;
    memory.timelines.change_each(|_, it| {
        it.owner.went(went);
        if let Whose::Of(Owner::Project(at) | Owner::Folder(at)) = &it.owner
            && came_to.contains(&at)
        {
            it.looks_for_all(forgotten);
        }
    });
}

// ---- one entry

/// The entry that somebody has seen, to have it forgotten.
pub(in crate::memory) fn finds<'a>(cx: &'a Cx<'_>, sees: &Sees, seen: &EntryRef) -> Result<(&'a Timeline, super::Entry), Refusal> {
    let it = find_mine(cx.model, sees, &sees.curates, &seen.timeline)?;
    let none = || Refusal::new(ErrorCode::NotFound, format!("There is no entry {}, or its text was forgotten already.", seen.number));
    let entry = if seen.number < it.length { read_entry(cx, &seen.timeline, seen.number)? } else { return Err(none()) };
    if super::Open::new(cx, &seen.timeline, it).is_hidden(&entry) {
        return Err(none());
    }
    if rev_of(&entry) != seen.rev {
        return Err(Refusal::new(ErrorCode::Stale, "This entry isn't what it was. Read the timeline again."));
    }
    no_note_says(cx, &it.owner, &entry)?;
    Ok((it, entry))
}
/// To forget the text forgets the note, too, and nobody has said that.
fn no_note_says(cx: &Cx<'_>, whose: &Whose, entry: &super::Entry) -> Result<(), Refusal> {
    let Whose::Of(owner) = whose else { return Ok(()) };
    let text = folded(&entry.text);
    let Some((id, note)) = cx.model[Memory].notes.iter().find(|(_, note)| note.owner == *owner && folded(&note.text) == text) else { return Ok(()) };
    Err(Refusal::new(ErrorCode::NotNow, format!("The note {} says just this. Have that forgotten, and the entry goes with it.", note.name(id))))
}
pub(in crate::memory) fn forgets_entry(cx: &mut Cx<'_>, seen: &EntryRef) -> Outcome<ForgetReply> {
    is_within_the_day(cx)?;
    let sees = asked(cx);
    let (_, entry) = finds(cx, &sees, seen)?;
    let still_in: Vec<_> = entry.chat.iter().filter(|chat| chat_is_seen(chat, &sees)).map(|chat| chat.conversation.clone()).collect();
    let change = goes(cx, &seen.timeline, seen.number, None)?;
    let entries = cx.model[Memory].forgotten.get(&change).is_some_and(|it| it.text.is_some()).then(others_go);
    Ok(ForgetReply { change, note: None, still_in: Some(still_in).filter(|all| !all.is_empty()), also: None, entries }.into())
}
/// What whoever has something forgotten is told of entries.
pub(in crate::memory) fn others_go() -> Line {
    Line::cleaned("Entries of timelines that say this are taken out, too. Undoing this change brings them back.")
}
/// The ledger's line about an entry, with its undo.
fn writes(cx: &mut Cx<'_>, action: &str, went: Went, undoes: Option<ChangeId>) -> ChangeId {
    let what = Line::cleaned(&format!("{}.{}", went.timeline, went.number));
    let change = ledger::chosen(cx, LedgerKind::Memory, Line::cleaned(action), what, undoes, |change| MemoryUndo { change }.into());
    cx.model[Memory].entries_went.insert(change, went);
    cx.lasts();
    change
}
fn goes(cx: &mut Cx<'_>, id: &TimelineId, number: u32, undoes: Option<ChangeId>) -> Result<ChangeId, Refusal> {
    let (mut it, mut entry) = (cx.model[Memory].timelines.get(id).expect("just found").clone(), read_entry(cx, id, number)?);
    let change = writes(cx, "forgotten", Went { timeline: id.clone(), number, is_back: false }, undoes);
    let row = Forgotten { owner: Some(it.owner.clone()), text: Print::of(&folded(&entry.text)), note: None, entry: Some((id.clone(), number)) };
    entry.gone_by.insert(change);
    opens(cx, id, &mut it, [Span::entry(number)])?;
    // (it holds this one, and others are still to be looked for)
    if row.text.is_some() {
        it.looks.insert(change, Look::Takes);
    }
    it.holds.insert(change);
    let memory = &mut cx.model[Memory];
    memory.entries.insert(key(id, Span::entry(number)), entry);
    memory.timelines.insert(id.clone(), it);
    memory.forgotten.insert(change, row);
    // (as with a note: no agent undoes a forgetting, nor what came before it)
    memory.decided.insert((), change);
    forgotten(cx, change);
    cx.tell(News::Forgotten(change));
    Ok(change)
}
/// Whether this change was about an entry that whoever asks may put back.
pub(in crate::memory) fn may_go_back(cx: &Cx<'_>, sees: &Sees, change: ChangeId) -> Option<Result<(), Refusal>> {
    let went = cx.model[Memory].entries_went.get(&change)?;
    let may = || {
        cx.model[Memory].is_readable()?;
        ledger::can_go_back(cx.model, cx.caller, change)?;
        let it = find_mine(cx.model, sees, &sees.curates, &went.timeline).map_err(|_| ledger::unknown(change))?;
        is_theirs_to_undo(cx, change)?;
        // (a note can say it since it came back)
        if went.is_back { no_note_says(cx, &it.owner, &read_entry(cx, &went.timeline, went.number)?) } else { Ok(()) }
    };
    Some(may())
}
/// Undoes that. The entry that it was about is there again at once, unless something else holds it, and others that it took follow.
pub(in crate::memory) fn goes_back(cx: &mut Cx<'_>, change: ChangeId) -> Result<(), Refusal> {
    let went = cx.model[Memory].entries_went.get(&change).expect("just looked").clone();
    let (id, number) = (&went.timeline, went.number);
    if went.is_back {
        return goes(cx, id, number, Some(change)).map(drop);
    }
    let mut entry = read_entry(cx, id, number)?;
    cx.model[Memory].forgotten.remove(&change);
    let last = writes(cx, "undone", Went { is_back: true, ..went.clone() }, Some(change));
    if cx.caller.is_user() {
        cx.model[Memory].decided.insert((), last);
    }
    remembered(cx, change);
    entry.gone_by.remove(&change);
    let mut it = cx.model[Memory].timelines.get(id).expect("just found").clone();
    opens(cx, id, &mut it, [Span::entry(number)])?;
    cx.model[Memory].entries.insert(key(id, Span::entry(number)), entry);
    cx.model[Memory].timelines.insert(id.clone(), it);
    Ok(())
}

impl Handle<Memory> for MemoryForgetBlock {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| as_seen(cx, sees, &self.block).map(drop))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ForgetBlockReply> {
        is_within_the_day(cx)?;
        let (it, span) = as_seen(cx, &asked(cx), &self.block)?;
        let (mut it, id) = (it.clone(), &self.block.timeline);
        let waiting = opens(cx, id, &mut it, [span])?;
        cx.model[Memory].timelines.insert(id.clone(), it);
        let what = Line::cleaned(&format!("{id}.{}-{}", span.first, span.last()));
        let change = ledger::chosen_for_good(cx, LedgerKind::Memory, Line::cleaned("to be summed up anew"), what);
        cx.lasts();
        let mut block = self.block;
        block.rev += 1;
        Ok(ForgetBlockReply { block, waiting, change }.into())
    }
}
fn as_seen<'a>(cx: &'a Cx<'_>, sees: &Sees, seen: &BlockRef) -> Result<(&'a Timeline, Span), Refusal> {
    let it = find_mine(cx.model, sees, &sees.curates, &seen.timeline)?;
    let span = span_of(seen, it)?;
    let rev = read_block(cx, &seen.timeline, &it.waits, span)?.rev;
    if rev == seen.rev { Ok((it, span)) } else { Err(Refusal::new(ErrorCode::Stale, format!("This block has changed since. Its revision is {rev} now."))) }
}

// ---- one look after the other

pub(in crate::memory) fn next(memory: &Memory, now: Now) -> Option<Moment> {
    let looking = memory.looking.get(&());
    let until = looking.map_or(now.mono, |looking| looking.until);
    let each = memory.timelines.iter().filter(|(_, it)| !it.looks.is_empty());
    each.map(|(id, _)| looking.and_then(|looking| looking.later.get(id)).map_or(until, |later| until.max(*later))).min()
}
pub(in crate::memory) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    if next(&cx.model[Memory], now).is_none_or(|until| until > now.mono) {
        return;
    }
    let Looking { at, mut later, .. } = cx.model[Memory].looking.get(&()).cloned().unwrap_or_default();
    later.retain(|_, until| *until > now.mono);
    let at = at.or_else(|| {
        let (id, it) = cx.model[Memory].timelines.iter().find(|(id, it)| !it.looks.is_empty() && !later.contains_key(id))?;
        Some((id.clone(), 0, it.looks.clone()))
    });
    let Some((id, from, looks)) = at else { return };
    let at = step(cx, id.clone(), from, looks).unwrap_or_else(|_| {
        // (what can't be read isn't told either, so nothing of it gets out meanwhile)
        later.insert(id, now.mono.after(LATER));
        None
    });
    cx.model[Memory].looking.insert((), Looking { until: now.mono.after(APART), at, later });
}
/// Looks at the next entries of this timeline. **All is read before the first is written,** so one that can't be read changes nothing.
fn step(cx: &mut Cx<'_>, id: TimelineId, from: u32, looks: BTreeMap<ChangeId, Look>) -> Result<At, Refusal> {
    let mut it = cx.model[Memory].is_readable()?.timelines.get(&id).cloned().ok_or_else(|| super::lost(&id))?;
    // (what is another way since is for the next time)
    let looks: BTreeMap<_, _> = looks.into_iter().filter(|(change, look)| it.looks.get(change) == Some(look)).collect();
    let takes: Vec<_> = it.takes(cx.model).filter(|(change, _)| looks.contains_key(change)).collect();
    let says = |text: &str| says_one_of(text, takes.iter().map(|(_, print)| *print));
    let to = it.length.min(from + (ENTRIES * TEXTS / TEXTS.max(takes.len() as u32)).max(1));
    let (mut writes, mut open) = (vec![], vec![]);
    for number in from..to {
        let was = read_entry(cx, &id, number)?;
        let mut entry = was.clone();
        if says(&was.text) {
            entry.gone_by.extend(takes.iter().filter(|(_, print)| says_one_of(&was.text, [*print].into_iter())).map(|(change, _)| *change));
            it.holds.extend(&entry.gone_by);
        }
        for (change, look) in &looks {
            match look {
                Look::Takes => {}
                Look::GivesBack => _ = entry.gone_by.remove(change),
                Look::Clears if entry.gone_by.contains(change) => entry.text.clear(),
                Look::Clears => {}
            }
        }
        if entry.gone_by.is_empty() != was.gone_by.is_empty() {
            open.push(Span::entry(number));
        }
        if entry != was {
            writes.push((number, entry));
        }
        // (a summary can say it, too, in words that no entry has)
        for block in Span::entry(number).above(number + 1).filter(|block| !takes.is_empty() && !it.waits.has(*block)) {
            let Block { summary, .. } = read_block(cx, &id, &it.waits, block)?;
            if summary.is_some_and(|summary| says(&summary)) {
                open.push(block);
            }
        }
    }
    if !open.is_empty() {
        opens(cx, &id, &mut it, open)?;
    }
    writes.into_iter().for_each(|(number, entry)| cx.model[Memory].entries.insert(key(&id, Span::entry(number)), entry));
    let is_over = to == it.length;
    if is_over {
        for (change, look) in &looks {
            it.looks.remove(change);
            match look {
                // (the ledger let go of it meanwhile, or never had it)
                Look::Takes if it.holds.contains(change) && !ledger::is_there(cx.model, *change) => _ = it.looks.insert(*change, Look::Clears),
                Look::Takes => {}
                Look::GivesBack | Look::Clears => _ = it.holds.remove(change),
            }
        }
    }
    cx.model[Memory].timelines.insert(id.clone(), it);
    Ok((!is_over).then_some((id, to, looks)))
}
