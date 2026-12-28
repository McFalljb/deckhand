//! Discover Codex rollouts. Pick the file before reading its header, so a corrupt plain file never revives an older copy.
use super::uuid;
use crate::{
    engine::io::{
        Outside,
        files::{Chat, Files, Kind, Last, Thing},
    },
    harness::{Conversation, Found, Which},
    model::place::Place,
};
use deckhand_files::{
    secrets,
    transcript::{self, Unpacker, codex},
};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::ConversationId,
    json, limits,
    text::{Line, Wall},
};
use std::collections::BTreeMap;

// Highest priority first. Both require a newline in the first 64 KiB. Unpacker refuses windows above 8 MiB before allocation.
const HEADER: usize = 64 << 10;
const FORMATS: [(&str, usize); 2] = [(".jsonl", HEADER), (".jsonl.zst", 256 << 10)];
const FOLDERS: usize = 20_000;
const ENTRIES: usize = 20_000;
const ROLLOUTS: usize = 50_000;
const INDEX: usize = 16 << 20;
const TITLE_LINE: usize = 16 << 10;

fn unread() -> Refusal {
    Refusal::new(ErrorCode::NotReadable, "This Codex conversation couldn't be read safely.")
}
fn full() -> Refusal {
    Refusal::new(ErrorCode::TooLarge, "There are too many Codex sessions to list at once.")
}
fn cancelled() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "Reading Codex sessions was stopped.")
}
struct Rollout {
    at: Place,
    thing: Thing,
    format: usize,
}

pub(super) fn find(outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found {
    let mut them = vec![];
    let whole = (|| {
        let wanted = match which {
            Which::One(id) => Some(uuid(id)?),
            Which::All => None,
        };
        let root = outside.files().at(home, Last::Followed)?.real.inside("sessions").ok_or_else(unread)?;
        let mut files = BTreeMap::<String, Rollout>::new();
        let mut folders = vec![(root.clone(), 0)];
        let mut count = 0;
        let mut whole = Ok(());
        // A stack: page gives ascending names, so the newest numbered day comes off first.
        while let Some((folder, depth)) = folders.pop() {
            if outside.cancelled() {
                return Err(cancelled());
            }
            let found = outside.files().at(&folder, Last::Itself)?;
            if found.is.is_none() && depth == 0 {
                break;
            }
            if found.real != folder || !found.is.is_some_and(|it| it.kind == Kind::Folder) {
                whole = Err(unread());
                continue;
            }
            let page = match outside.files().page(&folder, None, ENTRIES) {
                Ok(page) => page,
                Err(why) => {
                    whole = Err(why);
                    continue;
                }
            };
            if page.more.is_some() {
                whole = Err(full());
            }
            if depth < 3 {
                for (name, thing) in page.entries {
                    if thing.kind == Kind::Folder && name.text().is_some_and(|it| it.bytes().all(|b| b.is_ascii_digit())) {
                        if count == FOLDERS {
                            whole = Err(full());
                            break;
                        }
                        folders.push((name.from(&folder).ok_or_else(unread)?, depth + 1));
                        count += 1;
                    }
                }
                continue;
            }
            for (name, thing) in page.entries.into_iter().rev() {
                if thing.kind != Kind::File {
                    continue;
                }
                let Some(rest) = name.text().and_then(|it| it.strip_prefix("rollout-")) else { continue };
                let Some((format, stem)) = FORMATS.iter().enumerate().find_map(|(i, (ext, _))| Some((i, rest.strip_suffix(ext)?))) else { continue };
                let Some(id) = stem.get(stem.len().saturating_sub(37)..).and_then(|it| it.strip_prefix('-')) else { continue };
                if wanted.is_some_and(|want| want != id) || ConversationId::named(id).ok().is_none_or(|it| uuid(&it).is_err()) {
                    continue;
                }
                if files.get(id).is_some_and(|prev| prev.format <= format) {
                    continue;
                }
                if files.len() == ROLLOUTS {
                    whole = Err(full());
                    folders.clear();
                    break;
                }
                files.insert(id.to_owned(), Rollout { at: name.from(&folder).ok_or_else(unread)?, thing, format });
            }
        }
        let mut ordered: Vec<_> = files.into_iter().collect();
        ordered.sort_by_key(|(_, file)| std::cmp::Reverse(file.thing.written));
        for (id, file) in ordered {
            if outside.cancelled() {
                return Err(cancelled());
            }
            match header(outside.files(), &root, &id, file) {
                Ok(Some(chat)) => them.push(chat),
                Ok(None) => (),
                Err(why) => whole = Err(why),
            }
        }
        whole
    })();
    Found { them, whole }
}

fn open<'a>(files: &'a mut dyn Files, root: &Place, at: &Place, thing: &Thing) -> Result<Box<dyn Chat + 'a>, Refusal> {
    if thing.kind != Kind::File || thing.names != 1 || files.at(at, Last::Itself)?.real != *at {
        return Err(unread());
    }
    let mut chat = files.chat(at, root)?;
    let now = chat.is()?;
    if now.names != 1 || !thing.is_still(&now) {
        return Err(unread());
    }
    Ok(chat)
}
fn header(files: &mut dyn Files, root: &Place, id: &str, file: Rollout) -> Result<Option<Conversation>, Refusal> {
    let mut chat = open(files, root, &file.at, &file.thing)?;
    let mut bytes = chat.part(0, FORMATS[file.format].1)?;
    if file.format != 0 {
        let mut text = vec![];
        if Unpacker::new().map_err(|_| unread())?.unpack(&bytes, &mut text, HEADER).is_err() {
            return Ok(None);
        }
        bytes = text;
    }
    let Some(end) = bytes.iter().position(|b| *b == b'\n') else { return Ok(None) };
    if bytes.first() != Some(&b'{') {
        return Ok(None);
    }
    let Ok(line) = json::read::<transcript::Object>(&bytes[..end], limits::JSON) else { return Ok(None) };
    let codex::Line::Start(meta) = codex::line(&line) else { return Ok(None) };
    if meta.id != Some(id) || !matches!(meta.source, Some("cli" | "vscode")) {
        return Ok(None);
    }
    let Some(folder) = meta.folder.filter(|it| it.len() <= 1024 && secrets::hidden(it) == *it).and_then(|it| Place::new(it).ok()) else { return Ok(None) };
    let began = if file.thing.id.born == 0 { file.thing.written } else { file.thing.id.born };
    Ok(Some(Conversation { conversation: ConversationId::named(id).expect("checked above"), file: None, folder: Some(folder), began: Some(Wall::at(began / 1_000_000)) }))
}

/// One home's last title for each thread. The index can be missing even when the rollouts are there.
pub fn codex_titles(outside: &mut dyn Outside, home: &Place) -> Result<BTreeMap<ConversationId, Line>, Refusal> {
    let files = outside.files();
    let home = files.at(home, Last::Followed)?.real;
    let at = home.inside("session_index.jsonl").ok_or_else(unread)?;
    let mut titles = BTreeMap::new();
    let Some(thing) = files.at(&at, Last::Itself)?.is else { return Ok(titles) };
    let mut index = open(files, &home, &at, &thing)?;
    let offset = thing.size.saturating_sub(INDEX as u64);
    let bytes = index.part(offset, INDEX)?;
    for line in bytes.split(|b| *b == b'\n').skip(usize::from(offset > 0)) {
        if index.cancelled() {
            return Err(cancelled());
        }
        if line.len() > TITLE_LINE || line.first() != Some(&b'{') {
            continue;
        }
        let Ok(object) = json::read::<transcript::Object>(line, limits::JSON) else { continue };
        if let Some(id) = object.get("id").and_then(|it| it.as_str()).and_then(|s| ConversationId::named(s).ok()).filter(|id| uuid(id).is_ok())
            && let Some(name) = object.get("thread_name").and_then(|it| it.as_str())
        {
            titles.insert(id, Line::cleaned(&secrets::hidden_in_a_prompt(name)));
        }
    }
    Ok(titles)
}
