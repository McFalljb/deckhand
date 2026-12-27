//! Which chat, and which turns of it, a source in a note of v1's means.

use std::collections::HashMap;

use deckhand_core::memory::LINE_MAX;
use deckhand_files::transcript::{Harness, Helper, Reader};
use deckhand_protocol::{
    id::ConversationId,
    memory::{MemoryRef, Turns},
};
use serde_json::Value;
use sha2::{Digest, Sha256};

/// A chat that is there. One of Codex's can have two files for a moment, a packed one and the one that it was: then the plain one
/// counts, which its program writes to.
#[derive(Debug, Clone)]
pub struct Chat {
    /// Its file, as v1 wrote the way to it.
    pub path: String,
    pub conversation: ConversationId,
}

/// `source`: `sess_` and 16 digits, and then nothing, `#5`, `#5-7`, or `#5@` and 6 digits. `turns`: what [`turns`] says of a chat,
/// if somebody can read it. With the 6 digits it is the chat alone: they are a hash of the turn as v1 showed it, with its own rules for
/// what is hidden, so nobody can say here whether these are still the words. `None`: nobody knows for sure what it means, so it stays in
/// the note as it is, as plain words.
pub fn meant<'a>(source: &str, chats: &'a [Chat], turns: impl FnOnce(&'a Chat) -> Option<Vec<u32>>) -> Option<MemoryRef> {
    resolve(source, chats, &index(chats), turns)
}

/// An old name must name one conversation, and the new name must name just that old one.
pub(super) fn index(chats: &[Chat]) -> HashMap<String, usize> {
    let mut first = HashMap::new();
    let mut names = HashMap::new();
    for (i, chat) in chats.iter().enumerate() {
        let name = name_of(&chat.path);
        let previous = first.entry(name.clone()).or_insert(Some(i));
        if let Some(old) = *previous {
            if chats[old].conversation != chat.conversation {
                *previous = None;
            } else if plain(&chat.path) == chat.path {
                *previous = Some(i);
            }
        }
        let other = names.entry(&chat.conversation).or_insert_with(|| Some(name.clone()));
        if other.as_ref() != Some(&name) {
            *other = None;
        }
    }
    first
        .into_iter()
        .filter_map(|(name, i)| {
            let i = i?;
            names[&chats[i].conversation].is_some().then_some((name, i))
        })
        .collect()
}

pub(super) fn resolve<'a, T: AsRef<[u32]>>(source: &str, chats: &'a [Chat], index: &HashMap<String, usize>, turns: impl FnOnce(&'a Chat) -> Option<T>) -> Option<MemoryRef> {
    let (name, cited) = source.split_once('#').map_or((source, None), |(name, cited)| (name, Some(cited)));
    let chat = &chats[*index.get(name.strip_prefix("sess_")?)?];
    let the_chat = |turns| Some(MemoryRef::Chat(chat.conversation.clone(), turns));
    let number = |turn: &str| turn.parse::<usize>().ok().filter(|_| turn.bytes().all(|b| b.is_ascii_digit()) && !turn.starts_with('0'));
    let Some(cited) = cited else { return the_chat(None) };
    if let Some((turn, hash)) = cited.split_once('@') {
        let is_hash = hash.len() == 6 && hash.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
        return number(turn).filter(|_| is_hash).and_then(|_| the_chat(None));
    }
    let (first, last) = cited.split_once('-').unwrap_or((cited, cited));
    let (first, last) = (number(first)?, number(last)?);
    let all = turns(chat)?;
    let now = |turn: usize| all.as_ref().get(turn - 1).copied();
    the_chat(Some(Turns::new(now(first)?, now(last)?)?))
}

/// What v1 called a chat, after `sess_`.
fn name_of(path: &str) -> String {
    Sha256::digest(plain(path))[..8].iter().map(|byte| format!("{byte:02x}")).collect()
}
/// The way to the same file when it isn't packed.
fn plain(path: &str) -> &str {
    let packed = path.len().checked_sub(4).filter(|at| *at > 0 && path.as_bytes()[*at..].eq_ignore_ascii_case(b".zst"));
    &path[..packed.unwrap_or(path.len())]
}

/// The turns of a chat as v1 counted them: the first says which one v1's turn 1 is now, and so on. v1 passed over some lines, and
/// what was said on one of these had no number. `lines`: without the `\n` only. `helper`: as `Harness::chat_at` says.
pub fn turns<'a>(harness: Harness, helper: Option<&Helper>, lines: impl IntoIterator<Item = &'a [u8]>) -> Vec<u32> {
    read(harness, helper, lines).1
}

/// The indexer's conversation name and the translated turns come from the same pass.
pub(super) fn read<'a>(harness: Harness, helper: Option<&Helper>, lines: impl IntoIterator<Item = &'a [u8]>) -> (Option<String>, Vec<u32>) {
    let [mut now, mut then] = [(); 2].map(|()| Reader::new(harness, 0, helper));
    let mut turns = vec![];
    for line in lines {
        // (as the index has them: with its end a line is one longer)
        if line.len() < LINE_MAX {
            now.line(line, &mut |_| {});
        }
        if was_read(line) {
            then.line(line, &mut |_| {});
            // (Codex writes everything twice, and v1 can have read only the second of the two: that is the turn before this line)
            if then.about().turns as usize > turns.len() {
                turns.push(now.about().turns);
            }
        }
    }
    (now.about().conversation.clone(), turns)
}

/// Not a long line, with its `\r`, nor one with much in one another, nor one that doesn't begin at once or isn't text.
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
    line.starts_with(b"{") && line.len() <= LONGEST && str::from_utf8(line).is_ok() && deckhand_files::transcript::parse(line).is_some_and(|all| all.values().all(|it| fits(it, DEEPEST - 1)))
}
