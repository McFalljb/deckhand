//! Antigravity: `<its folder>/antigravity-cli/conversation_summaries.db`, a list of its chats with their titles, times and folders.
//! What was said in them is in files of a form that nobody describes, so that isn't read.

#[cfg(feature = "sqlite")]
use super::key;
use super::{Clean, Harness};

/// A chat on the list.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Summary {
    pub conversation: String,
    pub title: Option<Clean>,
    /// The first of its folders. `None` also if that has a secret in its name.
    pub folder: Option<String>,
    pub parent: Option<String>,
    /// When it was changed last, in nanoseconds since 1970.
    pub written: i64,
}
/// The file with the list, in [`Harness::chats_in`]. A chat is `<file>/<its id>`, as if that were a folder.
pub const LIST: &str = "conversation_summaries.db";

/// The file that is to be read for a chat.
pub fn file_of(harness: Harness, chat: &str) -> &str {
    let list = chat.rsplit_once('/').map(|(list, _)| list).filter(|list| harness == Harness::Antigravity && list.ends_with(LIST));
    list.unwrap_or(chat)
}

/// `file:///Users/x/proj%20two`
#[cfg(feature = "sqlite")]
fn folder(uri: &str) -> Option<String> {
    let mut bytes = uri.strip_prefix("file://")?.bytes();
    let mut path = vec![];
    while let Some(byte) = bytes.next() {
        let hex = |byte: u8| (byte as char).to_digit(16);
        path.push(if byte == b'%' { (hex(bytes.next()?)? * 16 + hex(bytes.next()?)?) as u8 } else { byte });
    }
    String::from_utf8(path).ok().filter(|path| path.starts_with('/'))
}

/// All that are on the list in the file with these bytes, but for one with a secret in its id, or in that of
/// the one that started it: nobody could ask for it. What its program hasn't moved into the file yet (its `-wal`) is missing.
#[cfg(feature = "sqlite")]
pub fn chats(file: Vec<u8>) -> Result<Vec<Summary>, rusqlite::Error> {
    let list = crate::sqlite::of_bytes(file)?;
    let mut rows = list.prepare("SELECT conversation_id, title, last_modified_time, workspace_uris, parent_conversation_id FROM conversation_summaries ORDER BY 1")?;
    let chats = rows.query_map([], |row| {
        let text = |at| row.get::<_, Option<String>>(at).map(|text| text.filter(|text| !text.is_empty()));
        let time = text(2)?.and_then(|time| jiff::tz::TimeZone::UTC.to_timestamp(time.parse().ok()?).ok());
        let folders: Vec<String> = text(3)?.and_then(|all| serde_json::from_str(&all).ok()).unwrap_or_default();
        let folder = folders.first().and_then(|uri| folder(uri)).and_then(|folder| key(&folder));
        let (id, parent) = (text(0)?, text(4)?);
        let Some(conversation) = id.filter(|id| [Some(id), parent.as_ref()].into_iter().flatten().all(|id| key(id).is_some())) else { return Ok(None) };
        let written = time.map_or(0, |time| i64::try_from(time.as_nanosecond()).unwrap_or(0));
        Ok(Some(Summary { conversation, title: text(1)?.map(Clean::from), folder, parent, written }))
    })?;
    chats.filter_map(Result::transpose).collect()
}
