//! Secrets in a text that a program printed, or that somebody wrote: where they are.
//!
//! A shape is enough for a token that says what it is. Everything else is known by what stands before it, so a text is
//! looked at whole and cut afterwards, and whoever has a terminal's output takes the escapes out first ([`plain`]).

use regex::bytes::{CaptureLocations, Regex, RegexBuilder};
use std::{borrow::Cow, ops::Range, sync::LazyLock};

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
    let mut all = keys(text);
    for rule in RULES.iter() {
        rule.look(text, &mut all);
    }
    // (what begins at the same place is what the first rule says)
    all.sort_by_key(|it| it.at.start);
    all.dedup_by(|next, last| {
        let overlap = next.at.start < last.at.end;
        last.at.end = if overlap { last.at.end.max(next.at.end) } else { last.at.end };
        overlap
    });
    debug_assert!(all.iter().all(|it| !it.at.is_empty() && text.get(it.at.clone()).is_some()), "a find is no part of the text");
    all
}

// ---- what is known by a word, a mark or its shape

/// The names that tell a secret, beside `password`.
const NAMES: &str = "(?:secret|token|api[_-]?key|access[_-]?key|private[_-]?key|credentials?|auth(?:orization)?)";
/// What makes a value of a name. An empty one after `=` ends with its line: the next line is another name's.
const IS: &str = r#"\\?["']?[ \t]*(?:(?::=|=>?)[ \t]*|:\s*)"#;
/// A value in quotes, as a shell, JSON or SQL writes it. The first group that is there is the secret.
const QUOTED: &str = r#"\\"((?:[^"\\\n]|\\[^"\n])+)\\"|"((?:[^"\\\n]|\\[^\n])+)"|'((?:[^'\n]|'')+)'"#; // (`\"`: the text is in quotes itself)
/// One without. A quote before it lacks its other half.
const BARE: &str = r#"\\?["']?((?:[^\s"'`,;\\]|\\[^\s"'`])+)"#;
/// What stands between a flag and its value: a space, `=`, a line that goes on, or the next item of a list.
const NEXT: &str = r#"(?:[ \t]*=[ \t]*|["'],\s*|(?:[ \t]|\\\r?\n)+)"#;
/// The rest of a command, up to the next one.
const COMMAND: &str = r#"(?:[^\n;|&"'\\]|\\\r?\n|\\[^\n]|"[^"\n]*"|'[^'\n]*'|["'\\])*"#;
/// What else belongs to a value that began like a secret.
const REST: &str = r#"[^\s"'`,;&()<>{}\[\]|\\:]*"#;

struct Rule {
    /// Where to look. Everywhere, if it doesn't say.
    within: Option<Regex>,
    /// Its first group that is there is the secret.
    secret: Regex,
    kind: Kind,
    is_one: fn(before: &str, value: &str, after: &str) -> bool,
}

static RULES: LazyLock<Vec<Rule>> = LazyLock::new(|| {
    let rule = |secret: String| Rule { within: None, secret: regex(&secret), kind: Kind::Plain, is_one: |_, _, _| true };
    let command = |names: &str, secret: String| Rule {
        within: Some(regex(&format!(r"(?i)\b(?:{names})\b{COMMAND}"))),
        is_one: |_, value, _| !value.starts_with('-'),
        ..rule(secret)
    };
    let value = format!("(?:{QUOTED}|{BARE})");
    vec![
        // ---- by what stands before it: a header, a flag, a variable, an address
        rule(format!(r#"(?i)authorization{IS}\\?["']?(?:bearer|basic|token|api-?key|negotiate)\s+{value}"#)),
        // (this says more than that something is a password)
        Rule { kind: Kind::Jwt, ..rule(token(r"eyJ[A-Za-z0-9_-]{10,}(?:\.[A-Za-z0-9_-]+)+")) },
        rule(format!(r#"(?i)\bx-[a-z0-9-]*(?:key|token|secret|auth[a-z-]*)\\?["']?[ \t]*:[ \t]*{value}"#)),
        Rule {
            is_one: |_, value, _| value.contains('=') || is_mixed(value),
            ..rule(r#"(?i)\bcookie\\?["']?[ \t]*:[ \t]*\\?["']?([^\s=;"'`]+=[^\s;"'`]*(?:;[ \t]*[^\s=;"'`]+=[^\s;"'`]*)*|[^\s=;"'`]+)"#.into())
        },
        Rule { is_one: |_, value, _| value.len() >= 16 || is_mixed(value), ..rule(format!(r#"(?i)\bbearer\s+\\?["']?([a-z0-9._+/=-]{{8,}}{REST})"#)) },
        Rule {
            is_one: |before, value, _| !before.ends_with([' ', '\t', '\n']) || !FLAG.is_match(value.as_bytes()),
            ..rule(format!(r"(?i)--(?:passw(?:or)?d|token|api[_-]?key|secret|(?:auth|access|refresh)[_-]?token|bearer){NEXT}{value}"))
        },
        rule(format!(r"(?:PASSW(?:OR)?D|SECRET|TOKEN|API_?KEY|ACCESS_?KEY|SECRET_?KEY|PRIVATE_?KEY|CREDENTIALS?)={value}")),
        rule(format!(
            r"(?i)\b(?:PGPASSWORD|MYSQL_PWD|REDISCLI_AUTH|DB_PASS(?:WORD)?|STRIPE_KEY|OPENAI_API_KEY|ANTHROPIC_API_KEY|AWS_SECRET_ACCESS_KEY|PRIVATE_KEY|CLIENT_SECRET)[ \t]*=[ \t]*{value}"
        )),
        rule(format!(r#"(?i)[?&#][a-z0-9_.%-]*(?:passw(?:or)?d|{NAMES})=([^&\s"'`#<>]+)"#)),
        // (a number before the path is a port. An address may be without a user, and what isn't encoded may have an @ or a / in it)
        rule(r#"://[^:@/\s"'\[]*:((?:[^@\s"'/?#]*[^@\s"'/?#0-9][^@\s"'/?#]*[/?#][^@\s"']*|[^@\s"'/?#]+)(?:@[^@\s"'/?#,]+)*)@"#.into()),
        // ---- by the command that it is given to
        command("mysql(?:dump|admin)?|mariadb|sshpass", format!(r#"[\s"']-p(?:["'],)?[ \t]*{value}"#)),
        command("redis-cli", format!(r#"[\s"']-a(?:["'],)?[ \t]+{value}"#)),
        command("curl|wget", format!(r#"[\s"'](?:--user{NEXT}|-u(?:["'],)?(?:[ \t=]|\\\r?\n)*|-[A-Za-z]{{1,5}}u[ \t]+){value}"#)),
        rule(format!(r#"[\s"'](?:--user{NEXT}["']?|-u)([A-Za-z_][^\s"'`,;:/]*:[^\s"'`,;/][^\s"'`,;]*)"#)),
        // ---- by its shape
        rule(token(concat!(
            r"AKIA[A-Za-z0-9_-]{8,}|gh[pousr]_[A-Za-z0-9_-]{8,}|github_pat_[A-Za-z0-9_]{40,}|xox[abprs]-[A-Za-z0-9_-]{8,}|AIza[A-Za-z0-9_-]{8,}",
            r"|sk-(?:ant|proj)-[A-Za-z0-9_-]{8,}|sk-[A-Za-z0-9_-]{20,}|sk-[A-Za-z]{0,9}[0-9][A-Za-z0-9]{9,}",
            r"|glpat-[A-Za-z0-9_-]{20,}|hf_[A-Za-z0-9]{20,}|npm_[A-Za-z0-9]{20,}"
        ))),
        rule(r"\b([rs]k_(?:live|test)_[A-Za-z0-9]+)".into()),
        // ---- by a name before it. In quotes it is one, whatever it looks like. Without, words and code look like that too
        rule(format!(r#"(?i)(?:passw(?:or)?d{IS}|(?:secret|(?:api|access|private)[_-]?key)\\?["'][ \t]*:\s*)(?:{QUOTED})"#)),
        Rule {
            is_one: |before, value, after| {
                (before.ends_with('=') || value.len() >= 12 || value.len() >= 4 && value.bytes().any(|c| c.is_ascii_digit())) && !is_code(value, after)
            },
            ..rule(format!(r#"(?i)passw(?:or)?d{IS}\\?["']?([a-z0-9_+/=.@!#$%^*?~:-]+[^\s"'`,;&()<>{{}}\[\]|\\]*)"#))
        },
        Rule {
            is_one: |_, value, after| (value.len() >= 12 || value.len() >= 8 && is_mixed(value)) && !is_code(value, after),
            ..rule(format!(r#"(?i){NAMES}{IS}\\?["']?([a-z0-9_+/=.-]{{8,}}{REST})"#))
        },
    ]
});

/// A shape that begins a word, or follows `_` or the `\n` of a text within quotes.
fn token(shape: &str) -> String {
    format!(r"(?:\b|_|\\[nrt])({shape})")
}

/// Text is looked at as bytes: `\s`, `\b` and capitals are ASCII's, which is quick, and any other character is one of a word's.
fn regex(pattern: &str) -> Regex {
    RegexBuilder::new(pattern).unicode(false).build().expect("a pattern of ours")
}

impl Rule {
    fn look(&self, text: &str, all: &mut Vec<Found>) {
        let mut groups = self.secret.capture_locations();
        match &self.within {
            None => self.look_in(text, 0..text.len(), &mut groups, all),
            Some(within) => within.find_iter(text.as_bytes()).for_each(|it| self.look_in(text, it.range(), &mut groups, all)),
        }
    }

    fn look_in(&self, text: &str, part: Range<usize>, groups: &mut CaptureLocations, all: &mut Vec<Found>) {
        let bytes = &text.as_bytes()[..part.end];
        let mut from = part.start;
        while let Some(whole) = self.secret.captures_read_at(groups, bytes, from) {
            let (start, end) = (1..groups.len()).find_map(|group| groups.get(group)).expect("each pattern has a group that is the secret");
            let value = &text[start..end];
            let is_one = value.len() > LONGEST_NAME || !NONE.is_match(value.as_bytes()) && (self.is_one)(&text[..start], value, &text[end..]);
            if is_one {
                all.push(Found { at: start..end, kind: self.kind });
            }
            // (what isn't one may be the name of the next)
            from = if is_one { whole.end() } else { start.max(from + 1) };
        }
    }
}

/// Whatever is longer than this is no name and no word, so nothing long is ever read again to look for the next one in it.
const LONGEST_NAME: usize = 128;
/// Another flag, where the value of one would stand.
static FLAG: LazyLock<Regex> = LazyLock::new(|| regex("^(?:--[A-Za-z][A-Za-z0-9-]*(?:=.*)?|-[A-Za-z]{1,6})$"));
/// What stands where a secret would, and is none: the name of a variable, a place to fill in, yes and no, dots.
static NONE: LazyLock<Regex> = LazyLock::new(|| {
    regex(concat!(
        r"^(?:(?:(?:\$[A-Z_]+|\$\{[A-Z_][A-Z0-9_]*\}):?)+|\$\(.*|<[^<>]*>|\{[A-Za-z_.]*\}",
        r"|(?i:true|false|yes|no|on|off|none|null|nil)|(?:[-*.=>|]|•|…)*)$"
    ))
});

/// Letters and digits, as few words have them.
fn is_mixed(value: &str) -> bool {
    value.bytes().any(|c| c.is_ascii_digit()) && value.bytes().any(|c| c.is_ascii_alphabetic())
}

/// `secret = successor_secret(…)`, `token: Token::new(…)`, or the next line's name.
fn is_code(value: &str, after: &str) -> bool {
    let is_name = value.bytes().all(|c| c.is_ascii_alphabetic() || matches!(c, b'_' | b'.' | b':'));
    is_name && (after.starts_with(['(', '<', ':']) || value.contains("::") || value.ends_with(':'))
}

// ---- private keys

static KEY_MARK: LazyLock<Regex> = LazyLock::new(|| regex("-----(?:BEGIN|END) [A-Z ]*PRIVATE KEY(?: BLOCK)?-----"));
/// A line of a key: nothing but its letters, or many of them after a time or a name, or a field at its head.
static KEY_LINE: LazyLock<Regex> = LazyLock::new(|| regex(r"^(?:(?:[A-Za-z0-9+/=]|\\[nr])+|.*[A-Za-z0-9+/]{40}.*|(?:Proc-Type|DEK-Info|Version|Comment|Hash|Charset): .*)$"));

/// Each key from mark to mark. Where one mark is missing, since the text was cut, as far as the lines look like a key: a mark
/// alone is only a word about keys.
fn keys(text: &str) -> Vec<Found> {
    let marks: Vec<_> = KEY_MARK.find_iter(text.as_bytes()).map(|it| (it.range(), it.as_bytes().starts_with(b"-----BEGIN"))).collect();
    let mut all = vec![];
    let mut last_end = 0;
    let mut n = 0;
    while let Some((mark, begins)) = marks.get(n) {
        let next = marks.get(n + 1);
        n += 1;
        let key = match next {
            Some((end, false)) if *begins => {
                n += 1;
                mark.start..end.end
            }
            _ if *begins => mark.start..mark.end + of_a_key(text[mark.end..next.map_or(text.len(), |(next, _)| next.start)].split_inclusive('\n')),
            _ => mark.start - of_a_key(text[last_end..mark.start].split_inclusive('\n').rev())..mark.end,
        };
        last_end = key.end;
        if key != *mark {
            // (its last line keeps its end)
            all.push(Found { at: key.start..key.start + text[key].trim_end().len(), kind: Kind::PrivateKey });
        }
    }
    all
}

/// How many bytes of these lines are a key's, from the one next to its mark.
fn of_a_key<'a>(lines: impl Iterator<Item = &'a str>) -> usize {
    let (mut seen, mut sure) = (0, 0);
    for line in lines {
        seen += line.len();
        let words = line.trim();
        if KEY_LINE.is_match(words.as_bytes()) {
            sure = seen;
        } else if !words.is_empty() {
            break;
        }
    }
    sure
}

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
#[derive(Clone, PartialEq, Eq, Debug, Default)]
pub struct Lines {
    pub text: String,
    pub found: Vec<Found>,
}

/// So much before what may be kept is looked at too: what tells a secret can stand there.
const BEFORE: usize = 64 << 10;
/// Whatever begins so far after a cut isn't harmed by it.
const HARMED: usize = 16 << 10;

/// The last lines of what a program printed that say something, as a terminal shows them. Only whole ones that fit in `bytes`,
/// but of a last line that is longer, its end. A secret is in there whole or not at all, and counts as part of one line.
///
/// `text` begins where the output does, or with a line of it.
pub fn last_lines(text: &str, lines: usize, bytes: usize) -> Lines {
    let (window, is_cut) = window(text, bytes);
    let text = plain(window);
    let found = found(&text);
    let says_something = |line: &Range<usize>| !text[line.clone()].trim().is_empty();
    let mut all = lines_of(&text, &found);
    all.retain(says_something);
    if is_cut {
        // The first line lacks its beginning, and the second may lack what told a secret on it.
        all.iter_mut().take(2).for_each(|line| line.start = line.start.max(outside(&text, &found, HARMED)).min(line.end));
        all.retain(says_something);
    }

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

/// The end of the text that is looked at, and whether its first line was cut.
fn window(text: &str, bytes: usize) -> (&str, bool) {
    let from = text.ceil_char_boundary(text.len().saturating_sub(bytes.saturating_add(BEFORE)));
    let window = &text[from..];
    match window.find(['\n', '\r']) {
        // (a line that is drawn again begins anew, and what was there before is gone)
        Some(at) if from > 0 && window[at..].starts_with('\r') && !window[at..].starts_with("\r\n") => (&window[at + 1..], false),
        _ => (window, from > 0),
    }
}

/// The lines, without the spaces at their ends. One that ends within a secret goes on.
fn lines_of(text: &str, found: &[Found]) -> Vec<Range<usize>> {
    let mut start = 0;
    let ends = text.match_indices('\n').map(|(at, _)| at).filter(|at| secret_at(found, *at).is_none()).chain([text.len()]);
    ends.map(|end| std::mem::replace(&mut start, end + 1)..end).map(|line| line.start..line.start + text[line].trim_ascii_end().len()).collect()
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
        let first = found.partition_point(|it| it.at.start < line.start);
        for it in found[first..].iter().take_while(|it| it.at.end <= line.end) {
            let start = out.text.len() + it.at.start - line.start;
            out.found.push(Found { at: start..start + it.at.len(), kind: it.kind });
        }
        out.text.push_str(&text[line.clone()]);
    }
    out
}
