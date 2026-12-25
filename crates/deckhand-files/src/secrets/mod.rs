//! Secrets in a text that a program printed, or that somebody wrote: where they are.
//!
//! A shape is enough for a token that says what it is. Everything else is known by what stands before it, so a text is
//! looked at whole and cut afterwards, and whoever has a terminal's output takes the escapes out first ([`plain`]).

mod keys;
mod read;
mod table;
#[cfg(test)]
mod tests;

use read::{LINES, Quotes};
use regex::bytes::Regex;
use std::{borrow::Cow, fmt, ops::Range, sync::LazyLock};
use table::{NONE, RULES, Rule, regex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A password, a token, a key of a service.
    Plain,
    Jwt,
    /// From the mark where it begins to the one where it ends, or as much of it as there is.
    PrivateKey,
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Found {
    /// Bytes of the text, and never a part of a character. The quotes around a password aren't in it.
    pub at: Range<usize>,
    pub kind: Kind,
}

/// Every secret in the text, in order. None of them overlap.
pub fn found(text: &str) -> Vec<Found> {
    let mut all = keys::keys(text);
    for rule in RULES.iter() {
        rule.look(text, &mut all);
    }
    all.sort_by_key(|it| it.at.start);
    all.dedup_by(|next, last| {
        let overlap = next.at.start < last.at.end;
        last.at.end = if overlap { last.at.end.max(next.at.end) } else { last.at.end };
        overlap
    });
    debug_assert!(all.iter().all(|it| !it.at.is_empty() && text.get(it.at.clone()).is_some()), "a find is no part of the text");
    all
}

impl Rule {
    fn look(&self, text: &str, all: &mut Vec<Found>) {
        let mut quotes = Quotes::default();
        match &self.within {
            None => self.look_in(text, 0..text.len(), &mut quotes, all),
            Some([names, command]) if names.is_match(text.as_bytes()) => {
                command.find_iter(text.as_bytes()).for_each(|it| self.look_in(text, it.range(), &mut quotes, all));
            }
            Some(_) => {}
        }
    }

    fn look_in(&self, text: &str, part: Range<usize>, quotes: &mut Quotes, all: &mut Vec<Found>) {
        let mut groups = self.before.capture_locations();
        let mut from = part.start;
        // (a value may go on after its command)
        while from < part.end
            && let Some(before) = self.before.captures_read_at(&mut groups, &text.as_bytes()[..part.end], from)
        {
            let at = before.end();
            let value = match (self.read, groups.get(1)) {
                (None, Some((start, end))) => start..end,
                (Some(read), None) => read(text, at, quotes.open_at(text.as_bytes(), at)),
                _ => at..at,
            };
            let it = &text[value.clone()];
            let is_one = !it.trim().is_empty() && (it.len() > LONGEST_NAME || !NONE.is_match(it.as_bytes()) && (self.is_one)(&text[before.start()..value.start], it));
            // (what isn't one may be the name of the next)
            from = if is_one { value.end } else { value.start.max(from + 1) };
            if is_one {
                all.push(Found { at: value, kind: self.kind });
            }
        }
    }
}

/// Whatever is longer than this is no name and no word, so nothing long is ever read again to look for the next one in it.
const LONGEST_NAME: usize = 128;

// ---- what a terminal shows

/// Colours and moves, titles and links, other escapes, and whatever else only a terminal understands. A title that never ends does
/// so with its line.
static ESCAPES: LazyLock<regex::Regex> = LazyLock::new(|| {
    regex::Regex::new(concat!(
        r"(?:\x1b\[|\x{9b})[0-?]*[ -/]*[@-~]?",
        r"|(?:\x1b[\]PX^_]|[\x{90}\x{98}\x{9d}-\x{9f}])[^\x07\x1b\x{9c}\n]*(?:\x07|\x1b\\|\x{9c})?",
        r"|\x1b[ -/]*[0-~]?",
        r"|[\x00-\x08\x0b\x0c\x0e-\x1f\x7f-\x{9f}]"
    ))
    .expect("a pattern of ours")
});

/// The text as a terminal shows it: without colours, titles and links, and of a line that was drawn again only the last.
pub fn plain(text: &str) -> Cow<'_, str> {
    let text = ESCAPES.replace_all(text, "");
    if !text.contains('\r') {
        return text;
    }
    let shown = |line: &str| line.trim_end_matches('\r').rsplit('\r').next().unwrap_or_default().to_owned();
    Cow::Owned(text.split('\n').map(shown).collect::<Vec<_>>().join("\n"))
}

// ---- the end of a long text

/// Lines of a text, and the secrets that are **still in them**: nobody may keep or show it like this.
#[derive(Clone, PartialEq, Eq, Default)]
pub(crate) struct Lines {
    pub text: String,
    pub found: Vec<Found>,
}

impl fmt::Debug for Lines {
    fn fmt(&self, to: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(to, "{} bytes with {:?}", self.text.len(), self.found)
    }
}

/// Where a text begins.
#[cfg_attr(not(test), expect(dead_code, reason = "as with `last_lines`"))]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub(crate) enum Begins {
    /// Where the output did.
    There,
    /// Somewhere in it.
    Cut,
}

/// Nobody gives more than this at once: all of it is looked at.
pub(crate) const MOST: usize = 1 << 20;

/// The last lines of what a program printed that say something, as a terminal shows them. Only whole ones that fit in `bytes`,
/// but of a last line that is longer, its end. A secret is in there whole or not at all, and counts as part of one line.
#[cfg_attr(not(test), expect(dead_code, reason = "it says where the secrets are, and nothing takes them out yet"))]
pub(crate) fn last_lines(text: &str, begins: Begins, lines: usize, bytes: usize) -> Lines {
    debug_assert!(text.len() <= MOST, "{} bytes at once", text.len());
    let text = plain(text);
    let found = found(&text);
    let from = if begins == Begins::Cut { outside(&text, &found, after_the_cut(&text)) } else { 0 };
    let mut all = lines_of(&text, &found);
    all.retain_mut(|line| {
        line.start = line.start.max(from).min(line.end);
        !text[line.clone()].trim().is_empty()
    });

    let mut room = bytes;
    let mut from = all.len();
    for line in all.iter().rev().take(lines) {
        let needs = line.len() + usize::from(from < all.len());
        if needs > room {
            break;
        }
        (room, from) = (room - needs, from - 1);
    }
    let mut kept = all.split_off(from);
    if kept.is_empty() && lines > 0 {
        kept.extend(all.pop().map(|line| outside(&text, &found, line.end.saturating_sub(bytes)).min(line.end)..line.end));
    }
    joined(&text, &found, &kept)
}

/// From where on a cut text says all that it said. Its first line goes, and whatever may belong to a secret that began in it or
/// before it.
fn after_the_cut(text: &str) -> usize {
    /// The first quote closes, and none opened it.
    static CLOSES: LazyLock<Regex> = LazyLock::new(|| regex(r#"^(?:[^"']|\w'\w)*["'](?:[\s,;:)\]}&|>]|$)"#));
    /// The rest of a flag or a name, or what says that its value comes.
    static PENDING: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*\S*\s*$|(?:[:=|>,]|(?i:bearer|basic|token|api-?key|negotiate|digest))\s*$"));
    let bytes = text.as_bytes();
    let line_end = |at: usize| text[at..].find('\n').map_or(text.len(), |n| at + n + 1);
    let first = line_end(0);
    let quote = CLOSES.find(&bytes[first..bytes.len().min(first + LINES)]).map(|it| line_end(first + it.len() - 1));
    let mut at = quote.unwrap_or(first);
    let mut last = &text[..at];
    let mut waits = quote.is_none() && PENDING.is_match(last.as_bytes());
    for line in text[at..].split_inclusive('\n') {
        let is_empty = line.trim().is_empty();
        let goes_on = last.trim_end().ends_with('\\') || at - first < LINES && line.starts_with([' ', '\t']);
        if !(is_empty || waits || goes_on) {
            break;
        }
        at += line.len();
        (waits, last) = if is_empty { (waits, last) } else { (false, line) };
    }
    // (a key without the mark where it began)
    let key = keys::MARK.find(bytes).filter(|it| !keys::begins(it.as_bytes())).map_or(0, |it| it.end());
    at.max(key)
}

/// The lines, without the spaces at their ends, but for a secret's. One that ends within a secret goes on.
fn lines_of(text: &str, found: &[Found]) -> Vec<Range<usize>> {
    let mut start = 0;
    let ends = text.match_indices('\n').map(|(at, _)| at).filter(|at| secret_at(found, *at).is_none()).chain([text.len()]);
    ends.map(|end| std::mem::replace(&mut start, end + 1)..end).map(|line| line.start..outside(text, found, line.start + text[line].trim_ascii_end().len())).collect()
}

fn secret_at(found: &[Found], at: usize) -> Option<&Found> {
    found.get(found.partition_point(|it| it.at.end <= at)).filter(|it| it.at.start <= at)
}

/// The first place from `at` on that is within no character and no secret.
fn outside(text: &str, found: &[Found], at: usize) -> usize {
    let at = text.ceil_char_boundary(at);
    secret_at(found, at).filter(|it| it.at.start < at).map_or(at, |it| it.at.end)
}

fn joined(text: &str, found: &[Found], lines: &[Range<usize>]) -> Lines {
    let mut out = Lines::default();
    for line in lines {
        if !out.text.is_empty() {
            out.text.push('\n');
        }
        debug_assert!([line.start, line.end].iter().all(|at| outside(text, found, *at) == *at), "a part of a secret");
        let first = found.partition_point(|it| it.at.start < line.start);
        for it in found[first..].iter().take_while(|it| it.at.end <= line.end) {
            let start = out.text.len() + it.at.start - line.start;
            out.found.push(Found { at: start..start + it.at.len(), kind: it.kind });
        }
        out.text.push_str(&text[line.clone()]);
    }
    out
}
