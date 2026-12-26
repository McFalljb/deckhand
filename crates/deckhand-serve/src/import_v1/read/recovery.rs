//! `recovery/*.djr`: text that was typed and not saved when Deckhand ended. Each file is one document's, from one run: the same
//! file can have several, and each may be the only copy of what is in it.

use std::path::Path;

use deckhand_files::read::Links;
use serde_json::Value;

use super::fields::{At, stored};
use super::{Entry, Found, MIB, Not, Unread, bytes, each, versioned};

/// (v1 keeps 64 MiB in all, and reads one of four times that)
const MOST: usize = 256 * MIB;

#[derive(Clone, Debug, PartialEq)]
pub struct Unsaved {
    pub of: Document,
    /// With every change that was written down whole.
    pub text: String,
    pub revision: i64,
}

stored! {
    struct Document {
        path: String,
        dev: i64,
        ino: i64,
        /// Of the file that was changed. If it is another by now, the user is asked before one replaces the other.
        base_sha256: String,
        base_size: i64,
        created: i64,
    }
    struct Record {
        rev: i64,
        snap: Option<String>,
        ops: Vec<Option<Vec<Value>>>,
    }
}

/// Those of every document, by the names of their files. v1 deletes one that it can't read, or that is two weeks old. Here it is
/// named, with why.
pub fn read(data: &Path) -> Found<Vec<Entry<Unsaved>>> {
    each(&data.join("recovery"), |name| name.ends_with(".djr"), |file, at| one(&bytes(file, Links::Refuse, MOST)?, at))
}

fn one(file: &[u8], at: &mut At) -> Result<Unsaved, Not> {
    let mut lines = file.split(|byte| *byte == b'\n');
    let of: Document = versioned(lines.next().unwrap_or_default(), ("v", Some(1)), at)?;
    if of.path.is_empty() {
        return Err(Not::Readable("it doesn't say whose text it is".into()));
    }
    let mut found: Option<Unsaved> = None;
    for (number, line) in lines.enumerate().filter(|(_, line)| !line.is_empty()) {
        // as in v1, nothing counts from the first one on that isn't whole
        let Some((text, revision)) = after(found.as_ref().map(|found| &*found.text), line) else {
            at.within(format_args!("line {}", number + 2), |at| at.lose("it isn't whole, so it and all changes after it are missing"));
            break;
        };
        found = Some(Unsaved { of: of.clone(), text, revision });
    }
    found.ok_or_else(|| Not::Readable("there is no whole text in it".into()))
}

/// The text after one more line.
fn after(text: Option<&str>, line: &[u8]) -> Option<(String, i64)> {
    let line = std::str::from_utf8(line).ok()?;
    let (body, sum) = line.strip_suffix('}')?.rsplit_once(",\"crc\":")?;
    if sum.parse() != Ok(crc32(body.as_bytes())) {
        return None;
    }
    let mut at = At::default();
    let Record { rev, snap, ops } = versioned(format!("{body}}}").as_bytes(), ("v", None), &mut at).ok()?;
    if !at.lost.is_empty() {
        return None;
    }
    if let Some(text) = snap {
        return Some((text, rev));
    }
    let mut text = text?.to_owned();
    // each change says where it is in the text before all of them, so the last one goes first
    let mut before = text.len();
    for change in ops.iter().rev() {
        let [from, gone, new] = change.as_deref()? else { return None };
        let (from, gone, new) = (usize::try_from(from.as_u64()?).ok()?, usize::try_from(gone.as_u64()?).ok()?, new.as_str()?);
        let to = from.checked_add(gone).filter(|to| *to <= before)?;
        text.get(from..to)?;
        text.replace_range(from..to, new);
        before = from;
    }
    Some((text, rev))
}

/// The one that zip files have, too.
fn crc32(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(!0, |sum, byte| (0..8).fold(sum ^ u32::from(*byte), |sum, _| sum >> 1 ^ (0xEDB8_8320 & (sum & 1).wrapping_neg())))
}

impl Unread for Unsaved {}
