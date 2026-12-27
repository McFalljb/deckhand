//! The head of a skill's or a profile's file: what it says, and how one thing in it is changed.
//!
//! **The file is the user's.** Whoever changes a field ([`Head::with`]) changes that field's lines alone: all others stay byte for byte, with
//! their order, comments, quotes and line ends, also those that nobody here knows. What says the same already isn't written again.
//!
//! **What can't be read is never read as if nothing had been said.** A field that is there twice, or isn't of its kind, is an error, and
//! whoever reads it gives less for it: a file whose scope can't be read is offered to nobody (`scope`), and a mode that can't be read only reads.

use std::ops::Range;

use deckhand_files::parsers::frontmatter::{self, BlankFirst, Split};
use deckhand_protocol::{
    command::library::{ProfileFields, SkillStatus},
    id::SkillId,
    number::Count,
    text::{HarnessId, Line},
    which::{OrAll, TheseHarnesses, TheseTools},
};

use super::scope::{self, Scope};
use crate::model::place::Place;

/// The names that a field has in a head, in whatever case. It is written by the first, unless it stands there already.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Field(pub &'static [&'static str]);
impl Field {
    pub const NAME: Self = Self(&["name"]);
    pub const DESCRIPTION: Self = Self(&["description"]);
    // ---- a skill's
    pub const VERSION: Self = Self(&["version"]);
    pub const STATUS: Self = Self(&["status"]);
    pub const CREATED_BY: Self = Self(&["created_by"]);
    pub const LOCKED: Self = Self(&["locked"]);
    pub const PINNED: Self = Self(&["pinned"]);
    pub const EVIDENCE: Self = Self(&["evidence"]);
    pub const ATLAS_MAY_CHANGE: Self = Self(&["allow_atlas_patches"]);
    pub const SCOPE_FOLDERS: Self = Self(&["scope_projects"]);
    pub const SCOPE_HARNESSES: Self = Self(&["scope_harnesses"]);
    pub const SCOPE_MODELS: Self = Self(&["scope_models"]);
    // ---- a profile's
    pub const MODE: Self = Self(&["mode"]);
    pub const MODEL: Self = Self(&["model"]);
    pub const THINKING: Self = Self(&["thinking"]);
    pub const FALLBACK_MODELS: Self = Self(&["fallbackModels", "fallback_models"]);
    pub const OTHER_PROVIDER: Self = Self(&["crossProvider", "cross_provider"]);
    pub const TOOLS: Self = Self(&["tools"]);
    pub const WITHOUT_TOOLS: Self = Self(&["excludeTools", "exclude_tools"]);
    pub const SKILLS: Self = Self(&["skills"]);
    pub const MCP_SERVERS: Self = Self(&["mcpServers", "mcp_servers"]);
    pub const HARNESSES: Self = Self(&["harnesses"]);
    pub const FOLDERS: Self = Self(&["projects"]);
    pub const BACKGROUND: Self = Self(&["async"]);
    pub const TIMEOUT_MS: Self = Self(&["timeoutMs", "timeout_ms"]);
    pub const MAY_START_AGENTS: Self = Self(&["mayStartAgents", "may_start_agents"]);

    fn is(self, key: &str) -> bool {
        self.0.iter().any(|name| name.eq_ignore_ascii_case(key))
    }
}
/// What a field is set to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Value {
    /// Words of somebody, on several lines if they have some.
    Text(String),
    /// `true`, a number or a word that Deckhand knows.
    Plain(String),
    /// `[a, b]`.
    List(Vec<String>),
    /// `a, b`: how a skill says its scope.
    Names(Vec<String>),
}

/// Which file it is of.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Of {
    /// It has to have a head.
    Skill,
    /// It can be text alone, and then a first line across the page is no head.
    Profile,
}
pub struct Head<'a> {
    raw: &'a str,
    block: Option<Block<'a>>,
}
struct Block<'a> {
    /// The first fence, and what may stand before it.
    before: &'a str,
    /// Each line between the two, with its end.
    lines: Vec<&'a str>,
    /// The same without their ends.
    plain: Vec<&'a str>,
    entries: Vec<Entry>,
    /// Lines that say nothing: no comment, and in no entry.
    strays: Vec<usize>,
    fence: &'a str,
    body: &'a str,
}
/// A key, and the lines that belong to it.
struct Entry {
    key: String,
    lines: Range<usize>,
}

impl<'a> Head<'a> {
    /// An error: what the user has to mend before anybody can read it.
    pub fn read(raw: &'a str, of: Of) -> Result<Self, &'static str> {
        let blank = if of == Of::Skill { BlankFirst::Block } else { BlankFirst::Rule };
        let (header, front, body) = match frontmatter::split(raw, blank) {
            Split::None if of == Of::Profile => return Ok(Self { raw, block: None }),
            Split::None => return Err("It has no head. It has to begin with a line `---`, and its name and description after that."),
            Split::Unclosed { .. } => return Err("Its head never ends. A line `---` has to come after it."),
            Split::Closed { header, front, body } => (header, front, body),
        };
        let fence = header.strip_suffix('\n').unwrap_or(header).rfind('\n').map_or(0, |at| at + 1);
        let lines = front.split_inclusive('\n').collect();
        let mut block = Block { before: &header[..fence - front.len()], lines, plain: frontmatter::lines(front), entries: vec![], strays: vec![], fence: &header[fence..], body };
        block.finds_entries();
        // (comments alone are a head that says nothing)
        if of == Of::Profile && block.entries.is_empty() && !block.strays.is_empty() {
            return Err("There is no `key: value` in its head.");
        }
        Ok(Self { raw, block: Some(block) })
    }
    /// What comes after the head.
    pub fn body(&self) -> &'a str {
        self.block.as_ref().map_or(self.raw, |block| block.body)
    }
    /// The first line that says nothing, if there is one.
    pub fn stray(&self) -> Option<&'a str> {
        let block = self.block.as_ref()?;
        block.strays.first().map(|at| block.plain[*at])
    }

    /// `None`: it isn't there.
    fn one(&self, field: Field) -> Result<Option<(&Block<'a>, &Entry)>, String> {
        let Some(block) = &self.block else { return Ok(None) };
        let mut its = block.entries.iter().filter(|entry| field.is(&entry.key));
        match (its.next(), its.next()) {
            (_, Some(_)) => Err(format!("`{}` is there twice", field.0[0])),
            (one, None) => Ok(one.map(|entry| (block, entry))),
        }
    }
    /// Words, on several lines if they are written so.
    pub fn text(&self, field: Field) -> Result<Option<String>, String> {
        self.one(field)?.map(|(block, entry)| block.text(entry).ok_or_else(|| format!("`{}` is a list, and has to be one value", field.0[0]))).transpose()
    }
    /// The same, in small letters.
    fn word(&self, field: Field) -> Result<Option<String>, String> {
        Ok(self.text(field)?.map(|word| word.trim().to_lowercase()).filter(|word| !word.is_empty()))
    }
    fn yes(&self, field: Field) -> Result<Option<bool>, String> {
        let Some(word) = self.word(field)? else { return Ok(None) };
        frontmatter::parse_bool(&word).map(Some).ok_or_else(|| format!("`{}` has to be true or false", field.0[0]))
    }
    /// **All of it, or an error:** one that is left out can be a tool that nobody may have. An empty list isn't none: `None`.
    pub fn list(&self, field: Field) -> Result<Option<Vec<String>>, String> {
        let Some((block, entry)) = self.one(field)? else { return Ok(None) };
        let list = block.list(entry).filter(|_| !block.has_stray_after(entry));
        list.map(Some).ok_or_else(|| format!("`{}` is no list that can be read: write `[a, b]`, or each on a line of its own that begins with `- `", field.0[0]))
    }
    /// Whether a line follows it that says nothing by itself, and may have been a part of it.
    pub fn has_stray_after(&self, field: Field) -> bool {
        self.one(field).is_ok_and(|one| one.is_some_and(|(block, entry)| block.has_stray_after(entry)))
    }
    /// What stands behind the key, if that is all there is of it.
    pub fn one_line(&self, field: Field) -> Result<Option<String>, String> {
        let Some((block, entry)) = self.one(field)? else { return Ok(None) };
        if block.rest(entry).next().is_some() || block.has_stray_after(entry) {
            return Err(format!("`{}` has to be on one line", field.0[0]));
        }
        Ok(Some(frontmatter::unquote(block.value(entry))))
    }
    /// Whether any field begins with this, which isn't one of these.
    pub fn others(&self, prefix: &str, known: &[Field]) -> Option<&str> {
        let entries = self.block.iter().flat_map(|block| &block.entries);
        entries.map(|entry| &*entry.key).find(|key| key.starts_with(prefix) && !known.iter().any(|field| field.is(key)))
    }

    /// The whole file with this field so, or without it.
    pub fn with(&self, field: Field, value: Option<&Value>) -> String {
        let Some(block) = &self.block else {
            let Some(value) = value else { return self.raw.into() };
            let text = self.raw.trim_start_matches('\u{feff}');
            let (mark, end) = (&self.raw[..self.raw.len() - text.len()], if text.contains("\r\n") { "\r\n" } else { "\n" });
            let lines: String = value.written(field.0[0], "").iter().map(|line| format!("{line}{end}")).collect();
            return format!("{mark}---{end}{lines}---{end}{end}{text}");
        };
        let its: Vec<_> = block.entries.iter().filter(|entry| field.is(&entry.key)).collect();
        if its.len() < 2 && its.first().map(|entry| block.says(entry, value)).unwrap_or(value.is_none()) {
            return self.raw.into();
        }
        let end = |line: &str| if line.ends_with("\r\n") { "\r\n" } else { "\n" };
        let mut out = String::from(block.before);
        let writes = |out: &mut String, key: &str, comment: &str, end: &str, value: &Value| {
            value.written(key, comment).iter().for_each(|line| {
                out.push_str(line);
                out.push_str(end);
            });
        };
        let mut value = value;
        let mut at = 0;
        while at < block.lines.len() {
            let Some(entry) = its.iter().find(|entry| entry.lines.start == at) else {
                out.push_str(block.lines[at]);
                at += 1;
                continue;
            };
            // (behind a text of several lines, one with spaces before it would be a part of that: of the new one, or of what is before this if it goes)
            let to_margin = value.as_ref().is_none_or(|value| value.is_block());
            let kept: Vec<_> = block.comments_in(entry).map(|at| block.lines[at]).collect();
            kept.iter().filter(|_| to_margin).for_each(|comment| out.push_str(comment.trim_start_matches([' ', '\t'])));
            if let Some(value) = value.take() {
                let (key, _) = block.plain[at].split_once(':').expect("an entry has one");
                writes(&mut out, key, comment(block.value(entry)), end(block.lines[at]), value);
            }
            kept.iter().filter(|_| !to_margin).for_each(|comment| out.push_str(comment));
            at = entry.lines.end;
        }
        // (an empty line right behind the first fence would make a text of all of it: `BlankFirst::Rule`)
        if block.plain.first().is_some_and(|line| !line.trim().is_empty()) {
            let from = block.before.len();
            let blank: usize = out[from..].split_inclusive('\n').take_while(|line| line.trim().is_empty()).map(str::len).sum();
            out.replace_range(from..from + blank, "");
        }
        if let Some(value) = value {
            writes(&mut out, field.0[0], "", end(block.before), value);
        }
        out + block.fence + block.body
    }
    /// The whole file for somebody who isn't to hear all that this field names: it says `value` in its place. **No comment of the head is told
    /// then, and no line that says nothing:** they can name the same.
    pub fn retold(&self, field: Field, value: &Value) -> String {
        let Some(block) = &self.block else { return self.raw.into() };
        let mut out = String::from(block.before);
        for entry in &block.entries {
            let is_text = block.block_text(entry).is_some();
            for at in entry.lines.clone() {
                let (line, is_first) = (block.plain[at], at == entry.lines.start);
                let end = &block.lines[at][line.len()..];
                if field.is(&entry.key) {
                    let lines = if is_first { value.written(field.0[0], "") } else { vec![] };
                    lines.iter().for_each(|line| out.extend([line.as_str(), end]));
                } else if is_text && !is_first || line.trim().is_empty() {
                    out.extend([line, end]);
                } else if !is_comment(line) {
                    let value = if is_first { value_at(line) } else { line.trim().trim_start_matches("- ") };
                    let line = line.trim_end();
                    out.extend([line.strip_suffix(comment(value)).unwrap_or(line), end]);
                }
            }
        }
        out + block.fence + block.body
    }
    /// The whole file with this body in place of what came after the head, which stays byte for byte.
    pub fn with_body(&self, body: &str) -> String {
        let Some(block) = &self.block else { return body.into() };
        let end = if block.before.ends_with("\r\n") { "\r\n" } else { "\n" };
        let body = body.trim();
        let header_len = self.raw.len() - block.body.len();
        let mut out = String::from(&self.raw[..header_len]);
        if !out.ends_with('\n') {
            out.push_str(end);
        }
        if !body.is_empty() {
            out.push_str(end);
            out.push_str(body);
            out.push_str(end);
        }
        out
    }
    /// The whole file without fields that begin with `prefix` and aren't among `known`.
    pub fn without_prefix(&self, prefix: &str, known: &[Field]) -> String {
        let Some(block) = &self.block else { return self.raw.into() };
        let drop: Vec<_> = block.entries.iter().filter(|entry| entry.key.starts_with(prefix) && !known.iter().any(|field| field.is(&entry.key))).collect();
        if drop.is_empty() {
            return self.raw.into();
        }
        let mut out = String::from(block.before);
        let mut at = 0;
        while at < block.lines.len() {
            let Some(entry) = drop.iter().find(|entry| entry.lines.start == at) else {
                out.push_str(block.lines[at]);
                at += 1;
                continue;
            };
            block.comments_in(entry).for_each(|at| out.push_str(block.lines[at].trim_start_matches([' ', '\t'])));
            at = entry.lines.end;
        }
        out + block.fence + block.body
    }
    /// Clean harness-facing skill export: `name`, `description`, and — ONLY for user-owned skills (`keep_extra`) —
    /// non-Deckhand extra frontmatter entries verbatim, stripping all Deckhand-internal fields.
    /// Agent-authored skills (`keep_extra == false`) NEVER export extra frontmatter such as `hooks` or `allowed-tools`.
    /// (v1: `skills.odin:439-461`)
    pub fn export_skill_markdown(&self, slug: &str, description: &str, keep_extra: bool) -> String {
        const INTERNAL: [Field; 12] = [
            Field::NAME,
            Field::DESCRIPTION,
            Field::VERSION,
            Field::STATUS,
            Field::CREATED_BY,
            Field::LOCKED,
            Field::PINNED,
            Field::EVIDENCE,
            Field::ATLAS_MAY_CHANGE,
            Field::SCOPE_FOLDERS,
            Field::SCOPE_HARNESSES,
            Field::SCOPE_MODELS,
        ];
        let mut out = format!("---\nname: {slug}\n");
        let desc = Value::Text(description.to_owned());
        for line in desc.written("description", "") {
            out.push_str(&line);
            out.push('\n');
        }
        if keep_extra && let Some(block) = &self.block {
            for entry in &block.entries {
                if INTERNAL.iter().any(|field| field.is(&entry.key)) || entry.key.starts_with("scope_") {
                    continue;
                }
                for at in entry.lines.clone() {
                    let line = block.plain[at];
                    if !line.trim().is_empty() {
                        out.push_str(line);
                        out.push('\n');
                    }
                }
            }
        }
        out.push_str("---\n\n");
        let body = self.body().trim();
        if !body.is_empty() {
            out.push_str(body);
            out.push('\n');
        }
        out
    }
    /// Harness-specific optional profile fields (`isolation`, `permissionMode`) parsed strictly from known scalar lines.
    /// (v1: `subagent_export.odin:236-292`)
    pub fn profile_extra_fields(&self) -> (Option<String>, Option<String>) {
        const ISOLATION: Field = Field(&["isolation"]);
        const PERMISSION_MODE: Field = Field(&["permissionMode", "permission_mode"]);
        const ALLOWED_MODES: [&str; 6] = ["default", "acceptEdits", "dontAsk", "bypassPermissions", "plan", "auto"];
        let isolation = self.one_line(ISOLATION).ok().flatten().map(|raw| raw.trim().to_ascii_lowercase()).filter(|val| is_name(val));
        let permission_mode = self.one_line(PERMISSION_MODE).ok().flatten().map(|raw| raw.trim().to_owned()).filter(|val| ALLOWED_MODES.contains(&val.as_str()));
        (isolation, permission_mode)
    }
}

impl<'a> Block<'a> {
    fn finds_entries(&mut self) {
        let mut at = 0;
        while at < self.plain.len() {
            if let Some(key) = frontmatter::key(self.plain[at]) {
                let end = self.end_of(at);
                self.entries.push(Entry { key: key.to_ascii_lowercase(), lines: at..end });
                at = end;
                continue;
            }
            if !is_comment(self.plain[at]) {
                self.strays.push(at);
            }
            at += 1;
        }
    }
    /// The line behind all that belongs to the entry at `at`. Empty lines and comments at its end don't.
    fn end_of(&self, at: usize) -> usize {
        let value = value_at(self.plain[at]);
        if let Some((_, end)) = frontmatter::block_text(value, &self.plain, at + 1) {
            let blank = self.plain[at + 1..end].iter().rev().take_while(|line| line.trim().is_empty()).count();
            return end - blank;
        }
        let nothing = frontmatter::without_comment(value).is_empty();
        let entry = frontmatter::after_entry(&self.plain, at, if nothing { "" } else { value });
        let list = if nothing { frontmatter::block_list(&self.plain, at + 1) } else { (vec![], 0) };
        let trailing = |end: usize| self.plain[at + 1..end].iter().rev().take_while(|line| is_comment(line)).count();
        if list.0.is_empty() { entry } else { entry.max(list.1 - trailing(list.1)) }
    }
    fn value(&self, entry: &Entry) -> &'a str {
        value_at(self.plain[entry.lines.start])
    }
    /// The lines after its first that say something.
    fn rest(&self, entry: &Entry) -> impl Iterator<Item = &'a str> {
        self.plain[entry.lines.start + 1..entry.lines.end].iter().copied().filter(|line| !is_comment(line))
    }
    fn has_stray_after(&self, entry: &Entry) -> bool {
        let next = self.entries.iter().map(|other| other.lines.start).find(|start| *start >= entry.lines.end).unwrap_or(self.plain.len());
        self.strays.iter().any(|at| (entry.lines.end..next).contains(at))
    }
    fn block_text(&self, entry: &Entry) -> Option<String> {
        frontmatter::block_text(self.value(entry), &self.plain, entry.lines.start + 1).map(|(text, _)| text)
    }
    /// `None`: it is a list.
    fn text(&self, entry: &Entry) -> Option<String> {
        if let Some(text) = self.block_text(entry) {
            return Some(text);
        }
        if self.rest(entry).any(|line| line.trim_start().starts_with("- ") || line.trim() == "-") {
            return None;
        }
        // (what goes on in the next lines, further in, is the same value, and a comment behind any of them isn't)
        let first = frontmatter::unquote(self.value(entry));
        Some(self.rest(entry).fold(first, |all, line| [all.trim(), frontmatter::without_comment(line)].join(" ").trim().into()))
    }
    /// `None`: there is something in it that is none of its items, so nobody can tell what they are.
    fn list(&self, entry: &Entry) -> Option<Vec<String>> {
        let value = self.value(entry);
        if frontmatter::without_comment(value).is_empty() {
            return self.rest(entry).map(|line| frontmatter::whole_item(line.trim_start().strip_prefix("- ")?)).collect();
        }
        frontmatter::whole_list(value).filter(|_| self.rest(entry).next().is_none())
    }
    /// Whether it says this already.
    fn says(&self, entry: &Entry, value: Option<&Value>) -> bool {
        match value {
            None => false,
            Some(Value::Text(text) | Value::Plain(text)) => self.text(entry).as_ref() == Some(text),
            Some(Value::List(list)) => self.list(entry).as_ref() == Some(list),
            Some(Value::Names(names)) => self.rest(entry).next().is_none() && scope::names(&frontmatter::unquote(self.value(entry))) == *names,
        }
    }
    /// Comments and empty lines among those of an entry. In a text there are none.
    fn comments_in(&self, entry: &Entry) -> impl Iterator<Item = usize> {
        let is_text = self.block_text(entry).is_some();
        (entry.lines.start + 1..entry.lines.end).filter(move |at| !is_text && is_comment(self.plain[*at]))
    }
}
/// (or nothing)
fn is_comment(line: &str) -> bool {
    line.trim().is_empty() || line.trim_start().starts_with('#')
}
fn value_at(line: &str) -> &str {
    line.split_once(':').map_or("", |(_, value)| value.trim())
}
/// The comment behind a value, with the spaces before it.
fn comment(value: &str) -> &str {
    let value = value.trim();
    &value[frontmatter::without_comment(value).len()..]
}

impl Value {
    fn is_block(&self) -> bool {
        matches!(self, Self::Text(text) if text.contains('\n'))
    }
    /// Its lines, without their ends. `comment`: with the spaces before it, or nothing.
    fn written(&self, key: &str, comment: &str) -> Vec<String> {
        let space = if comment.is_empty() || comment.starts_with([' ', '\t']) { "" } else { " " };
        let one = |value: &str| vec![format!("{key}: {value}{space}{comment}")];
        match self {
            Self::Text(text) if self.is_block() => {
                let block = frontmatter::block(key, text);
                let mut lines: Vec<String> = block.strip_suffix('\n').unwrap_or(&block).split('\n').map(Into::into).collect();
                lines[0] += &format!("{space}{comment}");
                lines
            }
            Self::Text(text) => one(&frontmatter::scalar(text)),
            Self::Plain(word) => one(word),
            Self::Names(names) => {
                let names = names.join(", ");
                let is_plain = !names.contains(['#', '"', '\'', '\\']) && names.trim() == names && !names.is_empty();
                one(&if is_plain { names } else { frontmatter::quote(&names) })
            }
            Self::List(items) => one(&format!("[{}]", items.iter().map(|item| frontmatter::scalar(item)).collect::<Vec<_>>().join(", "))),
        }
    }
}

// ---- what the two kinds of files say

/// Whether somebody locked this file, also if nobody can read the rest of its head. (v1: `skill_raw_frontmatter_is_locked`)
pub fn is_locked(raw: &str) -> bool {
    let (Split::Closed { front, .. } | Split::Unclosed { front }) = frontmatter::split(raw, BlankFirst::Block) else { return false };
    // (whatever quotes there are, a pair or not: when in doubt it is locked)
    let bare = |key: &str| key.trim().trim_matches(['"', '\'']).trim().eq_ignore_ascii_case("locked");
    let says = |line: &str| line.split_once(':').is_some_and(|(key, value)| bare(key) && is_true(value));
    front.lines().any(says)
}
fn is_true(value: &str) -> bool {
    let bare = frontmatter::unquote(value);
    bare.trim_matches(['"', '\'']).trim().eq_ignore_ascii_case("true")
}
/// What a skill's folder and a profile's file may be called.
pub fn is_name(name: &str) -> bool {
    let is_sign = |c: u8| c.is_ascii_lowercase() || c.is_ascii_digit();
    let bytes = name.as_bytes();
    (1..=NAME_MAX).contains(&bytes.len()) && is_sign(bytes[0]) && bytes.iter().all(|c| is_sign(*c) || matches!(c, b'_' | b'-'))
}
const NAME_MAX: usize = 64;

/// What a `SKILL.md` says of itself. Its name is its folder's.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillSays {
    pub description: String,
    pub version: u32,
    pub status: SkillStatus,
    pub by_agent: bool,
    pub locked: bool,
    pub pinned: bool,
    pub atlas_may_change: bool,
    pub evidence: String,
    /// An error: why nobody is offered it.
    pub scope: Result<Scope, String>,
}
impl SkillSays {
    /// `home`: what `~` is.
    pub fn read(raw: &str, home: &Place) -> Self {
        let head = match Head::read(raw, Of::Skill) {
            Ok(head) => head,
            Err(why) => {
                let (description, evidence) = Default::default();
                return Self { description, version: 1, status: SkillStatus::Draft, by_agent: false, locked: is_locked(raw), pinned: false, atlas_may_change: false, evidence, scope: Err(why.into()) };
            }
        };
        let words = |field| head.text(field).ok().flatten().unwrap_or_default();
        let is = |field| head.yes(field).ok().flatten();
        let by_agent = head.word(Field::CREATED_BY).ok().flatten().is_some_and(|by| by == "agent");
        // (one that nobody knows is no skill that is ready)
        let status = match head.word(Field::STATUS).as_ref().map(Option::as_deref) {
            Ok(None | Some("active")) => SkillStatus::Active,
            Ok(Some("stale")) => SkillStatus::Stale,
            Ok(Some("archived")) => SkillStatus::Archived,
            _ => SkillStatus::Draft,
        };
        Self {
            description: words(Field::DESCRIPTION),
            version: words(Field::VERSION).parse().ok().filter(|version| *version > 0).unwrap_or(1),
            status,
            by_agent,
            locked: is(Field::LOCKED).unwrap_or_else(|| is_locked(raw)),
            pinned: is(Field::PINNED) == Some(true),
            atlas_may_change: is(Field::ATLAS_MAY_CHANGE).unwrap_or(by_agent),
            evidence: words(Field::EVIDENCE),
            scope: Scope::of_a_skill(&head, home),
        }
    }
}

/// What a profile's file says. `fields` has all but where it is offered, which is `scope`.
#[derive(Debug, Clone, PartialEq)]
pub struct ProfileSays {
    pub fields: ProfileFields,
    /// What its head calls it, if that isn't its file's name.
    pub title: Option<Line>,
    /// An error: why nobody is offered it.
    pub scope: Result<Scope, String>,
    /// What else in it can't be read.
    pub problems: Vec<String>,
}
pub const READS: &str = "read-only";
pub const WRITES: &str = "writer";
/// (v1: `subagent_thinking_valid`)
const THINKING: [&str; 7] = ["off", "minimal", "low", "medium", "high", "xhigh", "max"];

impl ProfileSays {
    pub fn read(raw: &str, role: &str, home: &Place) -> Self {
        let line = |text: &str| Line::cleaned(text);
        let reads = || Some(line(READS));
        let head = match Head::read(raw, Of::Profile) {
            Ok(head) => head,
            Err(why) => return Self { fields: ProfileFields { mode: reads(), ..ProfileFields::default() }, title: None, scope: Err(why.into()), problems: vec![why.into()] },
        };
        let mut problems = vec![];
        let mut says = |why: String| problems.push(why);
        let mut words = |field| head.text(field).unwrap_or_else(|why| (says(why), None).1).filter(|text| !text.trim().is_empty()).map(|text| line(&text));
        let (name, description, model) = (words(Field::NAME), words(Field::DESCRIPTION), words(Field::MODEL));
        // **One that can't be read may only read.**
        let mode = match head.text(Field::MODE).map(|word| word.map(|it| it.trim().to_lowercase())) {
            Ok(None) => None,
            Ok(Some(mode)) if mode == WRITES => Some(line(WRITES)),
            Ok(Some(mode)) if [READS, "readonly"].contains(&&*mode) => reads(),
            Ok(Some(mode)) => (says(format!("`mode` is {mode}, and has to be {WRITES} or {READS}: it only reads")), reads()).1,
            Err(why) => (says(format!("{why}: it only reads")), reads()).1,
        };
        let thinking = match head.word(Field::THINKING) {
            Ok(Some(level)) if !THINKING.contains(&&*level) => (says(format!("`thinking` is {level}, and has to be one of: {}", THINKING.join(", "))), None).1,
            Ok(level) => level.map(|level| line(&level)),
            Err(why) => (says(why), None).1,
        };
        let mut yes = |field| head.yes(field).unwrap_or_else(|why| (says(why), None).1);
        let (other_provider, background, may_start_agents) = (yes(Field::OTHER_PROVIDER), yes(Field::BACKGROUND), yes(Field::MAY_START_AGENTS));
        let timeout_ms = match head.word(Field::TIMEOUT_MS) {
            Ok(ms) => ms.and_then(|ms| ms.parse().ok().and_then(Count::new).or_else(|| (says(format!("`timeoutMs` is {ms}, and has to be a number")), None).1)).filter(|ms| ms.get() > 0),
            Err(why) => (says(why), None).1,
        };
        let lines = |list: Vec<String>| list.iter().map(|item| line(item)).collect::<Vec<_>>();
        let fallback_models = head.list(Field::FALLBACK_MODELS).unwrap_or_else(|why| (says(why), None).1).map(lines).filter(|all| !all.is_empty());

        // What narrows it, or says what it may. If one of these can't be read, nobody can tell what it was to be, so nobody gets it.
        let mut scope = Scope::of_a_profile(&head, home);
        let mut narrows = |field: Field, is_empty_none: bool| {
            let list = head.list(field).and_then(|list| match list {
                Some(list) if list.is_empty() && !is_empty_none => Err(format!("`{}` names nothing", field.0[0])),
                list => Ok(list),
            });
            list.unwrap_or_else(|why| (scope = Err(why), None).1)
        };
        let tools = narrows(Field::TOOLS, false).map(lines);
        let without_tools = narrows(Field::WITHOUT_TOOLS, true).map(lines).filter(|all| !all.is_empty());
        let mcp_servers = narrows(Field::MCP_SERVERS, true).map(lines);
        let skills = narrows(Field::SKILLS, true);
        let is_skill = |name: &String| if is_name(name) { name.parse::<SkillId>().ok() } else { None };
        if let Some(name) = skills.iter().flatten().find(|name| is_skill(name).is_none()) {
            says(format!("`skills` names {name}, which is no skill's name"));
        }
        problems.extend(scope.as_ref().err().map(|why| format!("{why}: nobody is offered it")));
        let harnesses = scope.as_ref().ok().and_then(|scope| scope.harnesses.clone().try_into().ok()).map(|harnesses| OrAll::This(TheseHarnesses { harnesses }));
        Self {
            fields: ProfileFields {
                description,
                mode,
                model,
                thinking,
                fallback_models,
                other_provider,
                tools: tools.and_then(|tools| tools.try_into().ok()).map(|tools| OrAll::This(TheseTools { tools })),
                without_tools,
                skills: skills.map(|all| all.iter().filter_map(is_skill).collect()),
                mcp_servers,
                harnesses,
                projects: None,
                background,
                timeout_ms,
                may_start_agents,
            },
            title: name.filter(|name| name.as_str() != role),
            scope,
            problems,
        }
    }
    pub fn only_reads(&self) -> bool {
        self.fields.mode.as_ref().is_some_and(|mode| mode.as_str() == READS)
    }
}
/// Which harness a file means. (`agy` is what the program of Antigravity is called.)
pub fn harness(name: &str) -> Option<HarnessId> {
    let name = name.trim().to_lowercase();
    if name == "agy" { "antigravity".parse().ok() } else { HarnessId::new(name).ok() }
}
