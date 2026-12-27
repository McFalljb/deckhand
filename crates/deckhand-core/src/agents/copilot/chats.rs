//! Only `session-state/<uuid>/{events.jsonl,workspace.yaml}`. A listing reads the header, not each turn; the memory
//! index owns the full text. Skill usage is a set per conversation, never a counter incremented on each scan.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_files::{
    secrets,
    transcript::{self, copilot},
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{ConversationId, SkillId},
    json, limits,
    text::Wall,
};

use super::uuid;
use crate::{
    engine::io::{
        Outside,
        files::{Chat, Files, Kind, Last},
    },
    harness::{Conversation, Found, Which},
    model::place::Place,
};

const SESSIONS: usize = 10_000;
const BLOCK: usize = 64 << 10;
const HEADER: usize = 2 << 20;
const SKILL_SCAN: usize = 64 << 20;

fn path(base: &Place, name: &str) -> Result<Place, Refusal> {
    base.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "This Copilot path is too long."))
}
fn unread() -> Refusal {
    Refusal::new(ErrorCode::NotReadable, "This Copilot conversation couldn't be read safely.")
}
fn cancelled() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "Reading Copilot sessions was stopped.")
}
fn root(files: &mut dyn Files, home: &Place) -> Result<Place, Refusal> {
    // Users can link their account folder, but nothing from session-state down.
    let home = files.at(home, Last::Followed)?;
    path(&home.real, transcript::Harness::Copilot.chats_in())
}

pub(super) fn find(outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found {
    let mut them = vec![];
    let whole = (|| {
        let root = root(outside.files(), home)?;
        if let Which::One(id) = which {
            uuid(id)?;
            match read(outside.files(), &root, id) {
                Ok(chat) => them.push(chat),
                Err(why) if why.code() == ErrorCode::NotFound => (),
                Err(why) => return Err(why),
            }
            return Ok(());
        }
        let found = outside.files().at(&root, Last::Itself)?;
        let Some(thing) = found.is else { return Ok(()) };
        if found.real != root || thing.kind != Kind::Folder {
            return Err(unread());
        }
        let page = outside.files().page(&root, None, SESSIONS)?;
        let mut whole = if page.more.is_some() { Err(Refusal::new(ErrorCode::TooLarge, "There are too many Copilot sessions to list at once.")) } else { Ok(()) };
        for (name, thing) in page.entries {
            if outside.cancelled() {
                return Err(cancelled());
            }
            if thing.kind != Kind::Folder {
                continue;
            }
            let Some(id) = name.text().and_then(|name| ConversationId::named(name).ok()).filter(|id| uuid(id).is_ok()) else { continue };
            match read(outside.files(), &root, &id) {
                Ok(chat) => them.push(chat),
                Err(why) if why.code() == ErrorCode::NotFound => (),
                Err(why) => whole = Err(why),
            }
        }
        whole
    })();
    Found { them, whole }
}

// Check the actual opened file before its first byte. The folder itself, a folder on the way, or the file could be a link.
fn open<'a>(files: &'a mut dyn Files, root: &Place, id: &ConversationId, name: &str) -> Result<Box<dyn Chat + 'a>, Refusal> {
    let at = path(&path(root, uuid(id)?)?, name)?;
    let found = files.at(&at, Last::Itself)?;
    if found.real != at {
        return Err(unread());
    }
    let thing = found.is.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Copilot hasn't saved that file."))?;
    if thing.kind != Kind::File || thing.names != 1 {
        return Err(unread());
    }
    let mut chat = files.chat(&at, root)?;
    let now = chat.is()?;
    if now.id != thing.id || now.names != 1 {
        return Err(unread());
    }
    Ok(chat)
}

fn read(files: &mut dyn Files, root: &Place, id: &ConversationId) -> Result<Conversation, Refusal> {
    let mut chat = open(files, root, id, "events.jsonl")?;
    let mut result = Conversation { conversation: id.clone(), folder: None, began: None, file: None };
    let mut started = false;
    lines(&mut *chat, HEADER, |line| {
        let copilot::Line::Start(start) = copilot::line(line) else { return Ok(false) };
        if start.id.is_some_and(|name| name != id.local.as_str()) {
            return Err(unread());
        }
        started = true;
        let time = |text: &str| Some(Wall::at(text.parse::<jiff::Timestamp>().ok()?.as_millisecond()));
        result.began = result.began.or_else(|| line.get("timestamp").and_then(|it| it.as_str()).and_then(time).or_else(|| start.time.and_then(time)));
        result.folder = start.folder.filter(|it| secrets::hidden(it) == *it).and_then(|it| Place::new(it).ok());
        Ok(result.folder.is_some())
    })?;
    drop(chat);
    if !started {
        return Err(unread());
    }
    if result.folder.is_none()
        && let Ok(mut yaml) = open(files, root, id, "workspace.yaml")
    {
        let text = yaml.part(0, BLOCK + 1)?;
        if text.len() <= BLOCK {
            result.folder = str::from_utf8(&text).ok().and_then(copilot::folder_of_workspace).and_then(|folder| Place::new(&folder).ok());
        }
    }
    Ok(result)
}

/// On a worker, for one session, with the actual files of the library's skills and exports. Re-indexing replaces the set.
pub fn copilot_skills(outside: &mut dyn Outside, home: &Place, id: &ConversationId, managed: &BTreeMap<Place, SkillId>) -> Result<BTreeSet<SkillId>, Refusal> {
    if outside.cancelled() {
        return Err(cancelled());
    }
    let files = outside.files();
    let root = root(files, home)?;
    let mut chat = open(files, &root, id, "events.jsonl")?;
    if chat.is()?.size > SKILL_SCAN as u64 {
        return Err(Refusal::new(ErrorCode::TooLarge, "This Copilot session is too large to count skill uses."));
    }
    let mut used = BTreeSet::new();
    lines(&mut *chat, SKILL_SCAN, |line| {
        if let copilot::Line::Start(start) = copilot::line(line)
            && start.id.is_some_and(|name| name != id.local.as_str())
        {
            return Err(unread());
        }
        if line.get("type").and_then(|v| v.as_str()) == Some("skill.invoked")
            && let Some(data) = line.get("data")
            && let Some(name) = data["name"].as_str()
            && let Some(raw) = data["path"].as_str()
            && let Ok(at) = Place::new(raw)
            && at.path().to_str() == Some(raw)
            && at.name() == "SKILL.md"
            && at.folder().is_some_and(|folder| folder.name() == name)
            && managed.get(&at).is_some_and(|skill| skill.local.as_str() == name)
        {
            used.insert(at);
        }
        Ok(false)
    })?;
    drop(chat);
    let mut skills = BTreeSet::new();
    for at in used {
        if outside.cancelled() {
            return Err(cancelled());
        }
        let found = outside.files().at(&at, Last::Itself)?;
        if found.real == at && found.is.is_some_and(|thing| thing.kind == Kind::File && thing.names == 1) {
            skills.insert(managed[&at].clone());
        }
    }
    Ok(skills)
}

/// Keep at most one line. An oversized line stays skipped up to its newline, even over several blocks.
fn lines(chat: &mut dyn Chat, most: usize, mut visit: impl FnMut(&transcript::Object) -> Result<bool, Refusal>) -> Result<(), Refusal> {
    let size = chat.is()?.size;
    let (mut line, mut skipped) = (vec![], false);
    for at in (0..most).step_by(BLOCK) {
        if chat.cancelled() {
            return Err(cancelled());
        }
        let bytes = chat.part(at as u64, BLOCK)?;
        let last = at as u64 + bytes.len() as u64 >= size;
        for part in bytes.split_inclusive(|b| *b == b'\n') {
            skipped |= line.len() + part.len() > limits::JSON_BYTES_MAX;
            if !skipped {
                line.extend_from_slice(part);
            }
            if part.ends_with(b"\n") || last {
                if !skipped
                    && let Ok(value) = json::read(&line, limits::JSON)
                    && visit(&value)?
                {
                    return Ok(());
                }
                skipped = false;
                line.clear();
            }
        }
        if last {
            break;
        }
        if bytes.len() != BLOCK {
            return Err(unread());
        }
    }
    Ok(())
}
