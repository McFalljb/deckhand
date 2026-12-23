//! Markdown beyond what its grammar's query gives: front matter as YAML, code blocks in their own language,
//! and what is inside a line (code, links, bold, comments), which the vendored grammar leaves alone.

use std::ops::{ControlFlow, Range};

use tree_sitter::{Node, Query, QueryCursor, QueryCursorOptions, StreamingIterator, Tree};

use crate::highlight::fill;
use crate::languages::Language;
use crate::outline::{Outline, first, lines};
use crate::watch::Watch;
use crate::{Refused, Symbol, SymbolKind, Syntax, Token, parse};

/// More lines than anybody writes between two `---` that are front matter, and not two rules in a text.
const FRONT_MATTER_LINES: usize = 512;
/// Looking for the ends of links and bold takes time that grows with the square of the line. A longer line
/// keeps only the colours of its block.
const LINE_BYTES: usize = 4096; // without its end
/// How far the two halves of a link, or of code in several backticks, may reach.
const PAIR_BYTES: usize = 512;

const BLOCKS: &str = "[(fenced_code_block) (indented_code_block)] @block";

struct FrontMatter {
    all: Range<usize>,
    body: Range<usize>,
    /// The closing line without its line end.
    close: Range<usize>,
}

/// From a first line `---` to a line `---` or `...`, if there is a key between them.
fn front_matter(text: &str) -> Option<FrontMatter> {
    let bare = |line: &str| line.trim_end_matches(['\r', '\n']).trim_end_matches([' ', '\t']).len();
    let first = text.split_inclusive('\n').next()?;
    if &first[..bare(first)] != "---" {
        return None;
    }
    let (mut at, mut has_key) = (first.len(), false);
    for line in text.split_inclusive('\n').take(FRONT_MATTER_LINES).skip(1) {
        if matches!(&line[..bare(line)], "---" | "...") {
            return has_key.then(|| FrontMatter { all: 0..at + line.len(), body: first.len()..at, close: at..at + bare(line) });
        }
        let line_start = line.trim_start_matches([' ', '\t']);
        has_key |= !line_start.starts_with('#') && line_start.find(':').is_some_and(|colon| colon > 0);
        at += line.len();
    }
    None
}

impl Syntax {
    pub(crate) fn paint_markdown(&self, tree: &Tree, text: &str, colours: &mut [Token], watch: &Watch) -> Result<(), Refused> {
        // what has no inline Markdown, in the order of the text
        let mut blocks: Vec<Range<usize>> = Vec::new();
        if let Some(front) = front_matter(text) {
            fill(colours, front.all.clone(), Token::Plain, watch)?;
            fill(colours, 0..3, Token::Punctuation, watch)?;
            fill(colours, front.close, Token::Punctuation, watch)?;
            self.paint_part(Language::YAML, front.body, text, colours, watch)?;
            blocks.push(front.all);
        }
        let front_end = blocks.first().map_or(0, |front| front.end);

        let query = self.markdown_blocks.get_or_init(|| Query::new(&Language::MARKDOWN.grammar(), BLOCKS).expect("this query fits the grammar: tested"));
        let mut go_on = |_: &_| -> ControlFlow<()> { watch.go_on() };
        let options = QueryCursorOptions::new().progress_callback(&mut go_on);
        let mut cursor = QueryCursor::new();
        let mut found = cursor.matches_with_options(query, tree.root_node(), text.as_bytes(), options);
        while let Some(block) = found.next() {
            let block = block.captures()[0].node;
            if block.end_byte() <= front_end {
                continue;
            }
            blocks.push(block.byte_range());
            let Some(info) = first(block, &["info_string"]).map(|info| info.byte_range()) else { continue };
            fill(colours, info.clone(), Token::Type, watch)?;
            let language = Language::for_fence(text[info].trim()).filter(|language| *language != Language::MARKDOWN);
            if let (Some(language), Some(code)) = (language, first(block, &["code_fence_content"])) {
                fill(colours, code.byte_range(), Token::Plain, watch)?;
                self.paint_part(language, code.byte_range(), text, colours, watch)?;
            }
        }
        watch.stopped()?;

        blocks.sort_by_key(|block| block.start);
        let mut at = 0;
        for block in blocks {
            if at < block.start {
                paint_inline(&text[at..block.start], &mut colours[at..block.start], watch)?;
            }
            at = at.max(block.end);
        }
        paint_inline(&text[at..], &mut colours[at..], watch)
    }

    /// Paints embedded code, or leaves it plain.
    fn paint_part(&self, language: Language, part: Range<usize>, text: &str, colours: &mut [Token], watch: &Watch) -> Result<(), Refused> {
        if !watch.may_embed(part.len()) {
            return Ok(());
        }
        let (text, colours) = (&text[part.clone()], &mut colours[part]);
        let painted = watch.embedded(|| self.highlights(language).paint(&parse(language, text, watch)?, text, colours, watch))?;
        if painted { Ok(()) } else { fill(colours, 0..text.len(), Token::Plain, watch) }
    }
}

/// Up to where nothing closes what opens before it, for each kind of mark. So the rest of a line, or of a text, is
/// searched once and not again for every mark in it.
#[derive(Default)]
struct Unclosed {
    comment: usize,
    address: usize,
    code: usize,
    stars: usize,
    underscores: usize,
}

/// Paints comments, code, links and bold in text between code blocks. Only a comment may go over a line's end.
fn paint_inline(text: &str, colours: &mut [Token], watch: &Watch) -> Result<(), Refused> {
    let text = text.as_bytes();
    let mut unclosed = Unclosed::default();
    let (mut at, mut line, mut last_link) = (0, 0..0, None);
    while at < text.len() {
        watch.work(1)?;
        if at == 0 || at > line.end {
            line = at..find(&text[at..], b"\n").map_or(text.len(), |n| at + n);
            watch.work(2 * line.len())?;
            if line.len() > LINE_BYTES {
                at = line.end + 1;
                continue;
            }
            last_link = text[line.clone()].windows(2).rposition(|two| two == b"](").map(|n| at + n);
        }
        let before = (at > line.start).then(|| text[at - 1]);
        let rest = &text[at..line.end];
        let (length, token) = match rest.first() {
            None => (1, None),
            Some(b'\\') => (rest.len().min(2), None),
            Some(b'<') if at >= unclosed.comment && rest.starts_with(b"<!--") => {
                let end = find(&text[at + 4..], b"-->").map(|n| 4 + n + 3);
                watch.work(end.unwrap_or(text.len() - at))?;
                if end.is_none() {
                    unclosed.comment = text.len();
                }
                found(end, Token::Comment)
            }
            Some(b'<') if at >= unclosed.address && (rest.starts_with(b"<http://") || rest.starts_with(b"<https://")) => {
                let end = rest.iter().position(|b| matches!(b, b'>' | b' ' | b'\t')).unwrap_or(rest.len());
                watch.work(end)?;
                let closed = rest.get(end) == Some(&b'>');
                if !closed {
                    unclosed.address = at + end;
                }
                found(closed.then_some(end + 1), Token::Link)
            }
            Some(b'`') => {
                let ticks = rest.iter().take_while(|b| **b == b'`').count();
                let end = if ticks > 1 || at >= unclosed.code { code(rest, ticks) } else { None };
                watch.work(end.unwrap_or(if ticks > 1 { PAIR_BYTES } else { 1 }))?;
                if ticks == 1 && end.is_none() {
                    watch.work(rest.len())?;
                    unclosed.code = line.end;
                }
                (end.unwrap_or(ticks), end.map(|_| Token::String))
            }
            Some(b'[' | b'!') if last_link.is_some_and(|last| at < last) => {
                watch.work(2 * PAIR_BYTES)?;
                found(link(rest), Token::Link)
            }
            Some(mark @ (b'*' | b'_')) => {
                let until = if *mark == b'*' { &mut unclosed.stars } else { &mut unclosed.underscores };
                let end = if at >= *until && opens_bold(rest, before) {
                    let end = bold(rest);
                    watch.work(end.unwrap_or(rest.len()))?;
                    if end.is_none() {
                        *until = line.end;
                    }
                    end
                } else {
                    None
                };
                found(end, Token::Heading)
            }
            Some(_) => (1, None),
        };
        if let Some(token) = token {
            fill(colours, at..at + length, token, watch)?;
        }
        at += length;
    }
    Ok(())
}

fn found(length: Option<usize>, token: Token) -> (usize, Option<Token>) {
    (length.unwrap_or(1), length.map(|_| token))
}

fn find(text: &[u8], what: &[u8]) -> Option<usize> {
    text.windows(what.len()).position(|window| window == what)
}

// Each of these takes the rest of a line and gives the length of what it begins with.

/// `` `code` ``, with as many backticks at its end as at its start
fn code(rest: &[u8], ticks: usize) -> Option<usize> {
    let limit = if ticks == 1 { rest.len() } else { rest.len().min(ticks + PAIR_BYTES) };
    let mut at = ticks;
    while at < limit {
        let run = rest[at..].iter().take_while(|b| **b == b'`').count();
        if run == ticks {
            return Some(at + run);
        }
        at += run.max(1);
    }
    None
}

/// `[label](address)` or `![label](address)`
fn link(rest: &[u8]) -> Option<usize> {
    let open = usize::from(rest[0] == b'!');
    if rest.get(open) != Some(&b'[') {
        return None;
    }
    let label = open + closing(&rest[open..], b'[', b']')?;
    if rest.get(label + 1) != Some(&b'(') {
        return None;
    }
    let address = closing(&rest[label + 1..], b'(', b')')?;
    (address > 1).then_some(label + 1 + address + 1)
}

/// Where the bracket that `rest` begins with is closed.
fn closing(rest: &[u8], open: u8, close: u8) -> Option<usize> {
    let (mut at, mut depth) = (1, 1);
    while at < rest.len().min(PAIR_BYTES) {
        match rest[at] {
            b'\\' => at += 1,
            b if b == open => depth += 1,
            b if b == close => depth -= 1,
            _ => {}
        }
        if depth == 0 {
            return Some(at);
        }
        at += 1;
    }
    None
}

/// Not the underscores in `a__b__c`.
fn in_word(mark: u8, beside: Option<&u8>) -> bool {
    mark == b'_' && beside.is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
}

fn opens_bold(rest: &[u8], before: Option<u8>) -> bool {
    let mark = rest[0];
    rest.get(1) == Some(&mark) && rest.get(2).is_some_and(|b| *b != mark && !matches!(b, b' ' | b'\t')) && !in_word(mark, before.as_ref())
}

/// `**bold**` or `__bold__`
fn bold(rest: &[u8]) -> Option<usize> {
    let mark = rest[0];
    let mut at = 2;
    while at + 1 < rest.len() {
        if rest[at] == b'\\' {
            at += 2;
        } else if rest[at] == mark && rest[at + 1] == mark && ![mark, b' ', b'\t'].contains(&rest[at - 1]) && !in_word(mark, rest.get(at + 2)) {
            return Some(at + 2);
        } else {
            at += 1;
        }
    }
    None
}

/// The outline: the headings that aren't in a list or a quote. What a heading is about ends before the next one
/// that isn't below it.
pub(crate) fn headings(tree: &Tree, text: &str, max: usize, watch: &Watch) -> Result<(Vec<Symbol>, bool), Refused> {
    let (front_end, last_line) = (front_matter(text).map_or(0, |front| front.all.end), 1 + text.matches('\n').count() as u32);
    // one more than asked for: it ends those before it
    let mut outline = Outline::new(max.saturating_add(1));
    section(tree.root_node(), text, front_end, last_line, &mut outline, watch)?;
    let (mut symbols, _) = outline.done();
    let mut open: Vec<usize> = Vec::new();
    for next in 0..symbols.len() {
        let (line, depth) = (symbols[next].line, symbols[next].depth);
        while let Some(above) = open.pop_if(|above| symbols[*above].depth >= depth) {
            symbols[above].end_line = line - 1;
        }
        open.push(next);
    }
    let more = symbols.len() > max;
    symbols.truncate(max);
    Ok((symbols, more))
}

/// Sections nest by heading level, so at most six deep.
fn section(node: Node, text: &str, front_end: usize, last_line: u32, outline: &mut Outline, watch: &Watch) -> Result<(), Refused> {
    for child in node.named_children(&mut node.walk()) {
        watch.work(64)?;
        if outline.full() {
            break;
        }
        if child.kind() == "section" {
            section(child, text, front_end, last_line, outline, watch)?;
        } else if let Some((name, level)) = heading(child, text)
            && child.start_byte() >= front_end
        {
            outline.add(name, SymbolKind::Heading, lines(child).0, last_line, level - 1);
        }
    }
    Ok(())
}

/// A heading's text and its level, from 1.
fn heading<'t>(node: Node, text: &'t str) -> Option<(&'t str, u32)> {
    let level = node.named_children(&mut node.walk()).find_map(|part| match part.kind() {
        "atx_h1_marker" | "setext_h1_underline" => Some(1),
        "atx_h2_marker" | "setext_h2_underline" => Some(2),
        "atx_h3_marker" => Some(3),
        "atx_h4_marker" => Some(4),
        "atx_h5_marker" => Some(5),
        "atx_h6_marker" => Some(6),
        _ => None,
    })?;
    let name = text[node.child_by_field_name("heading_content")?.byte_range()].trim();
    // `## Title ##`
    let bare = name.trim_end_matches('#');
    let closed = node.kind() == "atx_heading" && (bare.is_empty() || bare.ends_with([' ', '\t']));
    Some((if closed { bare } else { name }, level))
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    use super::*;
    use crate::Limits;

    /// Steps for each byte, as the watch counts them: the same on every machine.
    fn steps(text: &str) -> usize {
        let asked = AtomicUsize::new(0);
        let limits = Limits {
            bytes: 0,
            embedded_bytes: 0,
            symbols: 0,
            cancelled: &AtomicBool::new(false),
            out_of_time: &|| asked.fetch_add(1, Ordering::Relaxed) == usize::MAX,
            embedded_out_of_time: &|| false,
        };
        paint_inline(text, &mut vec![Token::Plain; text.len()], &Watch::new(&limits)).unwrap();
        asked.into_inner() * Watch::WORK_BETWEEN_CHECKS / text.len()
    }

    /// The search for what closes a mark goes over the rest of the line or of the text. It must do so once, not again
    /// for every mark.
    #[test]
    fn unclosed_marks_are_searched_once() {
        for mark in ["<!-- a", "<http://a", "<https://a", "**a ", "__a ", "`a``", "[a ", "![a ", "[a] (b) "] {
            for line in [40, 4000, 400_000] {
                let line = format!("{}\n", mark.repeat(line / mark.len()));
                let steps = steps(&line.repeat(1 + 400_000 / line.len()));
                assert!(steps < 10, "{steps} steps for each byte of {mark:?} in lines of {}", line.len());
            }
        }
    }
}
