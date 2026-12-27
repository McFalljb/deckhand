//! Secrets in a text that a program printed, or that somebody wrote: where they are, and the text without them.
//!
//! A shape is enough for a token that says what it is. Everything else is known by what stands before it. So a text is
//! looked at whole and without a terminal's escapes, and cut afterwards.

mod keys;
mod read;
mod table;
#[cfg(test)]
mod tests;

use read::{LINES, Quotes, Read, is_empty, seen};
use regex::bytes::Regex;
use std::{borrow::Cow, ops::Range, sync::LazyLock};
use table::{IN_A_PROMPT, NONE, RULES, Rule, regex};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Kind {
    /// A password, a token, a key of a service.
    Plain,
    Jwt,
    /// From the mark where it begins to the one where it ends, or as much of it as there is.
    PrivateKey,
}

impl Kind {
    /// What stands in its place, as v1 had it. In two parts, so that nobody who looks for what was hidden finds this.
    const fn word(self) -> &'static str {
        match self {
            Self::Plain => concat!("[REDA", "CTED]"),
            Self::Jwt => concat!("[REDA", "CTED JWT]"),
            Self::PrivateKey => concat!("[REDA", "CTED PRIVATE KEY]"),
        }
    }
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Found {
    /// Bytes of the text, and never a part of a character. The quotes around a password aren't in it.
    pub at: Range<usize>,
    pub kind: Kind,
}

/// The text as a terminal shows it, with a word in the place of each secret. Such a word is no secret, so doing it again changes
/// nothing. (In signs that no program writes in that order a second time may hide more, and never less.)
pub fn hidden(text: &str) -> Cow<'_, str> {
    let text = plain(text);
    let found = found(&text);
    if found.is_empty() { text } else { Cow::Owned(replaced(&text, 0, &found)) }
}

/// The same, and these parts of the text as well, whatever they are. The text is one without escapes ([`plain`]): a secret of a known
/// shape is looked for in it as it was, because a word in the place of a part would break the shape around it.
pub fn hidden_with_parts(text: &str, parts: impl IntoIterator<Item = Range<usize>>) -> String {
    let mut all = found(text);
    all.extend(parts.into_iter().map(|at| Found { at, kind: Kind::Plain }));
    let first = replaced(text, 0, &merged(text, all));
    let more = found(&first);
    if more.is_empty() { first } else { replaced(&first, 0, &more) }
}

/// [`hidden`], and mail addresses, too: for what Deckhand keeps of somebody's chats and notes, or gives a model of them. As in v1,
/// also what only looks like one, such as `git@example.com`.
pub fn hidden_with_addresses(text: &str) -> Cow<'_, str> {
    /// (no `\b`: an address can stand right after a letter of another alphabet)
    static ADDRESS: LazyLock<regex::Regex> = LazyLock::new(|| regex::Regex::new(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9.-]+\.[A-Za-z]{2,}").expect("a pattern of ours"));
    const WORD: &str = concat!("[REDA", "CTED EMAIL]");
    let text = hidden(text);
    match ADDRESS.replace_all(&text, WORD) {
        Cow::Borrowed(_) => text,
        Cow::Owned(clean) => Cow::Owned(clean),
    }
}

/// The same for what somebody typed for an agent, and a title that was made of it: there one is told in words, too, like *my password is
/// hunter2*. **Not for any other text:** in what a program prints, *the token is missing* has to stay readable.
pub fn hidden_in_a_prompt(text: &str) -> Cow<'_, str> {
    let text = plain(text);
    let found = found_by(&text, RULES.iter().chain(IN_A_PROMPT.iter()));
    if found.is_empty() { text } else { Cow::Owned(replaced(&text, 0, &found)) }
}

/// What comes from there on, with the words.
fn replaced(text: &str, from: usize, found: &[Found]) -> String {
    let mut out = String::with_capacity(text.len() - from);
    let mut at = from;
    for it in found.iter().skip_while(|it| it.at.start < from) {
        out.push_str(&text[at..it.at.start]);
        out.push_str(it.kind.word());
        at = it.at.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Every secret in the text, in order. None of them overlap. The text is one without escapes ([`plain`]).
pub fn found(text: &str) -> Vec<Found> {
    found_by(text, RULES.iter())
}
fn found_by<'a>(text: &str, rules: impl Iterator<Item = &'a Rule>) -> Vec<Found> {
    let mut all = keys::keys(text);
    for rule in rules {
        rule.look(text, &mut all);
    }
    merged(text, all)
}
/// In order, and one for those that overlap.
fn merged(text: &str, mut all: Vec<Found>) -> Vec<Found> {
    all.sort_by_key(|it| it.at.start);
    all.dedup_by(|next, last| {
        let overlap = next.at.start < last.at.end;
        if overlap {
            last.at.end = last.at.end.max(next.at.end);
            last.kind = if next.kind == Kind::PrivateKey { next.kind } else { last.kind };
        }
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
            let Read { mut hide, next } = match (self.read, (1..groups.len()).find_map(|group| groups.get(group)).map(|(start, end)| start..end)) {
                (None, Some(value)) => Read { next: value.end, hide: vec![value] },
                (Some(read), None) => {
                    quotes.go_to(text.as_bytes(), at);
                    read(text, at, quotes)
                }
                _ => Read { hide: vec![], next: at },
            };
            hide.retain(|value| !text[value.clone()].trim().is_empty());
            // (what isn't one may be the name of the next, with the space before it)
            let last = hide.last().map_or(next, |value| value.start.max(at) - 1);
            hide.retain(|value| self.is_secret(text, before.start(), value));
            from = if hide.is_empty() { last.max(from + 1) } else { next };
            all.extend(hide.into_iter().map(|at| Found { at, kind: self.kind }));
        }
    }

    fn is_secret(&self, text: &str, before: usize, value: &Range<usize>) -> bool {
        let it = &text[value.clone()];
        let seen = self.read.and_then(|_| seen(text, value));
        let is_long = it.len() - seen.unwrap_or(0) > LONGEST_NAME;
        is_long || seen.is_none() && !NONE.is_match(it.as_bytes()) && (self.is_one)(&text[before..value.start], it)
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

/// **Its secrets are all still there: what comes from here is never kept or shown** ([`hidden`] and [`last_lines`] are for that).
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

/// Where a text begins.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Begins {
    /// Where the output did.
    There,
    /// Somewhere in it.
    Cut,
}

/// Nobody gives more than this at once: all of it is looked at.
pub const MOST: usize = 1 << 20;

/// The last lines of what a program printed that say something, as a terminal shows them, and without its secrets. Only whole ones
/// that fit in `bytes`, but of a last line that is longer, its end.
pub fn last_lines(text: &str, begins: Begins, lines: usize, bytes: usize) -> String {
    debug_assert!(text.len() <= MOST, "{} bytes at once", text.len());
    let text = plain(text);
    let found = found(&text);
    let from = if begins == Begins::Cut { after_the_cut(&text) } else { 0 };
    // (and after a secret that this would go through)
    let from = found.iter().find(|it| it.at.start < from && from < it.at.end).map_or(from, |it| it.at.end);
    let hidden = replaced(&text, from, &found);

    let mut room = bytes;
    let mut kept = vec![];
    let mut all = hidden.lines().rev().map(str::trim_ascii_end).filter(|line| !line.trim().is_empty()).take(lines).peekable();
    if let Some(last) = all.next_if(|last| last.len() > bytes) {
        return end_of(last, bytes).to_owned();
    }
    for line in all {
        let needs = line.len() + usize::from(!kept.is_empty());
        if needs > room {
            break;
        }
        room -= needs;
        kept.push(line);
    }
    kept.reverse();
    kept.join("\n")
}

/// The end of a line, but no part of a word that stands for a secret.
fn end_of(line: &str, bytes: usize) -> &str {
    let at = line.ceil_char_boundary(line.len().saturating_sub(bytes));
    let words = [Kind::Plain, Kind::Jwt, Kind::PrivateKey].map(Kind::word);
    let rest = |word: &&str| (1..word.len().min(at + 1)).find(|n| line.as_bytes()[at - n..].starts_with(word.as_bytes())).map(|n| word.len() - n);
    &line[at + words.iter().find_map(rest).unwrap_or(0)..]
}

/// From where on a cut text says all that it said. Its first line goes, and whatever may belong to a secret that began in it or
/// before it.
fn after_the_cut(text: &str) -> usize {
    /// The first quote of a kind closes, and none opened it.
    static CLOSES: LazyLock<[Regex; 2]> = LazyLock::new(|| [r"(?:[^']|\w'\w)*'", r#"(?:[^"\\]|\\(?s:.))*""#].map(|quote| regex(&format!(r"^{quote}(?:[\s,;:)\]}}&|>]|$)"))));
    /// A line that stands further in, also in a change of a file.
    static FURTHER_IN: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:[ \t]|[+-](?:  |\t))"));
    /// The rest of a flag or a name, or what says that its value comes.
    static PENDING: LazyLock<Regex> = LazyLock::new(|| regex(r"^\s*\S*\s*$|(?:[:=|>,]|(?i:bearer|basic|token|api-?key|negotiate|digest))\s*$"));
    let bytes = text.as_bytes();
    let line_end = |at: usize| text[at..].find('\n').map_or(text.len(), |n| at + n + 1);
    let first = line_end(0);
    let near = &bytes[first..bytes.len().min(first + LINES)];
    let quote = CLOSES.iter().filter_map(|closes| closes.find(near)).map(|it| line_end(first + it.len() - 1)).max();
    let mut at = quote.unwrap_or(first);
    let mut last = &text[..at];
    let mut waits = quote.is_none() && PENDING.is_match(last.as_bytes());
    for line in text[at..].split_inclusive('\n') {
        let is_empty = is_empty(line);
        let goes_on = last.trim_end().ends_with('\\') || at - first < LINES && FURTHER_IN.is_match(line.as_bytes());
        if !(is_empty || waits || goes_on) {
            break;
        }
        at += line.len();
        (waits, last) = if is_empty { (waits, last) } else { (false, line) };
    }
    // (a key without the mark where it began)
    at.max(keys::end_of_a_cut_one(text).unwrap_or(0))
}
