//! Private keys: they go over many lines, and a cut takes one of the marks around them.

use super::{Found, Kind, read::seen, table::regex};
use regex::bytes::{Match, Regex};
use std::sync::LazyLock;

/// Where a key begins or ends, and where one was that is hidden already: no other goes on over it.
static MARK: LazyLock<Regex> = LazyLock::new(|| regex(&format!("-----(?:BEGIN|END) [A-Z ]*PRIVATE KEY(?: BLOCK)?-----|{}", regex::escape(Kind::PrivateKey.word()))));
/// A line of a key, or a field at its head.
static KEY_LINE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:(?:[A-Za-z0-9+/=]|\\[nr])+|(?:Proc-Type|DEK-Info|Version|Comment|Hash|Charset): .*)$"));
/// Nothing else has so many of its letters.
static LONG_LINE: LazyLock<Regex> = LazyLock::new(|| regex("[A-Za-z0-9+/]{40}"));

fn begins(mark: &Match) -> bool {
    mark.as_bytes().starts_with(b"-----BEGIN")
}

fn ends(mark: &Match) -> bool {
    mark.as_bytes().starts_with(b"-----END")
}

/// The end of a key that began before this text.
pub(super) fn end_of_a_cut_one(text: &str) -> Option<usize> {
    MARK.find(text.as_bytes()).filter(ends).map(|it| it.end())
}

/// Each key from mark to mark. Where one mark is missing, since the text was cut, as far as the lines look like a key: a mark
/// alone is only a word about keys.
pub(super) fn keys(text: &str) -> Vec<Found> {
    let marks: Vec<_> = MARK.find_iter(text.as_bytes()).collect();
    let mut all = vec![];
    let mut last_end = 0;
    let mut n = 0;
    while let Some(mark) = marks.get(n) {
        let next = marks.get(n + 1);
        n += 1;
        let line_of = |mark: &Match, from: usize| text[from..mark.start()].rfind('\n').map_or(from, |at| from + at + 1);
        let head = &text[line_of(mark, last_end)..mark.start()];
        let key = match next {
            Some(end) if begins(mark) && ends(end) => {
                n += 1;
                mark.start()..end.end()
            }
            _ if begins(mark) => mark.start()..mark.end() + of_a_key(head, text[mark.end()..next.map_or(text.len(), |next| line_of(next, mark.end()))].split_inclusive('\n')),
            _ if ends(mark) => mark.start() - of_a_key(head, text[last_end..mark.start()].split_inclusive('\n').rev())..mark.end(),
            _ => mark.range(),
        };
        last_end = key.end;
        if key != mark.range() {
            // (its first line keeps what stands before it, and its last one its end)
            let start = key.end - text[key.clone()].trim_start().len();
            all.push(Found { at: start..start + text[start..key.end].trim_end().len(), kind: Kind::PrivateKey });
        }
    }
    all
}

/// How many bytes of these lines are a key's, from the one next to its mark. Whoever wrote them may have put a time or a name before
/// each: the same as before the mark, or as before the first long one.
fn of_a_key<'a>(head: &str, lines: impl Iterator<Item = &'a str> + Clone) -> usize {
    let long = lines.clone().take(3).find_map(|line| LONG_LINE.find(line.as_bytes()).map(|it| &line[..it.start()]));
    // (but not what stands for a secret there)
    let heads = ["", head, long.unwrap_or_default()].map(|head| if seen(head, &(0..head.len())).is_none() { head } else { "" });
    let (mut seen, mut sure) = (0, 0);
    for line in lines {
        seen += line.len();
        let mut rests = heads.iter().filter_map(|head| after(head, line)).map(str::trim);
        if LONG_LINE.is_match(line.as_bytes()) || rests.clone().any(|rest| KEY_LINE.is_match(rest.as_bytes())) {
            sure = seen;
        } else if !rests.any(str::is_empty) {
            break;
        }
    }
    sure
}

/// What follows in a line that begins like this, but for the digits.
fn after<'a>(mut head: &str, mut line: &'a str) -> Option<&'a str> {
    let digits = |c: char| c.is_ascii_digit();
    while let Some(c) = head.chars().next() {
        if digits(c) {
            (head, line) = (head.trim_start_matches(digits), line.strip_prefix(digits)?.trim_start_matches(digits));
        } else {
            (head, line) = (&head[c.len_utf8()..], line.strip_prefix(c)?);
        }
    }
    Some(line)
}
