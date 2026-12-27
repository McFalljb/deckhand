//! The `---` block at the top of a Markdown file: skills, agents, jobs and prompts.
//!
//! Its parts are slices of the text, so writing one key back leaves every other byte as it was. One byte order
//! mark before it is allowed, and spaces after its dashes.

use std::{collections::HashSet, fmt};

const MARK: &str = "\u{feff}";

/// What is at the top of a text.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Split<'a> {
    /// No block. All of the text is the body.
    None,
    /// A block that never ends. What follows its first line may still say that the file is locked.
    Unclosed { front: &'a str },
    /// `header` is the whole block with its fences, and `header` and `body` together are the text.
    Closed { header: &'a str, front: &'a str, body: &'a str },
}

/// What a first `---` before an empty line is.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum BlankFirst {
    /// A block with an empty line.
    Block,
    /// A line across the page, where a block isn't required.
    Rule,
}

pub fn split(raw: &str, blank: BlankFirst) -> Split<'_> {
    let text = raw.strip_prefix(MARK).unwrap_or(raw);
    let mark = raw.len() - text.len();
    let Some((first, rest)) = text.split_once('\n') else { return Split::None };
    if !is_fence(first) {
        return Split::None;
    }
    if blank == BlankFirst::Rule && rest.split('\n').next().is_some_and(|line| line.trim_matches([' ', '\t', '\r']).is_empty()) {
        return Split::None;
    }
    let start = first.len() + 1;
    let mut at = start;
    for line in rest.split_inclusive('\n') {
        if is_fence(line.strip_suffix('\n').unwrap_or(line)) {
            let (header, body) = raw.split_at(mark + at + line.len());
            return Split::Closed { header, front: &text[start..at], body };
        }
        at += line.len();
    }
    Split::Unclosed { front: rest }
}

fn is_fence(line: &str) -> bool {
    line.trim_end_matches('\r').strip_prefix("---").is_some_and(|rest| rest.trim_matches([' ', '\t']).is_empty())
}

/// The key at the start of a line, without its quotes, if it has a pair of them. `None`: the line says nothing by itself, also if there is only
/// one of the two: nobody can tell then what it was to be.
pub fn key(line: &str) -> Option<&str> {
    let written = line.split_once(':')?.0.trim_end_matches([' ', '\t']);
    let key = ['"', '\''].into_iter().find_map(|quote| written.strip_prefix(quote)?.strip_suffix(quote)).unwrap_or(written);
    let is_name = key.starts_with(|c: char| c.is_ascii_alphabetic() || c == '_') && key.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
    is_name.then_some(key)
}

/// The lines of a block, without the end of the last one.
pub fn lines(front: &str) -> Vec<&str> {
    if front.is_empty() {
        return Vec::new();
    }
    let front = front.strip_suffix('\n').unwrap_or(front);
    front.split('\n').map(|line| line.strip_suffix('\r').unwrap_or(line)).collect()
}

/// `# …` at the start, after a space or right behind a quote that ends is a comment, but not in a quoted value or in a quoted item of a list. (In
/// plain words a quote is a sign like any other.)
pub fn without_comment(value: &str) -> &str {
    let value = value.trim();
    let has_quoted = value.starts_with(['[', '"', '\'']);
    let mut at = usize::from(value.starts_with('['));
    loop {
        let item = value[at..].trim_start_matches([' ', '\t']);
        let rest = if has_quoted && item.starts_with(['"', '\'']) { quoted(item, false).ok().map(|(_, rest)| rest) } else { None };
        at = rest.map_or(at, |rest| value.len() - rest.len());
        let begins = |n: usize| at + n == 0 || n == 0 && rest.is_some() || value[..at + n].ends_with([' ', '\t']);
        match value[at..].char_indices().find(|(n, c)| *c == ',' || *c == '#' && begins(*n)) {
            Some((n, ',')) => at += n + 1,
            Some((n, _)) => return value[..at + n].trim(),
            None => return value,
        }
    }
}

/// Why a quoted value can't be read.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Quoted {
    Unclosed,
    Escape,
}

/// The value that starts `text`, which starts with a quote, and what follows it. An escape that YAML doesn't
/// have is the character itself, or an error if `strict`.
fn quoted(text: &str, strict: bool) -> Result<(String, &str), Quoted> {
    let quote = text.chars().next().unwrap_or_default();
    let mut value = String::new();
    let mut chars = text.char_indices().skip(1).peekable();
    while let Some((at, c)) = chars.next() {
        match c {
            '\'' if quote == '\'' && chars.next_if(|(_, next)| *next == '\'').is_some() => value.push('\''),
            c if c == quote => return Ok((value, &text[at + 1..])),
            '\\' if quote == '"' => match chars.next().ok_or(Quoted::Unclosed)?.1 {
                'n' => value.push('\n'),
                'r' => value.push('\r'),
                't' => value.push('\t'),
                c if matches!(c, '"' | '\\') || !strict => value.push(c),
                _ => return Err(Quoted::Escape),
            },
            c => value.push(c),
        }
    }
    Err(Quoted::Unclosed)
}

/// A value without its quotes and its comment. One that only looks quoted is taken as it is.
pub fn unquote(value: &str) -> String {
    let value = value.trim();
    if value.starts_with(['"', '\''])
        && let Ok((value, rest)) = quoted(value, false)
        && matches!(rest.trim_start_matches([' ', '\t']).chars().next(), None | Some('#'))
    {
        return value;
    }
    without_comment(value).to_owned()
}

/// `value` in double quotes. [`unquote`] gives it back.
pub fn quote(value: &str) -> String {
    let mut out = String::from("\"");
    for c in value.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// `value` as it is written after a key: in quotes only if it needs them.
pub fn scalar(value: &str) -> String {
    if needs_quotes(value) { quote(value) } else { value.to_owned() }
}

fn needs_quotes(value: &str) -> bool {
    let is_word = ["true", "false", "yes", "no", "on", "off", "null"].iter().any(|word| value.eq_ignore_ascii_case(word));
    value.trim() != value
        || value.is_empty()
        || is_word
        || value.starts_with(['-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '\'', '"', '%', '@', '`', '~'])
        || value.contains(['\n', '\r', '\t', '"', '\\', '[', ']', '{', '}', ','])
        || value.ends_with(':')
        || value.contains(": ")
        || value.contains(" #")
}

/// `key` with a text of several lines, whose own spaces and dashes stay what they are.
pub fn block(key: &str, value: &str) -> String {
    let mut out = format!("{key}: |-2\n");
    for line in value.split('\n') {
        if !line.is_empty() {
            out.push_str("  ");
            out.push_str(line);
        }
        out.push('\n');
    }
    out
}

pub fn parse_bool(value: &str) -> Option<bool> {
    match &*unquote(value).to_lowercase() {
        "true" | "yes" => Some(true),
        "false" | "no" => Some(false),
        _ => None,
    }
}

/// The items of `[a, "b, c"]`, of `a, b`, or of a single value. Empty ones are left out.
pub fn list(value: &str) -> Vec<String> {
    let value = without_comment(value);
    let Some(inner) = value.strip_prefix('[').and_then(|rest| rest.strip_suffix(']')) else {
        return value.split(',').map(unquote).filter(|item| !item.is_empty()).collect();
    };
    let mut items = Vec::new();
    let mut rest = inner;
    loop {
        rest = rest.trim_start_matches([' ', '\t', ',']);
        if rest.trim_start().is_empty() {
            return items;
        }
        let item;
        (item, rest) = match rest.starts_with(['"', '\'']).then(|| quoted(rest, false)) {
            Some(Ok(read)) => read,
            Some(Err(_)) => (unquote(rest), ""),
            None => {
                let (item, after) = rest.split_once(',').unwrap_or((rest, ""));
                (item.trim().to_owned(), after)
            }
        };
        if !item.is_empty() {
            items.push(item);
        }
    }
}

/// The same, for whoever may not miss one. `None`: something in it isn't one plain or quoted value, or would be left out, like a quote or a
/// bracket that never ends, or nothing between two commas.
pub fn whole_list(value: &str) -> Option<Vec<String>> {
    let (whole, value) = (value.trim(), without_comment(value));
    // (one that begins right behind a quote may have been meant as a part of the list)
    if !value.is_empty() && whole[value.len()..].starts_with('#') {
        return None;
    }
    let mut rest = if let Some(inner) = value.strip_prefix('[') { inner.strip_suffix(']')? } else { value }.trim();
    let mut items = Vec::new();
    while !rest.is_empty() {
        let item;
        if rest.starts_with(['"', '\'']) {
            (item, rest) = quoted(rest, false).ok()?;
            // (behind the last one there can be a comment)
            rest = if ends(rest) { "" } else { rest.trim_start().strip_prefix(',')?.trim_start() };
        } else {
            let (raw, after) = rest.split_once(',').unwrap_or((rest, ""));
            item = without_comment(raw).to_owned();
            rest = if item == raw.trim() { after.trim_start() } else { "" };
            is_plain(&item).then_some(())?;
        }
        (!item.is_empty()).then(|| items.push(item))?;
    }
    Some(items)
}

/// What follows the `- ` of a line in a list, by the same rule.
pub fn whole_item(value: &str) -> Option<String> {
    let value = value.trim();
    if value.starts_with(['"', '\'']) {
        return quoted(value, false).ok().filter(|(item, rest)| !item.is_empty() && ends(rest)).map(|(item, _)| item);
    }
    let item = without_comment(value);
    (!item.is_empty() && is_plain(item)).then(|| item.to_owned())
}

/// Whether it is one value without quotes, and nothing that was to be more than one.
fn is_plain(item: &str) -> bool {
    let is_even = |open: char, close: char| item.matches(open).count() == item.matches(close).count();
    !item.starts_with(['-', '[', '{', '|', '>', '"', '\'']) && is_even('[', ']') && is_even('{', '}') && !item.contains(',') && !item.contains(": ") && !item.ends_with(':')
}

/// The items of the `- …` lines from `start` on, and the line after them.
pub fn block_list(lines: &[&str], start: usize) -> (Vec<String>, usize) {
    let mut items = Vec::new();
    for (at, line) in lines.iter().enumerate().skip(start) {
        let line = line.trim();
        match line.strip_prefix("- ") {
            Some(item) => items.push(unquote(item)),
            None if line.is_empty() || line == "-" || line.starts_with('#') => {}
            None => return (items.into_iter().filter(|item| !item.is_empty()).collect(), at),
        }
    }
    (items.into_iter().filter(|item| !item.is_empty()).collect(), lines.len())
}

/// The text of a `key: |` or `key: >` value: `value` is what follows the key, and `start` the line after it.
/// `None` if `value` is another kind. Empty lines at its end are left out, whatever it asks for.
pub fn block_text(value: &str, lines: &[&str], start: usize) -> Option<(String, usize)> {
    let folded = value.starts_with('>');
    let mut rest = value.strip_prefix(['>', '|'])?;
    let mut indent = None;
    let mut chomps = false;
    while let Some(c) = rest.chars().next() {
        match c {
            '-' | '+' if !chomps => chomps = true,
            '1'..='9' if indent.is_none() => indent = c.to_digit(10).map(|n| n as usize),
            _ => break,
        }
        rest = &rest[1..];
    }
    if !rest.trim().is_empty() && !(rest.starts_with([' ', '\t']) && rest.trim().starts_with('#')) {
        return None;
    }
    let is_blank = |line: &&&str| line.trim().is_empty();
    let start = start.min(lines.len());
    let next = start + lines[start..].iter().take_while(|line| is_blank(line) || line.starts_with([' ', '\t'])).count();
    let mut inner = &lines[start..next];
    while inner.last().is_some_and(|line| is_blank(&line)) {
        inner = &inner[..inner.len() - 1];
    }
    let depth = |line: &&&str| line.len() - line.trim_start_matches([' ', '\t']).len();
    let indent = indent.or_else(|| inner.iter().filter(|line| !is_blank(line)).map(|line| depth(&line)).min()).unwrap_or(0);
    let content: Vec<&str> = inner.iter().map(|line| if is_blank(&line) { "" } else { &line[depth(&line).min(indent)..] }).collect();
    if !folded {
        return Some((content.join("\n"), next));
    }
    let mut text = String::new();
    let mut blanks = 0;
    for line in content {
        if line.is_empty() {
            blanks += usize::from(!text.is_empty());
            continue;
        }
        if !text.is_empty() {
            text.push_str(&if blanks == 0 { " ".to_owned() } else { "\n".repeat(blanks) });
        }
        text.push_str(line);
        blanks = 0;
    }
    Some((text, next))
}

/// The line after a key that isn't known and what belongs to it, so all of it can be kept: indented lines, and
/// list items at the margin if `value`, what follows the key, is empty.
pub fn after_entry(lines: &[&str], at: usize, value: &str) -> usize {
    let belongs = |line: &&&str| line.trim().is_empty() || line.starts_with([' ', '\t']) || (value.is_empty() && (line.starts_with("- ") || line.trim() == "-"));
    let mut end = at + 1 + lines.get(at + 1..).unwrap_or_default().iter().take_while(belongs).count();
    while end > at + 1 && lines[end - 1].trim().is_empty() {
        end -= 1;
    }
    end
}

/// A value of [`parse_flat`].
#[derive(Clone, PartialEq, Eq, Debug)]
pub enum Value {
    Text(String),
    List(Vec<String>),
}

/// Why a block isn't flat, and on which of its lines.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct FlatError {
    pub line: usize,
    pub key: Option<String>,
    pub what: String,
}

impl fmt::Display for FlatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match &self.key {
            Some(key) => write!(f, "frontmatter line {} ({key}): {}", self.line, self.what),
            None => write!(f, "frontmatter line {}: {}", self.line, self.what),
        }
    }
}

impl std::error::Error for FlatError {}

/// The keys and values of a block that has only `key: value` lines, in order. Anything else is an error, never a
/// guess: jobs run by what is in it.
pub fn parse_flat(front: &str) -> Result<Vec<(String, Value)>, FlatError> {
    let mut found: Vec<(String, Value)> = Vec::new();
    let mut known = HashSet::new();
    for (n, line) in front.lines().enumerate() {
        let error = |what: String| Err(FlatError { line: n + 1, key: None, what });
        if line.trim().is_empty() || line.starts_with('#') {
            continue;
        }
        if line.starts_with([' ', '\t']) {
            return error("indented lines are not supported (flat key: value only)".into());
        }
        let Some((key, value)) = line.split_once(':').filter(|(key, _)| !key.is_empty()) else {
            return error("expected key: value".into());
        };
        if !key.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_' || c == b'-') {
            return error(format!("bad key {key:?}"));
        }
        if !value.is_empty() && !value.starts_with([' ', '\t', '\r']) {
            return error(format!("expected a space after {key}:"));
        }
        if !known.insert(key) {
            return error(format!("{key} is set twice"));
        }
        let value = flat_value(value.trim()).map_err(|what| FlatError { line: n + 1, key: Some(key.into()), what: what.into() })?;
        found.push((key.into(), value));
    }
    Ok(found)
}

fn flat_value(value: &str) -> Result<Value, &'static str> {
    match value.as_bytes().first() {
        Some(b'"' | b'\'') => {
            let (value, rest) = strict(value)?;
            if ends(rest) { Ok(Value::Text(value)) } else { Err("text after a quoted string") }
        }
        Some(b'[') => flat_list(&value[1..]),
        Some(b'{' | b'|' | b'>' | b'&' | b'*' | b'!' | b'%' | b'@' | b'`') => Err("only plain values, quoted strings and [a, b] lists are supported"),
        _ => match without_comment(value) {
            value if value.starts_with("- ") => Err("block lists are not supported (use [a, b])"),
            value => Ok(Value::Text(value.into())),
        },
    }
}

fn strict(value: &str) -> Result<(String, &str), &'static str> {
    quoted(value, true).map_err(|error| match error {
        Quoted::Unclosed => "a quoted string that never ends",
        Quoted::Escape => "unsupported escape in a quoted string",
    })
}

/// Whether nothing but a comment follows a value.
fn ends(rest: &str) -> bool {
    let after = rest.trim_start_matches([' ', '\t']);
    after.is_empty() || (after.starts_with('#') && after.len() < rest.len())
}

/// The list that starts before `rest`.
fn flat_list(mut rest: &str) -> Result<Value, &'static str> {
    const UNCLOSED: &str = "a list that never ends (lists stay on one line)";
    let mut items = Vec::new();
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        let item;
        if rest.starts_with(['"', '\'']) {
            (item, rest) = strict(rest).map_err(|what| if rest.contains(']') { what } else { UNCLOSED })?;
            rest = rest.trim_start_matches([' ', '\t']);
            if !rest.is_empty() && !rest.starts_with([',', ']']) {
                return Err("text after a quoted list item");
            }
        } else {
            let end = rest.find([',', ']']).ok_or(UNCLOSED)?;
            item = rest[..end].trim().to_owned();
            rest = &rest[end..];
            if item.is_empty() && !(items.is_empty() && rest.starts_with(']')) {
                return Err("an empty list item");
            }
            if item.contains(['[', '{', '}', ':', '#']) {
                return Err("nested values are not supported");
            }
            if item.is_empty() {
                return if ends(&rest[1..]) { Ok(Value::List(items)) } else { Err("text after a list") };
            }
        }
        items.push(item);
        match rest.strip_prefix(',') {
            Some(after) => rest = after,
            None if rest.is_empty() => return Err(UNCLOSED),
            None => return if ends(&rest[1..]) { Ok(Value::List(items)) } else { Err("text after a list") },
        }
    }
}
