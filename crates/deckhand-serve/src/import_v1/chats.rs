//! Which chat, and which turns of it, a source in a note of v1's means.

use deckhand_files::transcript::{Harness, Helper, Reader};
use deckhand_protocol::{
    id::ConversationId,
    memory::{MemoryRef, Turns},
};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A chat that is there. One of Codex's can have two files for a moment, a packed one and the one that it was.
#[derive(Debug, Clone)]
pub struct Chat {
    /// Its file, as v1 wrote the way to it.
    pub path: String,
    pub conversation: ConversationId,
}

/// `source`: `sess_` and 16 digits, and then nothing, `#5`, `#5-7`, or `#5@` and 6 digits. `turns`: what [`turns`] says of a chat,
/// if somebody can read it. `None`: nobody knows for sure what it means, so it stays in the note as it is, as plain words.
pub fn meant<'a>(source: &str, chats: &'a [Chat], turns: impl FnOnce(&'a Chat) -> Option<Vec<u32>>) -> Option<MemoryRef> {
    let (name, cited) = source.split_once('#').map_or((source, None), |(name, cited)| (name, Some(cited)));
    let has_name = |chat: &Chat| name.strip_prefix("sess_") == Some(&*name_of(&chat.path));
    let chat = chats.iter().find(|chat| has_name(chat))?;
    // Neither may the old name be another chat's, nor the new one.
    if chats.iter().any(|other| has_name(other) != (other.conversation == chat.conversation)) {
        return None;
    }
    let Some(cited) = cited else { return Some(MemoryRef::Chat(chat.conversation.clone(), None)) };
    // (What follows an `@` is a hash of the turn as v1 showed it, with its own rules for what is hidden. Nobody can work it out here.)
    let (first, last) = match cited.split_once('@') {
        Some((turn, hash)) if hash.len() == 6 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) => (turn, turn),
        Some(_) => return None,
        None => cited.split_once('-').unwrap_or((cited, cited)),
    };
    let all = turns(chat)?;
    let now = |turn: &str| {
        let is_number = turn.bytes().all(|b| b.is_ascii_digit()) && !turn.starts_with('0');
        all.get(turn.parse::<usize>().ok().filter(|_| is_number)? - 1).copied()
    };
    Some(MemoryRef::Chat(chat.conversation.clone(), Some(Turns::new(now(first)?, now(last)?)?)))
}

/// What v1 called a chat, after `sess_`.
fn name_of(path: &str) -> String {
    let packed = path.len().checked_sub(4).filter(|at| *at > 0 && path.as_bytes()[*at..].eq_ignore_ascii_case(b".zst"));
    let digest = Sha256::digest(&path[..packed.unwrap_or(path.len())]);
    digest[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}

/// The turns of a chat as v1 counted them: the first says which one v1's turn 1 is now, and so on. v1 passed over some lines, and
/// what was said on one of these had no number. `helper`: as `Harness::chat_at` says.
pub fn turns<'a>(harness: Harness, helper: Option<&Helper>, lines: impl IntoIterator<Item = &'a [u8]>) -> Vec<u32> {
    let [mut now, mut then] = [(); 2].map(|()| Reader::new(harness, 0, helper));
    let mut turns = vec![];
    for line in lines {
        now.line(line, &mut |_| {});
        if was_read(line) {
            then.line(line, &mut |_| {});
            // (Codex writes everything twice, and v1 can have read only the second of the two: that is the turn before this line)
            if then.about().turns as usize > turns.len() {
                turns.push(now.about().turns);
            }
        }
    }
    turns
}

/// Not a long line, nor one with much in one another, nor one that doesn't begin at once.
fn was_read(line: &[u8]) -> bool {
    const LONGEST: usize = 64 * 1024;
    const DEEPEST: usize = 64;
    fn fits(value: &Value, left: usize) -> bool {
        match value {
            Value::Object(all) => left > 0 && all.values().all(|it| fits(it, left - 1)),
            Value::Array(all) => left > 0 && all.iter().all(|it| fits(it, left - 1)),
            _ => true,
        }
    }
    let line = line.strip_suffix(b"\r").unwrap_or(line);
    line.starts_with(b"{") && line.len() <= LONGEST && deckhand_files::transcript::parse(line).is_some_and(|all| all.values().all(|it| fits(it, DEEPEST - 1)))
}
