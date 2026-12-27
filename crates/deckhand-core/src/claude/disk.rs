//! A slug isn't a path. Only a regular file in this account, with its own id and cwd, can be resumed.

use crate::{
    engine::io::{
        Outside,
        files::{Files, Inside, Kind, Last, Reach},
    },
    harness::{Conversation, Found, Which},
    model::place::Place,
};
use deckhand_files::transcript::{Harness, Reader};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::ConversationId,
    text::Wall,
};

pub(super) fn find(outside: &mut dyn Outside, home: &Place, which: Which<'_>) -> Found {
    let mut them = Vec::new();
    let whole = collect(outside, home, &which, &mut them);
    if matches!(which, Which::One(_)) && whole.is_err() {
        them.clear();
    }
    Found { them, whole }
}

fn unreadable() -> Refusal {
    Refusal::new(ErrorCode::NotReadable, "Claude Code's conversation folder couldn't be verified.")
}
fn collect(outside: &mut dyn Outside, home: &Place, which: &Which<'_>, into: &mut Vec<Conversation>) -> Result<(), Refusal> {
    let home = match outside.files().at(home, Last::Followed) {
        Err(why) if why.code() == ErrorCode::NotFound => return Ok(()),
        it => it?,
    };
    let Some(is) = home.is else { return Ok(()) };
    if is.kind != Kind::Folder {
        return Err(unreadable());
    }
    let root = home.real.inside(Harness::Claude.chats_in()).ok_or_else(unreadable)?;
    let found = match outside.files().at(&root, Last::Itself) {
        Err(why) if why.code() == ErrorCode::NotFound => return Ok(()),
        it => it?,
    };
    let Some(is) = found.is else { return Ok(()) };
    if found.real != root || is.kind != Kind::Folder {
        return Err(unreadable());
    }
    let reach = Reach { depth: 1, entries: 200_000, enters: &|way| way.text().is_some_and(|it| !it.contains('/') && Harness::Claude.enters(it)) };
    let files = outside.files().list(&root, &reach)?;
    if files.inside != Inside::All {
        return Err(unreadable());
    }
    for entry in files.entries {
        if outside.cancelled() {
            return Err(Refusal::new(ErrorCode::Cancelled, "Looking for conversations stopped."));
        }
        if matches!(entry.inside, Some(Inside::Unreadable | Inside::More)) {
            return Err(unreadable());
        }
        let Some(way) = entry.way.text() else { continue };
        let Some(name) = Harness::Claude.chat_at(way).filter(|it| it.helper.is_none()) else { continue };
        let Ok(id) = ConversationId::named(&name.conversation) else { continue };
        if matches!(which, Which::One(wanted) if **wanted != id) {
            continue;
        }
        if entry.is.kind != Kind::File {
            if matches!(which, Which::One(_)) {
                return Err(unreadable());
            }
            continue;
        }
        let file = root.inside(way).ok_or_else(unreadable)?;
        if let Some(chat) = read(outside.files(), &root, file, id)? {
            if matches!(which, Which::One(_)) && !into.is_empty() {
                return Err(Refusal::new(ErrorCode::NotReadable, "Two Claude Code transcripts have this id. Nothing was opened."));
            }
            into.push(chat);
        } else if matches!(which, Which::One(_)) {
            return Err(unreadable());
        }
    }
    Ok(())
}

/// History and the memory index use this same reader. For a start only the identity is needed, never a partial line.
fn read(files: &mut dyn Files, root: &Place, file: Place, conversation: ConversationId) -> Result<Option<Conversation>, Refusal> {
    let found = files.at(&file, Last::Itself)?;
    if found.real != file || !found.is.as_ref().is_some_and(|it| it.kind == Kind::File) {
        return Err(unreadable());
    }
    let mut stream = files.chat(&file, root)?;
    let is = stream.is()?;
    let mut reader = Reader::for_history(Harness::Claude, is.written / 1_000_000_000);
    let bytes = stream.part(0, crate::memory::LINE_MAX.min(is.size as usize))?;
    for line in bytes.split_inclusive(|b| *b == b'\n') {
        let Some(line) = line.strip_suffix(b"\n") else { break };
        reader.line(line, &mut |_| {});
    }
    if !is.is_still(&stream.is()?) || !found.is.is_some_and(|was| was.is_still(&is)) {
        return Err(unreadable());
    }
    let about = reader.about();
    let folder = about.folder.as_deref().and_then(|path| Place::new(path).ok());
    if reader.is_a_persons() != Some(true) || folder.is_none() || about.conversation.as_deref() != Some(conversation.local.as_str()) {
        return Ok(None);
    }
    let began = about.started.map(|s| Wall::at(s.saturating_mul(1000)));
    Ok(Some(Conversation { conversation, file: Some(file), folder, began }))
}
