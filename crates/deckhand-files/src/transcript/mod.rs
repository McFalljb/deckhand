//! What the agents write down of a chat: Claude Code, Codex, Copilot and Pi, each a JSON object on a line.
//!
//! A module per agent says what a line means. All of it is another program's: a line that is too long, broken or of
//! an unknown kind is passed over, never an error of the file.
//!
//! Whoever wants a chat and not a line has it alike from all of them: [`Harness::chat_at`] says which file is which chat, [`Reader`]
//! what was said and done in it, and [`Indexer`] what of that is worth finding again.

pub mod antigravity;
mod calls;
pub mod claude;
mod clean;
pub mod codex;
pub mod copilot;
mod ends;
mod find;
mod indexer;
pub mod pi;
mod reader;
#[cfg(feature = "zstd")]
mod unpacker;

pub use clean::Clean;
pub use find::{Helper, Named};
pub use indexer::{Indexer, PIECE, Piece, Said};
pub use reader::{About, Part, Reader, What, Work, is_notice};
#[cfg(feature = "zstd")]
pub use unpacker::{Damaged, Unpacker};

use clean::key;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

pub type Object = Map<String, Value>;

/// Who writes chats.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, serde::Serialize, serde::Deserialize)]
pub enum Harness {
    Claude,
    Codex,
    Copilot,
    Pi,
    Antigravity,
}
impl Harness {
    pub const ALL: [Self; 5] = [Self::Claude, Self::Codex, Self::Copilot, Self::Pi, Self::Antigravity];
    pub const fn name(self) -> &'static str {
        match self {
            Self::Claude => "claude",
            Self::Codex => "codex",
            Self::Copilot => "copilot",
            Self::Pi => "pi",
            Self::Antigravity => "antigravity",
        }
    }
    pub fn named(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|it| it.name() == name)
    }
}

/// The object on a line.
pub fn parse(line: &[u8]) -> Option<Object> {
    match value(line)? {
        Value::Object(object) => Some(object),
        _ => None,
    }
}
/// What is in JSON. Text that isn't valid Unicode has `�` in its place: an agent that cuts a long text
/// within an emoji writes half of it down.
fn value(json: &[u8]) -> Option<Value> {
    serde_json::from_slice(json).or_else(|_| serde_json::from_str(&with_whole_characters(&String::from_utf8_lossy(json)))).ok()
}

/// `json` with `\ufffd` for each half of a character pair that stands alone.
fn with_whole_characters(json: &str) -> String {
    let half = |at: usize| {
        let digits = json.get(at..at + 6)?.strip_prefix("\\u")?;
        u16::from_str_radix(digits, 16).ok().filter(|code| (0xd800..0xe000).contains(code))
    };
    let mut out = String::with_capacity(json.len());
    let mut at = 0;
    while let Some(next) = json[at..].find('\\') {
        out.push_str(&json[at..at + next]);
        at += next;
        let end = match half(at) {
            Some(..0xdc00) if half(at + 6).is_some_and(|second| second >= 0xdc00) => at + 12,
            Some(_) => {
                out.push_str("\\ufffd");
                at += 6;
                continue;
            }
            None => at + 1 + json[at + 1..].chars().next().map_or(0, char::len_utf8),
        };
        out.push_str(&json[at..end]);
        at = end;
    }
    out + &json[at..]
}

fn text<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    object.get(key)?.as_str()
}

/// A text, or `None` if it is empty.
fn filled<'a>(object: &'a Object, key: &str) -> Option<&'a str> {
    text(object, key).filter(|text| !text.is_empty())
}

fn object<'a>(of: &'a Object, key: &str) -> Option<&'a Object> {
    of.get(key)?.as_object()
}

fn is_set(object: &Object, key: &str) -> bool {
    object.get(key).and_then(Value::as_bool).unwrap_or(false)
}

/// A count, if there is one: 0 if it is negative or absurd.
fn count(object: &Object, key: &str) -> Option<u64> {
    object.get(key).and_then(as_count)
}

fn as_count(value: &Value) -> Option<u64> {
    let number = value.as_f64()?;
    Some(value.as_u64().filter(|n| *n <= i64::MAX as u64).unwrap_or(if (0.0..1e15).contains(&number) { number as u64 } else { 0 }))
}

/// A sum of money. What is negative or no number is 0.
fn cost(object: &Object, key: &str) -> f64 {
    object.get(key).and_then(Value::as_f64).unwrap_or(0.0).max(0.0)
}

/// A time in seconds or milliseconds since 1970, in milliseconds. (Nothing here is of a year that could be both.)
fn milliseconds(object: &Object, key: &str) -> Option<u64> {
    const MILLISECONDS: u64 = 1_000_000_000_000;
    let time = object.get(key).and_then(as_count)?;
    Some(if time < MILLISECONDS { time * 1000 } else { time })
}

/// What stands for an id where the id itself may not be stored.
fn hash(id: &str) -> u64 {
    let hash: [u8; 32] = Sha256::digest(id).into();
    u64::from_le_bytes(*hash.first_chunk().expect("it is longer"))
}

/// The objects in a list.
fn objects(value: Option<&Value>) -> impl Iterator<Item = &Object> {
    value.and_then(Value::as_array).into_iter().flatten().filter_map(Value::as_object)
}

/// The texts of a content: the text itself, or those of its parts of one of the `kinds` (of any, if there are none).
fn texts<'a>(content: Option<&'a Value>, kinds: &'static [&'static str]) -> impl Iterator<Item = &'a str> {
    let is_wanted = move |part: &&Object| kinds.is_empty() || text(part, "type").is_some_and(|kind| kinds.contains(&kind));
    content.and_then(Value::as_str).into_iter().chain(objects(content).filter(is_wanted).filter_map(|part| text(part, "text")))
}

/// Texts that aren't empty, each from a new line.
fn joined<'a>(texts: impl Iterator<Item = &'a str>) -> String {
    texts.filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n")
}

/// What a program gave back: its text, or its parts of text, an empty one between two others as an empty line.
fn output(content: Option<&Value>) -> String {
    let mut out = String::new();
    for text in texts(content, &[]) {
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(text);
    }
    out
}

/// A model as `provider/model`, or the part that there is.
fn full_model(provider: Option<&str>, model: &str) -> String {
    provider.map_or_else(|| model.to_owned(), |provider| format!("{provider}/{model}"))
}

/// A program that an agent started.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Call<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub arguments: Option<&'a Value>,
}

/// What a program that an agent started gave back.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Outcome<'a> {
    pub id: &'a str,
    /// Whether it went wrong, if the agent wrote that down.
    pub is_error: Option<bool>,
    pub text: String,
}

/// The tokens and the cost of an answer, or of all so far. `None`: it isn't said.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
pub struct Usage {
    pub input: Option<u64>,
    pub output: Option<u64>,
    pub cache_read: Option<u64>,
    /// Only pi says it, so far as anybody asked.
    pub cache_write: Option<u64>,
    /// In US dollars, 0 if it isn't said.
    pub cost: f64,
}
