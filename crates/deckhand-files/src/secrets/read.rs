//! How a value is written, and so where it ends: a function for each way. None of them knows what stands before it.

use super::{
    Kind,
    table::{is_mixed, regex},
};
use regex::bytes::Regex;
use std::{ops::Range, sync::LazyLock};

/// The value that begins at this place, without the quotes around it. `open` is where the quote stands that is open there.
/// An empty one is none.
pub(super) type Reader = fn(text: &str, at: usize, open: Option<usize>) -> Range<usize>;

/// So much of a value in quotes may stand on more than one line.
pub(super) const LINES: usize = 4 << 10;
/// What stands for a secret that was hidden already.
static MARKERS: LazyLock<String> = LazyLock::new(|| [Kind::Plain, Kind::Jwt, Kind::PrivateKey].map(|kind| regex::escape(kind.word())).join("|"));
static MARKER: LazyLock<Regex> = LazyLock::new(|| regex(&format!("^(?:{})", *MARKERS)));
/// `user=` or `"user":`, which is the next one's name.
pub(super) static NAMED: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r#"^\\*["']?(?:[A-Za-z_]|{0})(?:[\w.-]|{0})*\\*["']?(?::|=[^=\s])"#, *MARKERS)));
/// What a header says before its secret.
const SCHEMES: &str = r"(?i:bearer|basic|token|api-?key|negotiate|digest|aws4-hmac-sha256)\s+";
static SCHEME: LazyLock<Regex> = LazyLock::new(|| regex(&format!("^{SCHEMES}")));
/// A place to fill in may have spaces in it, and so may a command.
static PLACE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:\$\((?:[^()\n]|\([^()\n]*\))*\)|<[^<>\n]*>|\[[A-Z _-]+\]|\$\{[^{}\n]*\}|\$\{\{[^{}\n]*\}\})"));
/// What code does with a text in quotes is none of it: `"abc".to_owned()`.
static CALL: LazyLock<Regex> = LazyLock::new(|| regex(r"^\.[a-z_]+\("));

/// How many bytes of this value stand for something that was hidden already, or right after it. If there are any, all of it was
/// looked at before.
pub(super) fn seen(text: &str, value: &Range<usize>) -> Option<usize> {
    let bytes = &text.as_bytes()[value.start..];
    let ends = |at: usize| MARKER.find(&bytes[at..]).map(|it| (at + it.len()).min(value.len()) - at);
    (0..bytes.len().min(value.len() + 1)).filter(|at| bytes[*at] == b'[').filter_map(ends).reduce(|all, it| all + it)
}

// ---- quotes

/// Which quote is open on a line, for places that come one after the other.
#[derive(Default)]
pub(super) struct Quotes {
    at: usize,
    open: Option<usize>,
}

impl Quotes {
    pub(super) fn open_at(&mut self, bytes: &[u8], at: usize) -> Option<usize> {
        if let Some(line) = bytes.get(self.at..at).and_then(|it| it.iter().rposition(|c| *c == b'\n')) {
            *self = Quotes { at: self.at + line + 1, open: None };
        }
        while self.at < at {
            let c = bytes[self.at];
            // (after a letter it is an apostrophe, and so it is after a token and what stands for one)
            let is_letter = |c: &u8| c.is_ascii_alphanumeric() || b"_-]".contains(c);
            let opens = c == b'"' || c == b'\'' && !bytes[..self.at].last().is_some_and(is_letter);
            match self.open {
                _ if c == b'\\' => self.at += 1,
                Some(open) if c == bytes[open] => self.open = None,
                None if opens => self.open = Some(self.at),
                _ => {}
            }
            self.at += 1;
        }
        self.open
    }
}

/// What the quotes here hold, and where it goes on after them. A text in quotes has a `\` before its own, and one within that three.
fn quoted(bytes: &[u8], at: usize) -> Option<(Range<usize>, usize)> {
    let depth = slashes(bytes, at);
    let quote = *bytes.get(at + depth).filter(|c| is_quote(c) && matches!(depth, 0 | 1 | 3 | 7))?;
    let start = at + depth + 1;
    let (mut run, mut lines) = (0, false);
    for (n, &c) in bytes.iter().enumerate().skip(start) {
        lines |= c == b'\n';
        if lines && n - start > LINES {
            break;
        } else if c == quote && run < depth {
            return Some((start..n - run, n)); // (the text around it ends)
        } else if c == quote && (run - depth).is_multiple_of(2 * (depth + 1)) {
            return Some((start..n - depth, n + 1));
        }
        run = if c == b'\\' { run + 1 } else { 0 };
    }
    None
}

/// How many `\` stand here. More than seven belong to no quote, and a long row of them isn't counted again at each.
fn slashes(bytes: &[u8], at: usize) -> usize {
    bytes[at..].iter().take(8).take_while(|c| **c == b'\\').count()
}

fn is_quote(c: &u8) -> bool {
    matches!(c, b'"' | b'\'')
}

// ---- words

/// A word as a shell has it: of pieces with quotes and without, also over a line's end.
pub(super) fn word(text: &str, at: usize, open: Option<usize>) -> Range<usize> {
    let bytes = text.as_bytes();
    let after = |what: &Regex, at: usize| what.find(&bytes[at..]).map_or(at, |it| at + it.end());
    let first = after(&SCHEME, at);
    let (mut at, mut brackets) = (after(&PLACE, first), 0);
    // Where it begins after the quote before it, and where it ends before the one after it.
    let (mut opened, mut closed) = (None, None);
    loop {
        let quote = at + slashes(bytes, at);
        if bytes.get(quote).is_some_and(is_quote) {
            let is_of_open = quote == at && open.is_some_and(|open| bytes[open] == bytes[quote]);
            let closes = ends(&bytes[quote + 1..]) || b",;:)]}&|>.+".contains(&bytes[quote + 1]);
            if at > first && (closes || is_of_open) || closes && (is_of_open || quote > at && open.is_some()) {
                break;
            }
            match quoted(bytes, at) {
                Some((inner, next)) => {
                    opened = if at == first { Some(after(&SCHEME, inner.start).min(inner.end)) } else { opened };
                    closed = (bytes[quote] == bytes[first + slashes(bytes, first)]).then_some(inner.end);
                    at = next;
                    if CALL.is_match(&bytes[at..]) {
                        break;
                    }
                }
                None if at == first => return quote + 1..text[quote..].find('\n').map_or(text.len(), |line| quote + line),
                None => (at, closed) = (quote + 1, None),
            }
        } else if let Some(more) = sign(&bytes[at..], &mut brackets) {
            (at, closed) = (at + more, None);
        } else {
            break;
        }
    }
    if let (Some(from), Some(to)) = (opened, closed) { from..to } else { first..at }
}

/// How many of the next bytes are the word's, if it doesn't end here.
fn sign(bytes: &[u8], brackets: &mut usize) -> Option<usize> {
    let (&c, rest) = bytes.split_first()?;
    let next = rest.first().copied();
    match c {
        b'\\' => match rest {
            [b'\n', line @ ..] | [b'\r', b'\n', line @ ..] if ends(line) => None, // (a command goes on, and not its word)
            [b'\r', b'\n', ..] => Some(3),
            // the end of a line in a text in quotes
            [b'n' | b'r' | b't', line @ ..] if ends(line) || NAMED.find(line).is_some_and(|it| it.as_bytes().contains(&b'=')) => None,
            [] => Some(1),
            _ => Some(2),
        },
        b',' | b';' | b'&' | b'|' if ends(rest) || c != b',' && next == Some(c) || NAMED.is_match(rest) => None,
        b'<' if next == Some(b'/') => None,
        b'[' if MARKER.is_match(bytes) => MARKER.find(bytes).map(|it| it.len()),
        b'(' | b'[' | b'{' | b'<' => {
            *brackets += 1;
            Some(1)
        }
        b')' | b']' | b'}' | b'>' if *brackets == 0 && !next.is_some_and(|c| c.is_ascii_alphanumeric() || c == b'[') => None,
        b')' | b']' | b'}' | b'>' => {
            *brackets = brackets.saturating_sub(1);
            Some(1)
        }
        _ => (!ends(bytes) || is_quote(&c)).then_some(1),
    }
}

/// No word goes on over these.
fn ends(bytes: &[u8]) -> bool {
    bytes.first().is_none_or(|c| c.is_ascii_whitespace() || is_quote(c) || *c == b'`')
}

/// A word, or all that is left of the quotes that hold nothing but `name=` and it.
pub(super) fn argument(text: &str, at: usize, open: Option<usize>) -> Range<usize> {
    let mut all = word(text, at, open);
    let around = open.filter(|open| text[..at].ends_with('=') && !text[*open..at].contains([' ', '\t']));
    if let Some((inner, _)) = around.and_then(|open| quoted(text.as_bytes(), open)) {
        all.end = all.end.max(inner.end);
    }
    all
}

/// The value of a name in quotes, or none.
pub(super) fn in_quotes(text: &str, at: usize, _: Option<usize>) -> Range<usize> {
    if quoted(text.as_bytes(), at).is_some() { word(text, at, None) } else { at..at }
}

/// Fields as a header has them, `a=b; c="d"`, up to the first without a name, or one word.
pub(super) fn fields(text: &str, at: usize, open: Option<usize>) -> Range<usize> {
    static FIELD: LazyLock<Regex> = LazyLock::new(|| regex(&format!(r#"^[;,][ \t]*(?:[^\s=:;,"'`]|{})+="#, *MARKERS)));
    let mut all = word(text, at, open);
    while let Some(name) = FIELD.find(&text.as_bytes()[all.end..]) {
        all.end = word(text, all.end + name.end(), open).end;
    }
    all
}

/// The lines below a name in YAML, as long as they stand further in than it does. A `-` or a `+` stands before the lines of a change.
pub(super) fn block(text: &str, at: usize, _: Option<usize>) -> Range<usize> {
    static MARGIN: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:[+-]?(?:[ \t]|- )+)?"));
    let margin = |line: &str| MARGIN.find(line.as_bytes()).map_or(0, |it| it.len());
    let name = text[..at].lines().next_back().unwrap_or_default();
    if name.match_indices('[').any(|(sign, _)| MARKER.is_match(&name.as_bytes()[sign..])) {
        return at..at; // (a secret stood there, and nobody knows how far in)
    }
    let name = margin(name);
    let is_in = |line: &&str| matches!(line.trim(), "" | "+" | "-") || margin(line) > name;
    let lines = &text[at..at + text[at..].split_inclusive('\n').take_while(is_in).map(str::len).sum::<usize>()];
    let start = at + lines.len() - lines.trim_start().len();
    start..start + lines.trim().len()
}

// ---- addresses

/// The password of an address, or all that stands before its last `@` if the name is the token. What is empty says where to look on.
pub(super) fn address(text: &str, at: usize, _: Option<usize>) -> Range<usize> {
    let bytes = text.as_bytes();
    let next = |from: usize, signs: &[u8]| bytes[from..].iter().position(|c| c.is_ascii_whitespace() || b"\"<>`".contains(c) || signs.contains(c)).map_or(text.len(), |n| from + n);
    let is_at = |at: usize| bytes.get(at) == Some(&b'@');
    let mut first = next(at, b"@/?#");
    if !is_at(first) {
        // A `/` that nobody encoded is one of a password, but what stands before a path is a port, or the place for one.
        let port = text[at..first].split_once(':').map_or("", |it| it.1);
        let is_password = !text[at..].starts_with('[') && !port.starts_with(['{', '$', '<']) && !port.bytes().all(|c| c.is_ascii_digit());
        first = if is_password { next(first, b"@") } else { first };
    }
    if !is_at(first) {
        // (a `:` there may begin the next one)
        let on = first - usize::from(text[at..first].ends_with(':'));
        return on..on;
    }
    let end = first + text[first..next(first, b"/?#")].rfind('@').unwrap_or_default();
    let (name, password) = text[at..end].split_once(':').unwrap_or((&text[at..end], ""));
    let is_token = matches!(password, "" | "x-oauth-basic") || name.len() >= 16 && !name.contains('[') && is_mixed(name) && name.bytes().any(|c| c.is_ascii_digit());
    if is_token { at..end } else { end - password.len()..end }
}
