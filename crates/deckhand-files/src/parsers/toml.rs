//! What `toml_edit` doesn't do: reading a file of another program's that has things in it which must not be read,
//! or that isn't quite TOML.

use sha2::{Digest, Sha256};
use std::collections::HashSet;
use toml_edit::{DocumentMut, Item, Key, TableLike, TomlError};

/// Parses a file of Deckhand's own, such as `plugin.toml`. A text with a NUL in it is refused, also an escaped
/// one: what it names would end there for the system.
pub fn parse(text: &str) -> Result<DocumentMut, String> {
    let document: DocumentMut = text.parse().map_err(|error: TomlError| error.to_string())?;
    if has_nul(document.as_item()) { Err("a text with a NUL character in it".into()) } else { Ok(document) }
}

fn has_nul(item: &Item) -> bool {
    let in_table = |table: &dyn toml_edit::TableLike| table.iter().any(|(key, item)| key.contains('\0') || has_nul(item));
    let in_value = |value: &toml_edit::Value| has_nul(&Item::Value(value.clone()));
    match item {
        Item::None => false,
        Item::Value(toml_edit::Value::String(text)) => text.value().contains('\0'),
        Item::Value(toml_edit::Value::Array(array)) => array.iter().any(in_value),
        Item::Value(toml_edit::Value::InlineTable(table)) => in_table(table),
        Item::Value(_) => false,
        Item::Table(table) => in_table(table),
        Item::ArrayOfTables(tables) => tables.iter().any(|table| in_table(table)),
    }
}

/// `text` as a TOML string, on one line.
pub fn quote(text: &str) -> String {
    let mut out = String::from("\"");
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_ascii_control() => out.push_str(&format!("\\u{:04X}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// A header or a `key = value`, with all its lines.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Statement<'a> {
    Header(&'a str),
    Entry(&'a str),
}

/// What is open at the end of a line.
#[derive(Clone, Copy, Default)]
struct Open {
    brackets: usize,
    /// In a string of several lines: its quote.
    text: Option<u8>,
}

impl Open {
    fn after(mut self, line: &str) -> Self {
        let bytes = line.as_bytes();
        let mut at = 0;
        while at < bytes.len() {
            let c = bytes[at];
            let is_triple = |quote: u8| bytes[at..].starts_with(&[quote; 3]);
            match self.text {
                Some(b'"') if c == b'\\' => at += 2,
                Some(quote) if is_triple(quote) => {
                    self.text = None;
                    // up to two more quotes are the text's own
                    at += bytes[at..].iter().take(5).take_while(|c| **c == quote).count();
                }
                Some(_) => at += 1,
                None => match c {
                    b'"' | b'\'' if is_triple(c) => {
                        self.text = Some(c);
                        at += 3;
                    }
                    b'"' | b'\'' => at = after_string(bytes, at + 1, c),
                    b'#' => return self,
                    _ => {
                        self.brackets = match c {
                            b'[' | b'{' => self.brackets + 1,
                            b']' | b'}' => self.brackets.saturating_sub(1),
                            _ => self.brackets,
                        };
                        at += 1;
                    }
                },
            }
        }
        self
    }

    fn is_nothing(self) -> bool {
        self.brackets == 0 && self.text.is_none()
    }
}

fn after_string(bytes: &[u8], mut at: usize, quote: u8) -> usize {
    while at < bytes.len() && bytes[at] != quote {
        at += if quote == b'"' && bytes[at] == b'\\' { 2 } else { 1 };
    }
    at + 1
}

/// The statements of a text, without its comments and empty lines. A line that isn't TOML is one too.
fn statements(text: &str) -> impl Iterator<Item = Statement<'_>> {
    let mut rest = text.strip_prefix('\u{feff}').unwrap_or(text);
    std::iter::from_fn(move || {
        loop {
            let first = rest.split_inclusive('\n').next()?;
            let is_header = first.trim_start().starts_with('[');
            let mut open = Open::default();
            let mut end = 0;
            for line in rest.split_inclusive('\n') {
                end += line.len();
                open = open.after(line);
                if is_header || open.is_nothing() {
                    break;
                }
            }
            let statement;
            (statement, rest) = rest.split_at(end);
            let statement = statement.trim();
            if !statement.is_empty() && !statement.starts_with('#') {
                return Some(if is_header { Statement::Header(statement) } else { Statement::Entry(statement) });
            }
        }
    })
}

/// The keys of a header line.
fn header(line: &str) -> Option<Vec<Key>> {
    let document: DocumentMut = line.parse().ok()?;
    let mut keys = Vec::new();
    let mut item = document.as_item();
    loop {
        let table: &dyn TableLike = match item {
            Item::ArrayOfTables(tables) => tables.get(0)?,
            item => item.as_table_like()?,
        };
        let Some((name, _)) = table.iter().next() else { return Some(keys) };
        let (key, inner) = table.get_key_value(name)?;
        keys.push(key.clone());
        item = inner;
    }
}

fn is_plain(name: &str) -> bool {
    (1..=128).contains(&name.len()) && !name.starts_with('-') && name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
}

/// The names of the tables `[parent.NAME]` of a file, and nothing else of it: a table's keys may hold secrets, and
/// none of them is even parsed. A name has up to 128 letters, digits, `_` and `-`, and starts with none of the
/// last. One that only has tables below it, or a `parent` in quotes, isn't one for Codex either.
pub fn table_names(text: &str, parent: &str) -> Vec<String> {
    let mut names = Vec::new();
    let mut known = HashSet::new();
    for statement in statements(text) {
        if let Statement::Header(line) = statement
            && !line.starts_with("[[")
            && let Some([first, name]) = header(line).as_deref()
            && first.display_repr() == parent
            && is_plain(name)
            && known.insert(name.get().to_owned())
        {
            names.push(name.get().to_owned());
        }
    }
    names
}

/// A hash of a file that changes when the user changes something in it, and not when the program that it belongs
/// to does: `is_own` says of a table's keys and a key in it whether the program writes it by itself. It gets them as
/// they are written, with their quotes: `["projects"]` isn't the table that Codex writes. Comments and empty lines
/// don't count.
pub fn digest(text: &str, is_own: impl Fn(&[String], &str) -> bool) -> [u8; 32] {
    let mut hash = Sha256::new();
    let mut table: Vec<String> = Vec::new();
    let mut unsaid = None; // a header counts with the first key below it
    for statement in statements(text) {
        match statement {
            Statement::Header(line) => {
                table = header(line).unwrap_or_default().iter().map(|key| key.display_repr().into_owned()).collect();
                unsaid = Some(line);
            }
            Statement::Entry(entry) => {
                let key = entry.split('=').next().unwrap_or_default().trim();
                if is_own(&table, key) {
                    continue;
                }
                for part in unsaid.take().into_iter().chain([entry]) {
                    // (its length keeps two parts from being taken for one)
                    hash.update((part.len() as u64).to_le_bytes());
                    hash.update(part);
                }
            }
        }
    }
    hash.finalize().into()
}

/// The keys before the first table, for a file that another program reads less strictly: a value without quotes
/// is taken as a text, and what comes after the first table may be anything. `None` if a value never ends or has a NUL
/// written in it, like in [`parse`].
pub fn root_values(text: &str) -> Option<Vec<(String, toml_edit::Value)>> {
    let text = text.replace('\0', "").replace("\r\n", "\n").replace('\r', "\n");
    let mut values = Vec::new();
    for statement in statements(&text) {
        let Statement::Entry(entry) = statement else { break };
        let Some((key, value)) = entry.split_once('=') else { continue };
        let (key, value) = (key.trim(), value.trim());
        match entry.parse::<DocumentMut>() {
            Ok(document) if has_nul(document.as_item()) => return None,
            Ok(mut document) => values.extend(document.remove(key).and_then(|item| item.into_value().ok()).map(|value| (key.to_owned(), value))),
            Err(_) if value.starts_with(['"', '\'', '[', '{']) => return None,
            Err(_) => values.push((key.to_owned(), value.split('#').next().unwrap_or_default().trim().into())),
        }
    }
    Some(values)
}
