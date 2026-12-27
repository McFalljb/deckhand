//! `memory.open`: a note, a skill, an entry of a timeline or a part of a chat, a page at a time. **A chat is read from its own file,** so it is all
//! there whatever the index still has of it, once the index has said that they may see it.

use std::time::Duration;

use deckhand_files::{sqlite::memory as db, transcript::Said};
use deckhand_protocol::{
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::library::{MemoryOpen, MemoryOpenReply, NoteRow, Speaker, TurnRow},
    error::{ErrorCode, Refusal},
    id::{ConversationId, NoteId, SkillId},
    memory::{EntryRef, MemoryRef, Turns},
    text::{Line, Text, Wall},
};

use super::{
    Memory, Sees, Those,
    ask::{Ask, Before, Got, Question, asks, tells},
    asked,
    index::{chat::pieces, finds},
    note::{Author, Source, about, called, rev_of, seen, told},
    search::goes_on_at,
    timeline,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{Effect, Outside, Pool, Work},
        on,
    },
    limits::PAGE_BYTES_MAX,
};

/// Of the first line of a turn, in an outline.
const FIRST_LINE: usize = 200;

/// Without a chat's turns and what a note has.
fn opened(what: MemoryRef, title: &str, text: String, date: Wall) -> MemoryOpenReply {
    MemoryOpenReply { what, title: Line::cleaned(&tells(title)), text, date, note: None, after: None, turns: None }
}
fn no(what: &MemoryRef) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no {what} that you can see, or not any more."))
}
fn a_note(cx: &Cx<'_>, sees: &Sees, id: &NoteId) -> Option<MemoryOpenReply> {
    let Some(note) = seen(cx.model, sees, id) else {
        if sees.nobodys
            && sees.notes == Those::All
            && let Some(archived) = cx.model[Memory].history.get(id)
        {
            return Some(opened(MemoryRef::Note(id.clone(), Some(rev_of(archived))), "", tells(&archived.text), archived.at));
        }
        return None;
    };
    let see = cx.see();
    let Author { source, agent, .. } = &note.by;
    let author = match (source, agent) {
        (Source::User, _) => Caller::UserHere {},
        (_, None) => Caller::Core {},
        (Source::Agent, Some(agent)) => Caller::Agent { agent: *agent, role: AgentRole::TabAgent },
        (Source::Atlas, Some(agent)) => Caller::Agent { agent: *agent, role: AgentRole::Atlas },
        (Source::Job, Some(agent)) => Caller::Agent { agent: *agent, role: AgentRole::Job },
    };
    let chats: Vec<_> = note.chats_for(sees).cloned().collect();
    let text = tells(&note.text);
    let row = NoteRow {
        note: note.name(id),
        text: Text::new(text.as_str()).ok()?,
        date: note.at,
        owner: told(&see, &note.owner),
        author,
        pinned: note.pinned,
        locked: note.locked,
        owner_name: Some(Line::cleaned(&tells(&called(&see, &note.owner)))),
        chats: Some(chats).filter(|all| !all.is_empty()),
        error: note.error.as_ref().and_then(|error| Text::new(tells(error)).ok()),
    };
    Some(MemoryOpenReply { note: Some(row), ..opened(MemoryRef::Note(id.clone(), Some(rev_of(note))), "", text, note.at) })
}
fn an_entry(cx: &Cx<'_>, sees: &Sees, of: &EntryRef) -> Option<MemoryOpenReply> {
    let (number, entry) = timeline::entries(cx, sees, &of.timeline, of.number, 1).ok()?.pop().filter(|(number, _)| *number == of.number)?;
    Some(opened(MemoryRef::Entry(EntryRef { timeline: of.timeline.clone(), number, rev: rev_of(&entry) }), "", tells(&entry.text), entry.at))
}
/// What the store has at once. `None`: the index has to be asked.
fn at_once(open: &MemoryOpen, cx: &Cx<'_>, sees: &Sees) -> Result<Option<MemoryOpenReply>, Refusal> {
    cx.model[Memory].is_readable()?;
    goes_on_at(open.after.as_ref())?;
    match &open.what {
        MemoryRef::Note(id, _) => a_note(cx, sees, id).map(Some).ok_or_else(|| no(&MemoryRef::Note(id.clone(), None))),
        MemoryRef::Entry(of) => an_entry(cx, sees, of).map(Some).ok_or_else(|| no(&open.what)),
        MemoryRef::Skill(_) | MemoryRef::Chat(..) => Ok(None),
    }
}
impl Handle<Memory> for MemoryOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about::<Self>(cx, Is::Shared, |sees| at_once(self, cx, sees).map(drop))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<MemoryOpenReply> {
        if let Some(reply) = at_once(&self, cx, &asked(cx))? { Ok(reply.into()) } else { asks(cx, self) }
    }
}
impl Question for MemoryOpen {
    type Reply = MemoryOpenReply;
    fn ask(&self, cx: &Cx<'_>, sees: &Sees) -> Result<Ask, Refusal> {
        let sees = finds(cx.model, cx.now(), sees);
        Ok(match &self.what {
            MemoryRef::Chat(ConversationId { machine: Some(_), .. }, _) => return Err(Refusal::new(ErrorCode::BadArguments, "That conversation is on another machine.")),
            MemoryRef::Chat(ConversationId { local, .. }, _) => Ask::Chat { sees, conversation: local.to_string() },
            MemoryRef::Skill(id) => Ask::Skill { sees, id: id.to_string() },
            MemoryRef::Note(..) | MemoryRef::Entry(_) => unreachable!("the store has these"),
        })
    }
    fn answer(self, cx: &mut Cx<'_>, before: Before, got: Got) -> Outcome<MemoryOpenReply> {
        let after = goes_on_at(self.after.as_ref())?;
        match (got, &self.what) {
            (Got::Skill(Some((name, text, at))), MemoryRef::Skill(id)) => Ok(MemoryOpenReply { date: Wall::at(at * 1000), ..a_skill(id, &name, &text, after)? }.into()),
            (Got::Chat(Some(chat)), MemoryRef::Chat(id, turns)) => {
                let (chat, file) = *chat;
                if self.tools == Some(true) && chat.work.is_none() {
                    return Err(Refusal::new(ErrorCode::UserOnly, "Of this chat you see what was said, and not what its tools were given and answered."));
                }
                if file.sign_in.harness == deckhand_files::transcript::Harness::Antigravity {
                    return Err(Refusal::new(ErrorCode::NotReadable, "Antigravity keeps what is said in its chats where only it can read it."));
                }
                let read = Reads { file, conversation: id.local.to_string(), turns: *turns, tools: self.tools == Some(true), after };
                let (title, date) = (chat.title.unwrap_or_default(), Wall::at(chat.ended * 1000));
                cx.wait(on::work(read), Read { open: self, before, title, date })
            }
            _ => Err(no(&self.what)),
        }
    }
}
fn a_skill(id: &SkillId, name: &str, text: &str, after: usize) -> Result<MemoryOpenReply, Refusal> {
    // (cut only then: a key over the end of a page would be found on neither)
    let text = tells(text);
    let rest = text.get(after..).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "`after` is what the page before gave."))?;
    let upto = rest.floor_char_boundary(PAGE_BYTES_MAX);
    let after = (upto < rest.len()).then(|| Line::cleaned(&(after + upto).to_string()));
    Ok(MemoryOpenReply { after, ..opened(MemoryRef::Skill(id.clone()), name, rest[..upto].to_owned(), Wall::at(0)) })
}

/// The title and the time were what the index said of it.
#[derive(Debug, Clone, PartialEq)]
struct Read {
    open: MemoryOpen,
    before: Before,
    title: String,
    date: Wall,
}
impl Step for Read {
    type Came = Page;
    type Reply = MemoryOpenReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Page, Refusal>) -> Outcome<MemoryOpenReply> {
        let Self { open, before, title, date } = self;
        if !before.holds(cx)? {
            return before.again(cx, open);
        }
        let Page { text, rows, read, after } = came?;
        let MemoryRef::Chat(id, asked) = &open.what else { unreachable!("a chat was read") };
        let read = asked.map(|asked| read.and_then(|(first, last)| Turns::new(first.max(1), last.max(1))).unwrap_or(asked));
        let row = |(turn, said, line): (u32, Said, String)| TurnRow { turn, speaker: speaker(said), first_line: tells(&line) };
        Ok(MemoryOpenReply {
            after: after.map(|after| Line::cleaned(&after.to_string())),
            turns: asked.is_none().then(|| rows.into_iter().map(row).collect()),
            ..opened(MemoryRef::Chat(id.clone(), read), &title, tells(&text), date)
        }
        .into())
    }
}
fn speaker(said: Said) -> Speaker {
    match said {
        Said::ByUser => Speaker::User,
        Said::ByAgent => Speaker::Agent,
        Said::Call => Speaker::Tool,
    }
}

/// `turns`: those, and else an outline: how each turn begins. `after`: so many pieces of the chat are passed over.
#[derive(Debug, PartialEq)]
struct Reads {
    file: db::File,
    conversation: String,
    turns: Option<Turns>,
    tools: bool,
    after: usize,
}
#[derive(Debug, Default)]
struct Page {
    text: String,
    rows: Vec<(u32, Said, String)>,
    /// From which turn to which.
    read: Option<(u32, u32)>,
    after: Option<usize>,
}
impl Work for Reads {
    type Made = Page;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    /// **Each page has a piece at least,** however long a turn is, and a piece is no longer than some lines.
    fn work(self, outside: &mut dyn Outside) -> Result<Page, Refusal> {
        let (mut page, mut place, mut bytes, mut last) = (Page::default(), 0, 0, None);
        pieces(outside, &self.file, &self.conversation, |piece| {
            if !self.tools && piece.what == Said::Call {
                return true;
            }
            let (at, is) = (place, (piece.turn, piece.what));
            place += 1;
            let begins = last != Some(is) || piece.what == Said::Call;
            last = Some(is);
            if self.turns.is_some_and(|turns| piece.turn > turns.last()) {
                return false;
            }
            let is_wanted = at >= self.after && self.turns.is_none_or(|turns| piece.turn >= turns.first());
            if !is_wanted || self.turns.is_none() && !begins {
                return true;
            }
            let who = match piece.what {
                Said::ByUser => "user",
                Said::ByAgent => "agent",
                Said::Call => "tool",
            };
            let text = match self.turns {
                Some(_) if begins || page.text.is_empty() => format!("{}[{} {who}]\n{}", if page.text.is_empty() { "" } else { "\n\n" }, piece.turn, &*piece.text),
                Some(_) => piece.text.to_string(),
                None => piece.text.lines().find(|line| !line.trim().is_empty()).map(|line| line[..line.floor_char_boundary(FIRST_LINE)].to_owned()).unwrap_or_default(),
            };
            let takes = text.len() + if self.turns.is_none() { 40 } else { 0 };
            if bytes > 0 && bytes + takes > PAGE_BYTES_MAX {
                page.after = Some(at);
                return false;
            }
            bytes += takes;
            page.read = Some((page.read.map_or(piece.turn, |(first, _)| first), piece.turn));
            if self.turns.is_some() {
                page.text += &text
            } else {
                page.rows.push((piece.turn, piece.what, text))
            }
            true
        })?;
        Ok(page)
    }
}
