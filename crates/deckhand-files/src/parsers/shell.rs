//! Shell commands, taken apart as far as Deckhand needs: which programs a command starts, and with which words.
//!
//! No shell is imitated. Where this guards something, it is one guard of several, and it errs on the side of
//! seeing more ([`Mode::Secrets`]).

use std::collections::VecDeque;

/// What the parts are for.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Mode {
    /// To say what a command does: `$(…)` stays whole, and comments and here-documents are left out.
    Meaning,
    /// To find a secret in it: nothing is left out, and what is in `$(…)` and in backticks is a command too.
    Secrets,
}

/// How deep commands within commands are followed. Deeper ones are still in the text of those around them.
const DEEPEST: usize = 4;

#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Word {
    pub text: String,
    /// Whether any of it was in quotes: `"while"` is no `while`.
    pub quoted: bool,
}

/// Why a line isn't a list of words.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Unfinished {
    SingleQuote,
    DoubleQuote,
    Backslash,
}

/// Where a `$(` at `at` ends, and whether it does.
fn after_substitution(text: &[u8], at: usize) -> (usize, bool) {
    let mut at = at + 2;
    let mut depth = 1;
    let mut quote = 0;
    while at < text.len() && depth > 0 {
        let c = text[at];
        if c == b'\\' && quote != b'\'' && at + 1 < text.len() {
            at += 2;
            continue;
        }
        match c {
            _ if quote != 0 => quote = if c == quote { 0 } else { quote },
            b'\'' | b'"' => quote = c,
            b'(' => depth += 1,
            b')' => depth -= 1,
            _ => {}
        }
        at += 1;
    }
    (at, depth == 0)
}

/// Where a backtick at `at` ends, and whether it does.
fn after_backtick(text: &[u8], at: usize) -> (usize, bool) {
    let mut at = at + 1;
    while at < text.len() {
        match text[at] {
            b'\\' if at + 1 < text.len() => at += 2,
            b'`' => return (at + 1, true),
            _ => at += 1,
        }
    }
    (at, false)
}

/// Where the command that starts at `at` ends, if one does: `$(…)` or one in backticks. And where its inside does.
fn inner_command(text: &[u8], at: usize) -> Option<(usize, std::ops::Range<usize>)> {
    let (start, (end, is_closed)) = match text[at] {
        b'$' if text.get(at + 1) == Some(&b'(') => (at + 2, after_substitution(text, at)),
        b'`' => (at + 1, after_backtick(text, at)),
        _ => return None,
    };
    Some((end, start..if is_closed { end - 1 } else { end }))
}

/// The commands of a line, as `;`, `&`, `|`, `&&`, `||` and new lines part them.
pub fn commands(line: &str, mode: Mode) -> Vec<String> {
    let mut out = Vec::new();
    match mode {
        Mode::Meaning => part(&without_here_documents(line), mode, 0, &mut out),
        Mode::Secrets => part(line, mode, 0, &mut out),
    }
    out
}

fn part(line: &str, mode: Mode, depth: usize, out: &mut Vec<String>) {
    if depth > DEEPEST {
        return;
    }
    let text = line.as_bytes();
    let mut quote = 0;
    let mut starts_word = true;
    let (mut start, mut at) = (0, 0);
    let push = |out: &mut Vec<String>, from: usize, to: usize| {
        let command = line[from..to].trim();
        if !command.is_empty() && !(mode == Mode::Meaning && command.starts_with('#')) {
            out.push(command.to_owned());
        }
    };
    while at < text.len() {
        let c = text[at];
        let is_word_start = std::mem::replace(&mut starts_word, false);
        if quote == b'\'' {
            quote = if c == b'\'' { 0 } else { quote };
            at += 1;
        } else if c == b'\\' && at + 1 < text.len() {
            // (the next character may be a long one)
            at += 1 + line[at + 1..].chars().next().map_or(0, char::len_utf8);
        } else if let Some((end, inside)) = inner_command(text, at) {
            if mode == Mode::Secrets {
                part(&line[inside], mode, depth + 1, out);
            }
            at = end;
        } else if quote == b'"' {
            quote = if c == b'"' { 0 } else { quote };
            at += 1;
        } else {
            let next = text.get(at + 1);
            let ends = match c {
                b';' | b'\n' => 1,
                b'|' => 1 + usize::from(next == Some(&b'|')),
                // `2>&1` and `<&0` are no end
                b'&' if at > 0 && matches!(text[at - 1], b'>' | b'<') => 0,
                b'&' => 1 + usize::from(next == Some(&b'&')),
                b'#' if mode == Mode::Meaning && is_word_start => text[at..].iter().position(|c| *c == b'\n').map_or(text.len() - at, |n| n + 1),
                _ => 0,
            };
            if ends > 0 {
                push(out, start, at);
                start = at + ends;
            }
            if matches!(c, b'\'' | b'"') {
                quote = c;
            }
            starts_word = ends > 0 || matches!(c, b' ' | b'\t' | b'\r');
            at += ends.max(1);
        }
    }
    push(out, start, text.len());
}

/// `line` without the bodies of its here-documents: a script in one isn't a command of this shell.
fn without_here_documents(line: &str) -> String {
    let mut out: Vec<&str> = Vec::new();
    let mut waiting: VecDeque<(String, bool)> = [].into();
    for line in line.split('\n') {
        if let Some((end, is_indented)) = waiting.front() {
            let line = line.trim_end_matches('\r');
            if line == end || (*is_indented && line.trim_start_matches('\t') == end) {
                waiting.pop_front();
            }
            continue;
        }
        out.push(line);
        waiting.extend(here_documents(line));
    }
    out.join("\n")
}

/// The words that end the here-documents which a line starts, and whether tabs may be before them.
fn here_documents(line: &str) -> Vec<(String, bool)> {
    let text = line.as_bytes();
    let mut found = Vec::new();
    let mut quote = 0;
    let mut at = 0;
    while at < text.len() {
        let c = text[at];
        if c == b'\\' && quote != b'\'' {
            at += 2;
            continue;
        }
        if quote != 0 {
            quote = if c == quote { 0 } else { quote };
        } else if matches!(c, b'\'' | b'"') {
            quote = c;
        } else if c == b'#' && (at == 0 || matches!(text[at - 1], b' ' | b'\t')) {
            break;
        } else if text[at..].starts_with(b"<<<") {
            at += 2;
        } else if text[at..].starts_with(b"<<") {
            let is_indented = text.get(at + 2) == Some(&b'-');
            let rest = line[at + 2 + usize::from(is_indented)..].trim_start_matches([' ', '\t']);
            let end = rest.len() - after_word(rest).len();
            let word: String = words(&rest[..end], Mode::Meaning).into_iter().map(|word| word.text).collect();
            if !word.is_empty() {
                found.push((word, is_indented));
            }
            at = line.len() - rest.len() + end;
            continue;
        }
        at += 1;
    }
    found
}

/// What follows the first word of `text`.
fn after_word(text: &str) -> &str {
    let mut quote = None;
    let mut chars = text.char_indices();
    while let Some((at, c)) = chars.next() {
        match quote {
            Some(open) => quote = (c != open).then_some(open),
            None if matches!(c, '\'' | '"') => quote = Some(c),
            None if c == '\\' => drop(chars.next()),
            None if matches!(c, ' ' | '\t' | '\r' | ';' | '&' | '|' | '>' | '<' | ')') => return &text[at..],
            None => {}
        }
    }
    ""
}

/// The words of a command. What isn't finished is taken as it is.
pub fn words(command: &str, mode: Mode) -> Vec<Word> {
    split_words(command, mode).0
}

/// The words of a line that a person wrote as a program's arguments.
pub fn arguments(line: &str) -> Result<Vec<String>, Unfinished> {
    match split_words(line, Mode::Meaning) {
        (words, None) => Ok(words.into_iter().map(|word| word.text).collect()),
        (_, Some(unfinished)) => Err(unfinished),
    }
}

fn split_words(command: &str, mode: Mode) -> (Vec<Word>, Option<Unfinished>) {
    let mut words = Vec::new();
    let mut word: Option<Word> = None;
    let mut unfinished = None;
    let mut quote = None;
    let mut rest = command;
    while let Some(c) = rest.chars().next() {
        let after = &rest[c.len_utf8()..];
        if quote != Some('\'')
            && mode == Mode::Meaning
            && let Some((end, _)) = inner_command(rest.as_bytes(), 0)
        {
            let whole;
            (whole, rest) = rest.split_at(end);
            word.get_or_insert_with(Word::empty).text.push_str(whole);
            continue;
        }
        rest = after;
        match (quote, c) {
            (Some(open), c) if c == open => quote = None,
            (Some('"'), '\\') if after.starts_with(['$', '`', '"', '\\']) => {
                word.get_or_insert_with(Word::empty).text.push_str(&after[..1]);
                rest = &after[1..];
            }
            (None, '\\') => {
                let escaped = after.chars().next();
                unfinished = escaped.is_none().then_some(Unfinished::Backslash);
                word.get_or_insert_with(Word::empty).text.push(escaped.unwrap_or('\\'));
                rest = &after[escaped.map_or(0, char::len_utf8)..];
            }
            (None, '\'' | '"') => {
                quote = Some(c);
                word.get_or_insert_with(Word::empty).quoted = true;
            }
            (None, ' ' | '\t' | '\r' | '\n') => words.extend(word.take()),
            (None, '#') if mode == Mode::Meaning && word.is_none() => break,
            (_, c) => word.get_or_insert_with(Word::empty).text.push(c),
        }
    }
    words.extend(word);
    let open = quote.map(|quote| if quote == '\'' { Unfinished::SingleQuote } else { Unfinished::DoubleQuote });
    (words, open.or(unfinished))
}

impl Word {
    fn empty() -> Self {
        Self { text: String::new(), quoted: false }
    }
}

/// The words of a command without the parentheses of a group around it: `(git status)`.
pub fn without_group(words: &[Word]) -> Vec<String> {
    let mut texts: VecDeque<(&str, bool)> = words.iter().map(|word| (&*word.text, word.quoted)).collect();
    while let Some((first, false)) = texts.front_mut() {
        *first = first.trim_start_matches('(');
        if !first.is_empty() {
            break;
        }
        texts.pop_front();
    }
    while let Some((last, false)) = texts.back_mut() {
        // (those that close one of its own stay)
        let too_many = last.matches(')').count().saturating_sub(last.matches('(').count());
        let at_end = last.len() - last.trim_end_matches(')').len();
        *last = &last[..last.len() - too_many.min(at_end)];
        if !last.is_empty() {
            break;
        }
        texts.pop_back();
    }
    texts.into_iter().map(|(text, _)| text.to_owned()).collect()
}

/// `argument` as one word, whatever is in it. [`arguments`] gives it back.
pub fn quote(argument: &str) -> String {
    quote_all_but(argument, b"_./:-+@,=%")
}

/// Like [`quote`], but a `~` alone needs no quotes: for a command that is shown or searched, where `~/notes` is to stay
/// what the user wrote. A shell would put the home folder in its place.
pub fn quote_for_reading(argument: &str) -> String {
    quote_all_but(argument, b"_./:-+@,=%~")
}

fn quote_all_but(argument: &str, plain: &[u8]) -> String {
    let is_plain = |c: u8| c.is_ascii_alphanumeric() || plain.contains(&c);
    if !argument.is_empty() && argument.bytes().all(is_plain) {
        return argument.to_owned();
    }
    format!("'{}'", argument.replace('\'', r"'\''"))
}
