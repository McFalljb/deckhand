//! Timelines: what happened in each project, and with Atlas, entry by entry, with older things summed up. Entries are only added. Each two, four,
//! eight … of them are a block that somebody sums up in one line: [`tree`] has the numbers.
//!
//! **Only what a timeline is stands in memory:** ten years of a project are 146,000 entries and as many blocks, and a start would read them all. Those
//! are rows that stay in the store, and are read by their numbers in the very unit that needs them. So there is nothing between reading and
//! deciding, and no worker.
//!
//! **What was forgotten is told by no route from that unit on:** `forget`.
//!
//! **What others use:** [`timelines`], [`entries`], [`block`] and [`cover`], each for what somebody sees, and [`brings`] for whoever brings one in. What a
//! search has found it reads anew here before it shows it.

pub(super) mod forget;
mod say;
pub(super) mod tree;

use std::collections::{BTreeMap, BTreeSet};

use deckhand_files::sqlite::memory as db;
use deckhand_protocol::{
    command::library::{LineKind, NapTask, TimelineLine},
    error::{ErrorCode, Refusal},
    id::{ChangeId, TimelineId},
    memory::{BlockRef, EntryRef},
    text::Wall,
};
use serde::{Deserialize, Serialize};

use super::{
    Memory, Sees, Those, Whose,
    ask::tells,
    forget::Print,
    note::{Author, From, rev_of},
};
use crate::{engine::Cx, limits::ENTRIES_MAX, model::Model};
use forget::Look;
pub use say::{Cover, cover};
pub use tree::Span;
use tree::Waits;

/// A timeline without what is in it, as it is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Timeline {
    pub owner: Whose,
    /// So many entries, numbered from 0.
    pub length: u32,
    /// So many of them were brought in as they were.
    #[serde(default)]
    brought: u32,
    /// So many of the others are agents'.
    #[serde(default)]
    agents: u32,
    /// When the last entry came, in the store's own order. Of two that are one project's the newer one goes on, whatever is forgotten in the other.
    pub last: ChangeId,
    #[serde(default)]
    pub(super) waits: Waits,
    /// Increases whenever summaries are invalidated, even if they are replaced before a reader returns.
    #[serde(default)]
    pub(super) revisions: u64,
    /// Changes by which the texts of some entries are gone, that can still come back.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    holds: BTreeSet<ChangeId>,
    /// What all entries still have to be looked through for.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    looks: BTreeMap<ChangeId, Look>,
}
/// An entry, as it is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub at: Wall,
    pub by: Author,
    /// The name the writer used, even when no local agent has that name.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub actor: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub chat: Option<From>,
    /// On one line, and `scan` has let it in.
    pub text: String,
    /// So many entries of agents there were with it, without those that were brought in: so the one that many back is found in few reads.
    #[serde(default)]
    agents: u32,
    /// It was forgotten by these changes, and nobody is told its text as long as there is one.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(super) gone_by: BTreeSet<ChangeId>,
}
/// A block, as it is stored. One without a row waits, and nobody has ever summed it up.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Block {
    /// How often its line was taken away, or would have been.
    pub rev: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
}
impl Entry {
    pub fn new(at: Wall, by: Author, chat: Option<From>, text: String) -> Self {
        Self { at, by, actor: None, chat, text, agents: 0, gone_by: BTreeSet::new() }
    }
}

/// Storage key for an entry (`width == 1`) or summary block (`width > 1`) in the far tables.
pub fn key(id: &TimelineId, it: Span) -> String {
    if it.width == 1 { format!("{id}.{:010}", it.first) } else { format!("{id}.{:010}.{}", it.first, it.width) }
}
fn lost(it: impl std::fmt::Display) -> Refusal {
    Refusal::new(ErrorCode::NoAccess, format!("Deckhand's store has lost {it}, so nothing was done."))
}
fn read_entry(cx: &Cx<'_>, id: &TimelineId, number: u32) -> Result<Entry, Refusal> {
    cx.read(&cx.model[Memory].entries, &key(id, Span::entry(number)))?.ok_or_else(|| lost(format!("entry {number} of {id}")))
}
fn read_block(cx: &Cx<'_>, id: &TimelineId, waits: &Waits, it: Span) -> Result<Block, Refusal> {
    let block: Block = cx.read(&cx.model[Memory].blocks, &key(id, it))?.unwrap_or_default();
    if waits.has(it) == block.summary.is_none() { Ok(block) } else { Err(lost(format!("the summary of {}-{} of {id}", it.first, it.last()))) }
}
/// These blocks and all above them are summed up anew: none keeps its summary, and none that is on its way is taken. Says how many. **All are read
/// before the first is written:** a look goes on after one that can't be read, and then nothing here may have changed.
fn opens(cx: &mut Cx<'_>, id: &TimelineId, it: &mut Timeline, spans: impl IntoIterator<Item = Span>) -> Result<u32, Refusal> {
    let all: BTreeSet<_> = spans.into_iter().flat_map(|span| [span].into_iter().filter(|it| it.width > 1).chain(span.above(it.length))).collect();
    let revs = all.iter().map(|span| Ok(read_block(cx, id, &it.waits, *span)?.rev)).collect::<Result<Vec<_>, Refusal>>()?;
    for (span, rev) in all.iter().zip(revs) {
        cx.model[Memory].blocks.insert(key(id, *span), Block { rev: rev + 1, summary: None });
        it.waits.add(*span);
    }
    it.revisions += all.len() as u64;
    Ok(all.len() as u32)
}

/// One that somebody has open, in one unit.
struct Open<'a, 'c> {
    cx: &'a Cx<'c>,
    id: &'a TimelineId,
    it: &'a Timeline,
    /// What is still looked for in it: until that is over, each text is compared before it is told, and no summary is.
    gone: Vec<Print>,
}
impl<'a, 'c> Open<'a, 'c> {
    fn new(cx: &'a Cx<'c>, id: &'a TimelineId, it: &'a Timeline) -> Self {
        Self { cx, id, it, gone: it.takes(cx.model).map(|(_, print)| print).collect() }
    }
    fn is_hidden(&self, entry: &Entry) -> bool {
        !entry.gone_by.is_empty() || super::forget::says_one_of(&entry.text, self.gone.iter().copied())
    }
    fn entry_name(&self, number: u32, entry: &Entry) -> EntryRef {
        EntryRef { timeline: self.id.clone(), number, rev: rev_of(entry) }
    }
    fn name(&self, it: Span, rev: u32) -> BlockRef {
        BlockRef::new(self.id.clone(), it.first, it.width, rev).expect("it is a block")
    }
    fn line(&self, it: Span) -> Result<TimelineLine, Refusal> {
        if it.width == 1 {
            let entry = read_entry(self.cx, self.id, it.first)?;
            let (kind, text) = if self.is_hidden(&entry) { (LineKind::Forgotten, String::new()) } else { (LineKind::Entry, tells(&entry.text)) };
            return Ok(TimelineLine { kind, text, entry: Some(self.entry_name(it.first, &entry)), block: None, at: Some(entry.at) });
        }
        let Block { rev, summary } = read_block(self.cx, self.id, &self.it.waits, it)?;
        let (kind, text) = match summary.filter(|_| self.gone.is_empty()) {
            Some(summary) => (LineKind::Summary, tells(&summary)),
            None => {
                let end = |number| self.line(Span::entry(number)).map(|line| if line.kind == LineKind::Forgotten { "(forgotten)".into() } else { line.text });
                (LineKind::Preview, format!("{} … {}", end(it.first)?, end(it.last())?))
            }
        };
        Ok(TimelineLine { kind, text, entry: None, block: Some(self.name(it, rev)), at: None })
    }
    fn halves(&self, it: Span) -> Result<Vec<TimelineLine>, Refusal> {
        it.halves().into_iter().map(|half| self.line(half)).collect()
    }
    /// What is summed up next, by its name. Nothing while an entry can still go or come back: whoever sums it up would do that twice.
    fn next(&self) -> Result<Option<(Span, BlockRef)>, Refusal> {
        let Some(it) = self.it.waits.first().filter(|_| !self.it.is_changing()) else { return Ok(None) };
        Ok(Some((it, self.name(it, read_block(self.cx, self.id, &self.it.waits, it)?.rev))))
    }
    /// The same with its halves, for whoever may do it.
    fn task(&self, sees: &Sees) -> Result<Option<NapTask>, Refusal> {
        let Some((it, block)) = self.next()?.filter(|_| sees.naps.has(&self.it.owner)) else { return Ok(None) };
        Ok(Some(NapTask { block, halves: self.halves(it)? }))
    }
}
impl Timeline {
    fn new(cx: &mut Cx<'_>, owner: Whose) -> Self {
        Self { owner, length: 0, brought: 0, agents: 0, last: cx.new_id(), waits: Waits::default(), revisions: 0, holds: BTreeSet::new(), looks: BTreeMap::new() }
    }
}

// ---- what others use

/// All that somebody sees.
pub fn timelines<'a>(model: &'a Model, sees: &'a Sees) -> Result<impl Iterator<Item = (&'a TimelineId, &'a Timeline)>, Refusal> {
    Ok(model[Memory].is_readable()?.timelines.iter().filter(|(_, it)| sees.timelines.has(&it.owner)))
}
/// One of them, by its name.
fn find<'a>(model: &'a Model, sees: &Sees, id: &TimelineId) -> Result<&'a Timeline, Refusal> {
    match model[Memory].is_readable()?.timelines.find(id) {
        Some(Ok(it)) if sees.timelines.has(&it.owner) => Ok(it),
        Some(Err(_)) if sees.timelines == Those::All => Err(Refusal::new(ErrorCode::CoreOutdated, format!("A newer Deckhand wrote {id}, and this one can't read it. It stays as it is."))),
        _ => Err(Refusal::new(ErrorCode::NotFound, format!("There is no {id}."))),
    }
}
/// The same to change it. `mine`: those of what somebody `sees` in which they may do this.
fn find_mine<'a>(model: &'a Model, sees: &Sees, mine: &Those<Whose>, id: &TimelineId) -> Result<&'a Timeline, Refusal> {
    let it = find(model, sees, id)?;
    if mine.has(&it.owner) { Ok(it) } else { Err(Refusal::new(ErrorCode::UserOnly, "This timeline isn't your project's, so you can only read it.")) }
}
/// Its entries from this one on, so many at most, without those that were forgotten.
pub fn entries(cx: &Cx<'_>, sees: &Sees, of: &TimelineId, from: u32, most: u32) -> Result<Vec<(u32, Entry)>, Refusal> {
    let open = Open::new(cx, of, find(cx.model, sees, of)?);
    let all = (from..open.it.length).take(most as usize).map(|number| Ok((number, read_entry(cx, of, number)?)));
    Ok(all.collect::<Result<Vec<_>, Refusal>>()?.into_iter().filter(|(_, entry)| !open.is_hidden(entry)).collect())
}
/// The blocks that somebody sees, so many at most and the newest of each timeline first, each with its summary if that is told. And whether
/// there are more.
pub(super) fn summaries(cx: &Cx<'_>, sees: &Sees, all: &mut Vec<db::Block>, most: usize) -> Result<bool, Refusal> {
    let mut skip = all.len();
    let upto = most.min(skip + super::ask::ENTRIES as usize);
    for (id, it) in timelines(cx.model, sees)? {
        let open = Open::new(cx, id, it);
        for span in (0..it.length).rev().flat_map(|number| Span::entry(number).above(number + 1)) {
            if skip > 0 {
                skip -= 1;
                continue;
            }
            if all.len() == upto {
                return Ok(true);
            }
            let summary = read_block(cx, id, &it.waits, span)?.summary.filter(|_| open.gone.is_empty());
            all.push(db::Block { timeline: id.to_string(), first: span.first, last: span.last(), summary: summary.as_deref().map(tells) });
        }
    }
    Ok(false)
}
/// The halves of a block as they are now, whichever revision is named.
pub fn block(cx: &Cx<'_>, sees: &Sees, of: &BlockRef) -> Result<Vec<TimelineLine>, Refusal> {
    let it = find(cx.model, sees, &of.timeline)?;
    Open::new(cx, &of.timeline, it).halves(span_of(of, it)?)
}
fn span_of(of: &BlockRef, it: &Timeline) -> Result<Span, Refusal> {
    let span = Span { width: of.width(), first: of.first() };
    if span.is_in(it.length) { Ok(span) } else { Err(Refusal::new(ErrorCode::NotFound, format!("There is no block {of}: the timeline has {} entries.", it.length))) }
}
/// Brings a timeline in as it was elsewhere, with every block that it has: its revision, and its summary if it has one. **Refused if it isn't
/// whole.** All that was forgotten there came first, and no summary is told before all entries are looked through for that. `false`: there is one
/// with this id.
pub fn brings(cx: &mut Cx<'_>, id: &TimelineId, owner: Whose, all: Vec<Entry>, blocks: BTreeMap<Span, Block>) -> Result<bool, Refusal> {
    if cx.model[Memory].is_readable()?.timelines.find(id).is_some() {
        return Ok(false);
    }
    let length = u32::try_from(all.len()).ok().filter(|length| *length <= ENTRIES_MAX).ok_or_else(is_full)?;
    let mut it = Timeline { length, brought: length, ..Timeline::new(cx, owner) };
    let there: BTreeSet<_> = (0..length).flat_map(|number| Span::entry(number).above(number + 1)).collect();
    let waits = |span: &Span| blocks.get(span).is_some_and(|block| block.summary.is_none());
    if !blocks.keys().eq(&there) || blocks.iter().any(|(span, block)| block.summary.is_some() && span.halves().iter().any(waits)) {
        return Err(Refusal::new(ErrorCode::BadArguments, "This timeline isn't whole: a block is missing or too many, or has a summary although a half of it waits for one."));
    }
    blocks.keys().filter(|span| waits(span)).for_each(|span| it.waits.add(*span));
    let memory = &mut cx.model[Memory];
    all.into_iter().zip(0..).for_each(|(entry, number)| memory.entries.insert(key(id, Span::entry(number)), entry));
    blocks.into_iter().for_each(|(span, block)| memory.blocks.insert(key(id, span), block));
    it.looks_for_all(&memory.forgotten);
    memory.timelines.insert(id.clone(), it);
    Ok(true)
}
fn is_full() -> Refusal {
    Refusal::new(ErrorCode::NoRoom, format!("A timeline can have {ENTRIES_MAX} entries, and this one has them. Save what matters as a note."))
}

pub(super) fn check(model: &Model) {
    for (id, it) in model[Memory].timelines.iter() {
        it.waits.check(it.length);
        assert!(it.length <= ENTRIES_MAX && it.brought <= it.length && it.agents <= it.length - it.brought, "{id} has {} entries", it.length);
    }
}
