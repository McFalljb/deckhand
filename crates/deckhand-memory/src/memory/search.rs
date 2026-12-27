//! `memory.search`: what was said, decided, tried or fixed, by its words; and what is typed into the search of old chats, which is another thing.

use std::collections::BTreeSet;

use deckhand_files::{
    sqlite::memory::{self as db, Hit, Listing},
    transcript::Harness,
};
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::{ConversationSearch, ConversationSearchReply},
        library::{MemoryHit, MemoryKind, MemorySearch, MemorySearchReply, NoteOwner, OwnedByProject},
    },
    error::{ErrorCode, Refusal},
    id::ConversationId,
    memory::{EntryRef, MemoryRef, Turns},
    text::{HarnessId, Line, Wall},
};

use super::{
    Memory, Owner, Sees, Those, Whose,
    ask::{Ask, Before, Got, Question, asks, tells},
    asked,
    index::{self, finds, in_index},
    note::{about, called, meant, rev_of, seen, told},
    timeline,
};
use crate::{
    engine::{Cx, Handle, Outcome},
    views::See,
    workspace,
};

const HITS: u32 = 5;
const HITS_MAX: u32 = 50;
/// Of a question. What comes behind them isn't looked for, and is refused.
const WORDS_MAX: usize = 64;
/// Of the search of old chats, the newest. (As in v1.)
const TYPED_MAX: usize = 50;
/// Turns before and after the one that was found.
const AROUND: u32 = 2;

fn words(text: &str) -> Result<Vec<String>, Refusal> {
    let words: Vec<_> = text.split_whitespace().map(String::from).collect();
    if words.len() > WORDS_MAX {
        Err(Refusal::new(ErrorCode::TooLarge, format!("These are {} words, and {WORDS_MAX} can be looked for at once. Take those that matter.", words.len())))
    } else {
        Ok(words)
    }
}
/// Where a page goes on.
pub(super) fn goes_on_at(after: Option<&Line>) -> Result<usize, Refusal> {
    after.map_or(Ok(0), |after| after.as_str().parse().map_err(|_| Refusal::new(ErrorCode::BadArguments, "`after` is what the page before gave.")))
}
fn harness(name: &HarnessId) -> Result<Harness, Refusal> {
    Harness::named(name.as_str()).ok_or_else(|| {
        let all: Vec<_> = Harness::ALL.map(Harness::name).into();
        Refusal::new(ErrorCode::BadArguments, format!("There are no chats of {name}. They are of {}.", all.join(", ")))
    })
}
/// Whose alone is looked for. Whoever only sees some hears the same of every other project, there or not.
fn owner(search: &MemorySearch, cx: &Cx<'_>, sees: &Sees) -> Result<Option<Owner>, Refusal> {
    let Some(project) = search.project else { return Ok(None) };
    match meant(cx, &NoteOwner::Project(OwnedByProject { project })) {
        Ok(owner) if sees.notes.has(&owner) => Ok(Some(owner)),
        Err(why) if sees.notes == Those::All => Err(why),
        _ => Err(Refusal::new(ErrorCode::UserOnly, "You can only search your own project and those that the user linked to it.")),
    }
}
/// The names of this one's timelines.
fn timelines_of(cx: &Cx<'_>, owner: &Owner) -> Vec<String> {
    let its = |it: &timeline::Timeline| matches!(&it.owner, Whose::Of(of) if of == owner);
    cx.model[Memory].timelines.iter().filter(|(_, it)| its(it)).map(|(id, _)| id.to_string()).collect()
}
impl Question for MemorySearch {
    type Reply = MemorySearchReply;
    fn ask(&self, cx: &Cx<'_>, sees: &Sees) -> Result<Ask, Refusal> {
        let words = words(self.words.as_ref().map_or("", |words| words.as_str()))?;
        let owner = owner(self, cx, sees)?;
        let only = self.only.or(words.is_empty().then_some(MemoryKind::Chats)).map(|only| match only {
            MemoryKind::Notes => db::What::Note,
            MemoryKind::Chats => db::What::Speech,
            MemoryKind::Skills => db::What::Skill,
            MemoryKind::Timelines => db::What::Entry,
        });
        let filter = db::Filter {
            only,
            timelines: owner.as_ref().map(|owner| timelines_of(cx, owner)).unwrap_or_default(),
            owner: owner.as_ref().map(in_index),
            harness: self.harness.as_ref().map(harness).transpose()?,
            model: self.model.as_ref().map(|model| model.as_str().into()),
            since: self.since.map(|since| since.ms().div_euclid(1000)),
            errors: self.errors == Some(true),
        };
        // (one more than fits says that there is more)
        let (sees, skip, most) = (finds(cx.model, cx.now(), sees), goes_on_at(self.after.as_ref())?, most(self) + 1);
        Ok(if words.is_empty() && only == Some(db::What::Speech) { Ask::Chats { sees, filter, skip, most } } else { Ask::Search { sees, words, filter, skip, most } })
    }
    fn answer(self, cx: &mut Cx<'_>, before: Before, got: Got) -> Outcome<MemorySearchReply> {
        let (sees, see) = (&before.sees, cx.see());
        let (mut hits, nowhere): (Vec<Option<MemoryHit>>, _) = match got {
            Got::Hits(hits, nowhere) => (hits.into_iter().map(|hit| hit_of(cx, sees, hit)).collect(), nowhere),
            Got::Chats(chats) => (chats.into_iter().map(|chat| of_chat(&see, &chat, None)).collect(), vec![]),
            _ => unreachable!("a search was asked"),
        };
        let (most, skip) = (most(&self), goes_on_at(self.after.as_ref())?);
        let after = (hits.len() > most).then(|| Line::cleaned(&(skip + most).to_string()));
        hits.truncate(most);
        // **How far the index is says how many chats there are:** that is only for whoever sees them all.
        let (sees_all, looks_for_chats) = (sees.speech == Those::All && sees.sign_ins == Those::All, self.only.is_none_or(|only| only == MemoryKind::Chats) && *sees != Sees::nothing());
        let so_far = index::searched(cx.model).filter(|_| looks_for_chats).map(|so_far| if sees_all { so_far } else { "Not all chats can be searched yet.".into() });
        Ok(MemorySearchReply {
            hits: hits.into_iter().flatten().collect(),
            nowhere: Some(nowhere.iter().map(|word| Line::cleaned(&tells(word))).collect::<Vec<_>>()).filter(|all| !all.is_empty()),
            after,
            indexed: index::indexed(cx.model).filter(|_| looks_for_chats && sees_all),
            so_far: so_far.map(|it| Line::cleaned(&it)),
        }
        .into())
    }
}
fn most(search: &MemorySearch) -> usize {
    search.limit.map_or(HITS, |limit| limit.get().min(HITS_MAX)) as usize
}
/// **Each note and entry is read anew here, through its own door.** `None`: that doesn't give it.
fn hit_of(cx: &Cx<'_>, sees: &Sees, hit: Hit) -> Option<MemoryHit> {
    let see = cx.see();
    let none = |open, kind, title: &str, snippet: &str, at| MemoryHit {
        open,
        kind,
        title: Line::cleaned(&tells(title)),
        snippet: tells(snippet),
        date: at,
        owner: None,
        owner_name: None,
        harness: None,
        project: None,
        turns: None,
        failed_calls: None,
        pinned: None,
        locked: None,
    };
    let owned = |hit: MemoryHit, owner: &Owner| MemoryHit { owner: Some(told(&see, owner)), owner_name: Some(Line::cleaned(&tells(&called(&see, owner)))), project: project_of(&see, owner), ..hit };
    match (hit.what, hit.id) {
        (db::What::Speech | db::What::Call, _) => {
            let chat = hit.chat?;
            let around = Turns::new(hit.turn.saturating_sub(AROUND).max(1), (hit.turn + AROUND).min(chat.turns.max(hit.turn)));
            let found = of_chat(&see, &chat, around.filter(|_| hit.turn > 0))?;
            Some(MemoryHit { snippet: tells(&hit.excerpt), date: Wall::at(hit.at * 1000), ..found })
        }
        (db::What::Note, Some(id)) => {
            let id = id.parse().ok()?;
            let note = seen(cx.model, sees, &id)?;
            let open = MemoryRef::Note(id.clone(), Some(rev_of(note)));
            let it = none(open, MemoryKind::Notes, note.error.as_deref().unwrap_or_default(), &note.text, note.at);
            Some(MemoryHit { pinned: Some(note.pinned), locked: Some(note.locked), ..owned(it, &note.owner) })
        }
        (db::What::Entry, Some(id)) => {
            let id = id.parse().ok()?;
            let (number, entry) = timeline::entries(cx, sees, &id, hit.turn, 1).ok()?.pop().filter(|(number, _)| *number == hit.turn)?;
            let whose = &cx.model[Memory].timelines.get(&id)?.owner;
            let open = MemoryRef::Entry(EntryRef { timeline: id, number, rev: rev_of(&entry) });
            let it = none(open, MemoryKind::Timelines, "", &entry.text, entry.at);
            Some(if let Whose::Of(owner) = whose { owned(it, owner) } else { MemoryHit { owner_name: Some(Line::cleaned("Atlas")), ..it } })
        }
        (db::What::Skill, Some(id)) => {
            let owner = of_index(hit.owner.as_ref()?)?;
            Some(owned(none(MemoryRef::Skill(id.parse().ok()?), MemoryKind::Skills, hit.title.as_deref().unwrap_or_default(), &hit.excerpt, Wall::at(hit.at * 1000)), &owner))
        }
        (_, None) => None,
    }
}
fn of_chat(see: &See<'_>, chat: &Listing, turns: Option<Turns>) -> Option<MemoryHit> {
    // (one that has a name that nobody can say can't be opened)
    let open = MemoryRef::Chat(ConversationId::named(&chat.conversation).ok()?, turns);
    let owner = chat.owner.as_ref().and_then(of_index).unwrap_or(Owner::Unknown);
    Some(MemoryHit {
        open,
        kind: MemoryKind::Chats,
        title: Line::cleaned(&tells(chat.title.as_deref().unwrap_or_default())),
        snippet: String::new(),
        date: Wall::at(chat.ended * 1000),
        owner: Some(told(see, &owner)),
        owner_name: Some(Line::cleaned(&tells(&called(see, &owner)))),
        harness: HarnessId::new(chat.sign_in.harness.name()).ok(),
        project: project_of(see, &owner),
        turns: Some(chat.turns).filter(|turns| *turns > 0),
        failed_calls: chat.work.as_ref().and_then(|work| work.failed_calls).map(|n| n.try_into().unwrap_or(u32::MAX)),
        pinned: None,
        locked: None,
    })
}
fn project_of(see: &See<'_>, owner: &Owner) -> Option<deckhand_protocol::id::ProjectId> {
    if let Owner::Project(at) = owner { workspace::project_at(see.model, at) } else { None }
}
/// `None`: it is in a folder that nobody can name.
pub(super) fn of_index(owner: &db::Owner) -> Option<Owner> {
    Some(match owner {
        db::Owner::Everyone => Owner::Everyone,
        db::Owner::Folder(at) => Owner::Folder(index::place(at).ok()?),
        db::Owner::Project(at) => Owner::Project(index::place(at).ok()?),
        db::Owner::Unknown => Owner::Unknown,
    })
}
impl Handle<Memory> for MemorySearch {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| self.ask(cx, sees).map(drop))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<MemorySearchReply> {
        asks(cx, self)
    }
}

// ---- the search of old chats

/// **It isn't a search of memory:** all of the words have to be there, in what was said, and it knows no project but the folder itself that the
/// chats were begun in. Whoever types hears only which they are.
impl Question for ConversationSearch {
    type Reply = ConversationSearchReply;
    fn ask(&self, cx: &Cx<'_>, sees: &Sees) -> Result<Ask, Refusal> {
        let words = words(self.query.as_str())?;
        if words.is_empty() || self.serial.get() == 0 {
            return Err(Refusal::new(ErrorCode::BadArguments, "Say what to look for, and count each search from 1 on."));
        }
        let folder = match self.project {
            Some(project) => Some(workspace::is_listed(cx.model, project).and_then(|()| workspace::folder_of(cx.model, project))?),
            None => workspace::chats(cx.model),
        };
        let folder = folder.cloned().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "There is no folder for chats yet."))?;
        Ok(Ask::Typed { sees: finds(cx.model, cx.now(), sees), folder: folder.into(), words, most: TYPED_MAX })
    }
    fn answer(self, _: &mut Cx<'_>, _: Before, got: Got) -> Outcome<ConversationSearchReply> {
        let Got::Chats(chats) = got else { unreachable!("chats were asked for") };
        // (two accounts can have one of the same name)
        let mut had = BTreeSet::new();
        let hits = chats.iter().filter_map(|chat| ConversationId::named(&chat.conversation).ok()).filter(|id| had.insert(id.clone())).collect();
        Ok(ConversationSearchReply { serial: self.serial, hits }.into())
    }
}
impl Handle<Memory> for ConversationSearch {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        self.ask(cx, &asked(cx))?;
        Ok(Target::ITSELF)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ConversationSearchReply> {
        asks(cx, self)
    }
}
