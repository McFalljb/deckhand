//! **The one way in which anything is asked of the index:** what somebody sees is worked out, the index follows the store, and it is asked with
//! that. Then what they see is worked out once more. If that is less by now, or a note or an entry isn't what it was, all that came is thrown
//! away and asked anew, once. After that it is refused, and nothing says what there was.
//!
//! The notes and entries that the index has are copies of the store's rows. So nobody tells it of them as they change: whoever asks says what
//! there is ([`Stands`]), and brings what it lacks. The first question after a rebuild, or with an older copy of the store, brings all of it.

use std::{
    collections::{BTreeMap, BTreeSet},
    fmt::Debug,
    sync::Arc,
    time::Duration,
};

use deckhand_engine::limits::FAR_READS_MAX;
use deckhand_files::{
    secrets::hidden_with_addresses,
    sqlite::{
        memory::{self as db, Index, Lacks},
        query::{Answer, QueryError, QueryLimits},
    },
};
use deckhand_protocol::{
    command::Wire,
    error::{ErrorCode, Refusal},
    id::{ChangeId, TimelineId},
};

use super::{
    Memory, Sees, asked,
    forget::{Print, says_one_of},
    index::{self, Failed, in_index},
    note::rev_of,
    sql::BLOCKS_MAX,
    timeline,
};
use crate::{
    engine::{
        Cx, Outcome, Step,
        io::{Effect, Outside, Pool, Work},
        on,
    },
    model::Model,
};

/// So many entries are read from the store at a time, for an index that lacks them.
pub(super) const ENTRIES: u32 = if cfg!(test) { 8 } else { FAR_READS_MAX as u32 };

/// **All that is told of memory goes through here:** no key and no mail address is told, wherever it stands. (That it is
/// data and no order, whoever shows it says: `WRITTEN_BY` of the protocol.)
pub(super) fn tells(text: &str) -> String {
    hidden_with_addresses(text).into_owned()
}

/// A command that the index answers.
pub(super) trait Question: Debug + Clone + PartialEq + 'static {
    type Reply: Wire;
    fn ask(&self, cx: &Cx<'_>, sees: &Sees) -> Result<Ask, Refusal>;
    /// All that came is still so, in this very unit.
    fn answer(self, cx: &mut Cx<'_>, before: Before, got: Got) -> Outcome<Self::Reply>;
}

/// What there is of the core's own rows, and what of the user's settings says what is found.
#[derive(Debug, PartialEq)]
pub(super) struct Stands {
    /// Which store it is: in another one the same number is another change.
    of: String,
    notes: BTreeMap<String, String>,
    timelines: BTreeMap<String, db::Timeline>,
    revisions: BTreeMap<TimelineId, u64>,
    days: u32,
}
impl Stands {
    fn now(model: &Model) -> Result<Self, Refusal> {
        let memory = model[Memory].is_readable()?;
        let notes = memory.notes.iter().map(|(id, note)| (id.to_string(), note.version.to_string())).collect();
        let timelines = memory.timelines.iter().map(|(id, it)| (id.to_string(), db::Timeline { length: it.length, gone_by: it.gone_by(model, id).map(|change| change.to_string()).collect() }));
        let revisions = memory.timelines.iter().map(|(id, it)| (id.clone(), it.revisions)).collect();
        Ok(Self { revisions, of: model.engine.epoch().to_string(), notes, timelines: timelines.collect(), days: memory.days() })
    }
    /// Whether all that was so is so still. There can be more by now.
    fn is_still(&self, now: &Self) -> bool {
        let is_as_long = now.days == self.days || now.days == 0 || self.days != 0 && now.days > self.days;
        let is_there = |(id, it): (&String, &db::Timeline)| now.timelines.get(id).is_some_and(|now| now.length >= it.length && now.gone_by.is_subset(&it.gone_by));
        self.of == now.of
            && is_as_long
            && self.revisions.iter().all(|(id, rev)| now.revisions.get(id) == Some(rev))
            && self.notes.iter().all(|(id, version)| now.notes.get(id) == Some(version))
            && self.timelines.iter().all(is_there)
    }
}
/// What was so as somebody asked.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Before {
    pub sees: Sees,
    stands: Arc<Stands>,
    /// It was asked before, and what came then was no longer so.
    is_again: bool,
}
impl Before {
    fn now(cx: &Cx<'_>, is_again: bool) -> Result<Self, Refusal> {
        Ok(Self { sees: asked(cx), stands: Arc::new(Stands::now(cx.model)?), is_again })
    }
    /// Takes today's rows under the same `sees`, for a follow-up step that read live rows.
    pub fn at(self, model: &Model) -> Result<Self, Refusal> {
        Ok(Self { stands: Arc::new(Stands::now(model)?), ..self })
    }
    /// Whether what was found then may still be told.
    pub fn holds(&self, cx: &Cx<'_>) -> Result<bool, Refusal> {
        Ok(asked(cx).covers(&self.sees) && self.stands.is_still(&Stands::now(cx.model)?))
    }
    /// It may not.
    pub fn again<Q: Question>(&self, cx: &mut Cx<'_>, question: Q) -> Outcome<Q::Reply> {
        if self.is_again { Err(Refusal::new(ErrorCode::Busy, "Something in memory changed twice while this was looked for. Ask again.")) } else { waits(cx, question, true, Brings::default()) }
    }
}

pub(super) fn asks<Q: Question>(cx: &mut Cx<'_>, question: Q) -> Outcome<Q::Reply> {
    waits(cx, question, false, Brings::default())
}
fn waits<Q: Question>(cx: &mut Cx<'_>, question: Q, is_again: bool, brings: Brings) -> Outcome<Q::Reply> {
    let before = Before::now(cx, is_again)?;
    let mut ask = question.ask(cx, &before.sees)?;
    // Reading entries can take this unit's whole budget. In that case the worker asks back for summaries.
    if let Ask::Sql { blocks, .. } = &mut ask
        && brings.entries.is_empty()
    {
        blocks.1 = timeline::summaries(cx, &before.sees, &mut blocks.0, BLOCKS_MAX)?;
    }
    cx.wait(on::work(Asks { stands: before.stands.clone(), brings, ask }), Waits { question, before })
}
#[derive(Debug, Clone, PartialEq)]
struct Waits<Q> {
    question: Q,
    before: Before,
}
impl<Q: Question> Step for Waits<Q> {
    type Came = Came;
    type Reply = Q::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Came, Refusal>) -> Outcome<Q::Reply> {
        let Self { question, before } = self;
        if !before.holds(cx)? {
            return before.again(cx, question);
        }
        match came? {
            Came::Lacks(lacks) => {
                let brings = Brings::of(cx, lacks)?;
                waits(cx, question, before.is_again, brings)
            }
            Came::WasBroken => {
                index::is_empty_now(cx);
                before.again(cx, question)
            }
            Came::Blocks(mut ask) => {
                let Ask::Sql { blocks, .. } = &mut *ask else { unreachable!("only SQL reads blocks") };
                // The order is newest first. Don't resume at an offset if entries were appended in the meantime.
                if !blocks.0.is_empty() && before.stands.timelines != Stands::now(cx.model)?.timelines {
                    return before.again(cx, question);
                }
                blocks.1 = timeline::summaries(cx, &before.sees, &mut blocks.0, BLOCKS_MAX)?;
                cx.wait(on::work(Asks { stands: before.stands.clone(), brings: Brings::default(), ask: *ask }), Self { question, before })
            }
            Came::Got(got) => question.answer(cx, before, got),
        }
    }
}

/// Each with its number, its time in seconds and its text.
type Entries = Vec<(u32, i64, String)>;
/// What the index lacks of the core's rows.
#[derive(Debug, Default, PartialEq)]
struct Brings {
    notes: Vec<db::Own>,
    /// Of these timelines what says one of these, and these entries.
    goes: Vec<Goes>,
    /// Of a timeline, those from one entry up to another.
    entries: Vec<(String, (u32, u32), Entries)>,
}
#[derive(Debug, PartialEq)]
struct Goes {
    id: String,
    changes: BTreeSet<String>,
    prints: Vec<Print>,
    numbers: BTreeSet<u32>,
}
impl Brings {
    fn of(cx: &Cx<'_>, lacks: Lacks) -> Result<Self, Refusal> {
        let memory = &cx.model[Memory];
        let note = |id: &String| {
            let note = memory.notes.get(&id.parse().ok()?)?;
            let facts = db::NoteFacts { revision: rev_of(note).0, is_pinned: note.pinned, is_locked: note.locked };
            let title = note.error.clone().unwrap_or_default();
            Some(db::Own { id: id.clone(), version: note.version.to_string(), owner: in_index(&note.owner), title, text: note.text.clone(), at: note.at.ms() / 1000, note: Some(facts) })
        };
        let goes = |(id, changes): (String, BTreeSet<String>)| {
            let applied: Vec<ChangeId> = changes.iter().map(|change| change.parse().expect("a change of ours")).collect();
            let (prints, numbers) = timeline::forget::gone(cx.model, &id.parse().expect("a timeline of ours"), &applied);
            Goes { id, changes, prints, numbers }
        };
        let mut room = ENTRIES;
        let mut entries = vec![];
        for (id, from) in &lacks.entries {
            let of = id.parse::<TimelineId>().ok();
            if let Some((of, it)) = of.and_then(|of| Some((memory.timelines.get(&of)?, of))).map(|(it, of)| (of, it)).filter(|_| room > 0) {
                let upto = it.length.min(from + room);
                room -= upto - from;
                let read = timeline::entries(cx, &Sees::everything(), &of, *from, upto - from)?;
                entries.push((id.clone(), (*from, upto), read.into_iter().map(|(number, entry)| (number, entry.at.ms() / 1000, entry.text)).collect()));
            }
        }
        Ok(Self { notes: lacks.notes.iter().filter_map(note).collect(), goes: lacks.gone_by.into_iter().map(goes).collect(), entries })
    }
}

// ---- a worker's part

#[derive(Debug, PartialEq)]
struct Asks {
    stands: Arc<Stands>,
    brings: Brings,
    ask: Ask,
}
#[derive(Debug, PartialEq)]
pub(super) enum Ask {
    /// The best of these words, or without any the newest.
    Search {
        sees: db::Sees,
        words: Vec<String>,
        filter: db::Filter,
        skip: usize,
        most: usize,
    },
    Chats {
        sees: db::Sees,
        filter: db::Filter,
        skip: usize,
        most: usize,
    },
    /// Those begun in this folder in which all of these words were said.
    Typed {
        sees: db::Sees,
        folder: String,
        words: Vec<String>,
        most: usize,
    },
    Chat {
        sees: db::Sees,
        conversation: String,
    },
    Skill {
        sees: db::Sees,
        id: String,
    },
    Entries {
        sees: db::Sees,
    },
    Tables,
    /// `blocks`: also whether there are more.
    Sql {
        sees: db::Sees,
        query: String,
        only: Option<String>,
        most: db::Most,
        blocks: (Vec<db::Block>, bool),
        limits: QueryLimits,
    },
}
pub(super) enum Got {
    /// And the words that are nowhere.
    Hits(Vec<db::Hit>, Vec<String>),
    Chats(Vec<db::Listing>),
    Chat(Option<Box<(db::Listing, db::File)>>),
    Skill(Option<(String, String, i64)>),
    Entries(Vec<(String, u32, i64, String)>),
    Tables(BTreeMap<String, Vec<String>>),
    /// And whether there was more than was looked at.
    Rows(Result<Answer, Refusal>, bool),
}
enum Came {
    Lacks(Lacks),
    /// The index is up to date. Read the next batch of summaries in a fresh unit.
    Blocks(Box<Ask>),
    /// The index was damaged. There is a new one, with nothing in it.
    WasBroken,
    Got(Got),
}
impl Work for Asks {
    type Made = Came;
    const POOL: Pool = Pool::Index;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Came, Refusal> {
        let index = outside.index()?;
        self.asks(index).or_else(|why| match why {
            Failed::Broken => {
                index.begin_again().map(|()| Came::WasBroken).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("The memory's index is damaged, and can't be made anew: {why}.")))
            }
            Failed::Refused(why) => Err(why),
        })
    }
}
impl Asks {
    fn asks(self, index: &mut Index) -> Result<Came, Failed> {
        let Self { stands, brings, ask } = self;
        let texts = |words: &[String]| words.iter().map(String::as_str).collect::<Vec<_>>().join("\n");
        if matches!(ask, Ask::Search { .. } | Ask::Entries { .. } | Ask::Sql { .. }) {
            let now = |id: &String| stands.timelines.get(id).cloned().unwrap_or_default();
            index.takes_own(&stands.of, &brings.notes)?;
            // (first what goes: what comes is as it is after that)
            for Goes { id, changes, prints, numbers } in &brings.goes {
                index.entries_go(&stands.of, id, changes, |number, text| numbers.contains(&number) || says_one_of(text, prints.iter().copied()))?;
            }
            for (id, upto, entries) in &brings.entries {
                index.takes_entries(&stands.of, id, &now(id), entries, *upto)?;
            }
            let lacks = index.follows(&stands.of, &stands.notes, &stands.timelines)?;
            if lacks != Lacks::default() {
                return Ok(Came::Lacks(lacks));
            }
        }
        Ok(Came::Got(match ask {
            Ask::Search { sees, words, filter, skip, most } => {
                let all = texts(&words);
                let words: Vec<_> = all.lines().collect();
                let hits = if words.is_empty() { index.newest(&sees, &filter, skip, most)? } else { index.search(&sees, &words, &filter, skip, most)? };
                Got::Hits(hits, index.nowhere(&sees, &words)?)
            }
            Ask::Chats { sees, filter, skip, most } => Got::Chats(index.chats(&sees, &filter, skip, most)?),
            Ask::Typed { sees, folder, words, most } => Got::Chats(index.typed(&sees, &folder, &texts(&words).lines().collect::<Vec<_>>(), most)?),
            Ask::Chat { sees, conversation } => Got::Chat(index.chat(&sees, &conversation)?.map(Box::new)),
            Ask::Skill { sees, id } => Got::Skill(index.skill(&sees, &id)?),
            Ask::Entries { sees } => Got::Entries(index.entries(&sees)?),
            Ask::Tables => Got::Tables(index.tables()?),
            Ask::Sql { ref blocks, .. } if blocks.1 && blocks.0.len() < BLOCKS_MAX => return Ok(Came::Blocks(Box::new(ask))),
            Ask::Sql { sees, query, only, most, blocks, limits } => {
                let (mut copy, is_cut) = index.snapshot(&sees, only.as_deref(), most, &blocks.0, limits)?;
                Got::Rows(copy.query(&query, || false).map_err(|why| refused(&why)), is_cut || blocks.1)
            }
        }))
    }
}
/// (All that an error can speak of is in the copy, and so theirs to see.)
fn refused(why: &QueryError) -> Refusal {
    let code = match why {
        QueryError::TooMuch => ErrorCode::TooLarge,
        QueryError::Stopped => ErrorCode::Cancelled,
        QueryError::NotAllowed(_) | QueryError::Sql(_) => ErrorCode::BadArguments,
    };
    Refusal::new(code, tells(&format!("Nothing was looked up: {why}.")))
}
