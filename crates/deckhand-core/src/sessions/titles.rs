//! The checkpoint of a transcript, and who gave a conversation its title. A late reading cannot undo a rename.

use super::{
    Sessions, again, agents,
    history::{self, Chat},
};
use crate::{
    activity,
    engine::{
        Cx, Handle, Outcome, Step,
        io::files::{self, Thing},
    },
    harness,
    model::{Model, place::Words},
};
use deckhand_files::{
    secrets,
    transcript::{Harness, Reader, Unpacker},
};
use deckhand_protocol::{
    authority::{Is, Target},
    command::desk::{ConversationRename, Done},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    text::Line,
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};

/// A long line (usually an image) is passed over whole. A lone truncated JSON object is never a title.
const LINE: usize = 64 << 20;
const PART: usize = 128 << 10;
const HEAD: usize = 4096;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Title {
    User(Words),
    Name(Words),
    First(Words),
    Goal(Words),
    Untitled,
}
impl Title {
    pub fn from(reader: &Reader) -> Self {
        match reader.title_parts() {
            [Some(it), ..] => Self::Name(Words::new(it)),
            [_, Some(it), _] => Self::First(Words::new(it)),
            [_, _, Some(it)] => Self::Goal(Words::new(it)),
            _ => Self::Untitled,
        }
    }
    pub fn words(&self, model: &Model, chat: &Chat) -> Words {
        match self {
            Self::User(it) | Self::Name(it) | Self::First(it) | Self::Goal(it) => it.clone(),
            Self::Untitled => {
                let kind = if Some(chat.folder(model)) == crate::workspace::chats(model) { "chat" } else { "session" };
                let date = history::date(chat.created.unwrap_or(chat.changed));
                Words::new(&format!("Untitled {kind} · {}", date.split('T').next().unwrap_or(&date)))
            }
        }
    }
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Cursor {
    reader: Reader,
    size: u64,
    end: u64,
    head: [u8; 32],
    written: i64,
}
impl std::fmt::Debug for Cursor {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Cursor({} of {})", self.end, self.size)
    }
}
impl Cursor {
    pub fn reader(&self) -> &Reader {
        &self.reader
    }
    pub fn size(&self) -> u64 {
        self.size
    }
    fn continues(&self, file: &mut dyn files::Chat, is: &Thing, head: &[u8]) -> Result<bool, Refusal> {
        if self.end == 0 || is.size < self.size || (self.size == is.size && self.written != is.written) {
            return Ok(false);
        }
        let before = HEAD.min(self.end as usize);
        let hash: [u8; 32] = Sha256::digest(&head[..before]).into();
        Ok(self.head == hash && file.part(self.end - 1, 1)? == b"\n")
    }
    /// The file stays open throughout. Each check, and every byte that follows, is of the same file.
    pub fn read(format: Harness, file: &mut dyn files::Chat, is: &Thing, old: Option<&Self>, packed: bool) -> Result<Self, Refusal> {
        let head = file.part(0, HEAD.min(is.size as usize))?;
        if head.len() != HEAD.min(is.size as usize) {
            return Err(changed());
        }
        let mut cursor = Self { reader: Reader::for_history(format, is.written / 1_000_000_000), size: is.size, end: 0, head: [0; 32], written: is.written };
        if let Some(old) = old
            && !packed
            && old.continues(file, is, &head)?
        {
            cursor.reader = old.reader.clone();
            cursor.end = old.end;
        }
        let mut at = cursor.end;
        let mut line = Vec::new();
        let mut large = false;
        let mut unpack = packed.then(Unpacker::new).transpose().map_err(|_| unreadable())?;
        while at < is.size {
            let data = file.part(at, PART.min((is.size - at) as usize))?;
            if data.is_empty() {
                return Err(changed());
            }
            at += data.len() as u64;
            let mut feed = |bytes: &[u8]| {
                for part in bytes.split_inclusive(|b| *b == b'\n') {
                    large |= line.len() + part.len() > LINE;
                    if !large {
                        line.extend_from_slice(part);
                    }
                    if part.last() == Some(&b'\n') {
                        if !large {
                            cursor.reader.line(&line[..line.len() - 1], &mut |_| {});
                        }
                        line.clear();
                        large = false;
                    }
                }
            };
            if let Some(unpack) = &mut unpack {
                let mut remaining = &data[..];
                loop {
                    let mut text = Vec::new();
                    let used = unpack.unpack(remaining, &mut text, PART).map_err(|_| unreadable())?;
                    feed(&text);
                    remaining = &remaining[used..];
                    if remaining.is_empty() && text.len() < PART {
                        break;
                    }
                    if used == 0 && text.is_empty() {
                        return Err(unreadable());
                    }
                }
            } else {
                feed(&data);
            }
            if !packed && !large {
                cursor.end = at - line.len() as u64;
            }
        }
        if unpack.is_some_and(|it| !it.has_ended()) {
            return Err(unreadable());
        }
        if !is.is_still(&file.is()?) {
            return Err(changed());
        }
        assert!(cursor.end <= cursor.size);
        // Only the complete prefix belongs to the checkpoint. The writer may still be changing the last line.
        cursor.head = Sha256::digest(&head[..HEAD.min(cursor.end as usize)]).into();
        Ok(cursor)
    }
}
fn changed() -> Refusal {
    Refusal::new(ErrorCode::Busy, "The conversation changed while it was being read.")
}
fn unreadable() -> Refusal {
    Refusal::new(ErrorCode::NotReadable, "The compressed conversation couldn't be read.")
}

/// The titles of open tabs and the agent's title agree with history. An explicit title at the start wins as well.
pub(super) fn sync(cx: &mut Cx<'_>, id: &ConversationId) {
    let Some(chat) = cx.model[Sessions].chats.get(id) else { return };
    let words = chat.title.words(cx.model, chat);
    let Some((tab, agent)) = history::live(cx.model, id) else { return };
    let Some(its) = harness::started(cx.model, agent) else { return };
    if its.harness != chat.harness || its.account.as_ref().zip(chat.account.as_ref()).is_some_and(|(a, b)| a.folder != b.folder) {
        return;
    }
    let named = matches!(chat.title, Title::User(_));
    let from_pi = chat.pi_named();
    let mut title = activity::Title { text: words, by_user: named };
    activity::known(cx, agent, |known| {
        if let Some(user) = known.title.as_ref().filter(|it| it.by_user && !named && !from_pi) {
            title = user.clone();
        } else {
            known.title = Some(title.clone());
        }
    });
    if title.by_user && !named {
        cx.model[Sessions].chats.change(id).expect("just seen").title = Title::User(title.text.clone());
    }
    if cx.model[Sessions].tab(tab).is_ok_and(|row| row.title != title.text) {
        cx.model[Sessions].tabs.change(&tab).expect("just seen").title = title.text;
    }
}

impl Handle<Sessions> for ConversationRename {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let chat = history::find(&cx.see(), &self.conversation)?;
        if let Some((tab, agent)) = history::live(cx.model, &self.conversation) {
            cx.not_itself(Some(tab), None)?;
            if agents::is_atlas(cx.model, tab) {
                return Err(Refusal::new(ErrorCode::UserOnly, "Atlas keeps its name."));
            }
            return Ok(activity::target(&cx.see(), agent));
        }
        let is = Is::Agent { started: false, taken_over: false, muted: false, other_account: chat.other_account(&cx.see()), atlas: false };
        Ok(Target::new(chat.at(&cx.see()), is))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let chat = history::find(&cx.see(), &self.conversation)?;
        let name = self.title.as_str().trim();
        if name.is_empty() || name.chars().count() > 80 || name.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
            return Err(Refusal::new(ErrorCode::BadArguments, "A name is one line of 1 to 80 characters."));
        }
        let name = Line::cleaned(&secrets::hidden_in_a_prompt(name));
        let id = self.conversation;
        if chat.harness.as_str() == "pi" {
            let (_, agent) = history::live(cx.model, &id).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Open this conversation in Pi before renaming it."))?;
            let Some(its) = harness::started(cx.model, agent).filter(|it| it.harness == chat.harness && !it.account.as_ref().zip(chat.account.as_ref()).is_some_and(|(a, b)| a.folder != b.folder))
            else {
                return Err(history::missing());
            };
            let child = its.child;
            if !again::is_idle(cx.model, agent, cx.now().wall) || !activity::is_linked(cx.model, agent) || activity::asks_there(cx.model, agent) {
                return Err(Refusal::new(ErrorCode::Busy, "Rename it when Pi is connected and idle."));
            }
            if cx.waiting::<Renamed>().any(|it| it.id == id) {
                return Err(Refusal::new(ErrorCode::Busy, "This conversation is being renamed."));
            }
            let on = harness::tell(cx, agent, harness::Do::Rename(name.clone()))?;
            return cx.wait(on, Renamed { id, agent, child, name });
        }
        rename(cx, &id, &name)
    }
}
fn rename(cx: &mut Cx<'_>, id: &ConversationId, name: &Line) -> Outcome<Done> {
    let name = name.as_str();
    let chat = cx.model[Sessions].chats.change(id).ok_or_else(history::missing)?;
    chat.title = Title::User(Words::new(&name[..name.floor_char_boundary(200)]));
    if chat.harness.as_str() == "pi" {
        // Pi has written the name. A read already under way can have neither that name nor its new offset.
        let now = crate::workspace::reads(cx);
        cx.model[Sessions].read.insert(id.clone(), now);
    }
    sync(cx, id);
    Ok(Done {}.into())
}
#[derive(Debug, Clone, PartialEq)]
struct Renamed {
    id: ConversationId,
    agent: AgentId,
    child: deckhand_holder_wire::ChildKey,
    name: Line,
}
impl Step for Renamed {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        if !history::live(cx.model, &self.id).is_some_and(|(_, agent)| agent == self.agent) || !activity::is_at(cx.model, self.agent, self.child) {
            return Err(Refusal::new(ErrorCode::Stale, "Pi is now in another conversation."));
        }
        rename(cx, &self.id, &self.name)
    }
}
