//! The syntax tree the brackets and the growing selection go by. The component has one of its own and
//! keeps it to itself; this one is made beside the main thread, when it is asked for.

use std::ops::Range;

use gpui_kit::component::{
    highlighter::LanguageRegistry,
    input::{Rope, RopeExt as _},
};
use tree_sitter::{Node, Parser, Tree};

/// How far a bracket's other half is looked for in a text with no grammar.
const SCAN_MAX: usize = 100_000;

const PAIRS: [(char, char); 3] = [('(', ')'), ('[', ']'), ('{', '}')];

/// The tree of `text`; None when the language has no grammar.
pub fn parse(language: &str, text: &Rope) -> Option<Tree> {
    let grammar = LanguageRegistry::singleton().language(language)?.language?;
    let mut parser = Parser::new();
    parser.set_language(&grammar).ok()?;
    parser.parse(text.to_string(), None)
}

/// The bracket at `at` and the pair it is of.
fn bracket(text: &Rope, at: usize) -> Option<(char, char, bool)> {
    let c = text.char_at(at)?;
    PAIRS.iter().find_map(|&(open, close)| (c == open || c == close).then_some((open, close, c == open)))
}

/// Where the bracket beside the caret is: the one after it, else the one before.
pub fn bracket_beside(text: &Rope, caret: usize) -> Option<usize> {
    [Some(caret), caret.checked_sub(1)].into_iter().flatten().find(|at| bracket(text, *at).is_some())
}

/// Where the other half of the bracket at `at` is. One in a string or a comment has none, where a grammar
/// knows that.
pub fn other_half(text: &Rope, tree: Option<&Tree>, at: usize) -> Option<usize> {
    let (open, close, opens) = bracket(text, at)?;
    let Some(tree) = tree else { return scan(text, at, open, close, opens) };
    let node = tree.root_node().descendant_for_byte_range(at, at + 1)?;
    let is = |node: &Node, c: char| node.byte_range().len() == 1 && node.kind().len() == 1 && node.kind().starts_with(c);
    if !is(&node, if opens { open } else { close }) {
        return None;
    }
    // of one parent, and with as many opened as closed between
    let mut depth = 0;
    let mut next = Some(node);
    while let Some(node) = next {
        if is(&node, if opens { open } else { close }) {
            depth += 1;
        } else if is(&node, if opens { close } else { open }) {
            depth -= 1;
            if depth == 0 {
                return Some(node.start_byte());
            }
        }
        next = if opens { node.next_sibling() } else { node.prev_sibling() };
    }
    None
}

fn scan(text: &Rope, at: usize, open: char, close: char, opens: bool) -> Option<usize> {
    let mut depth = 0isize;
    let mut seen = |place: usize, c: char| {
        depth += isize::from(c == open) - isize::from(c == close);
        (depth == 0 && (c == open || c == close)).then_some(place)
    };
    if opens {
        let mut place = at;
        text.slice(at..boundary(text, at + SCAN_MAX)).chars().find_map(|c| {
            let found = seen(place, c);
            place += c.len_utf8();
            found
        })
    } else {
        let before = text.slice(boundary(text, at.saturating_sub(SCAN_MAX))..at + 1).to_string();
        let from = at + 1 - before.len();
        before.char_indices().rev().find_map(|(i, c)| seen(from + i, c))
    }
}

/// The brackets the caret is between: the closest that are one node's.
fn around(tree: &Tree, caret: usize) -> Option<(usize, usize)> {
    let mut node = tree.root_node().descendant_for_byte_range(caret, caret)?;
    loop {
        let mut cursor = node.walk();
        let halves: Vec<Node> = node.children(&mut cursor).filter(|n| !n.is_named() && n.byte_range().len() == 1).collect();
        for (open, close) in PAIRS {
            let is = |n: &&Node, c: char| n.kind().starts_with(c);
            let from = halves.iter().rfind(|n| is(n, open) && n.end_byte() <= caret);
            let to = halves.iter().find(|n| is(n, close) && n.start_byte() >= caret);
            if let (Some(from), Some(to)) = (from, to) {
                return Some((from.start_byte(), to.start_byte()));
            }
        }
        node = node.parent()?;
    }
}

/// Where the caret goes from `caret` to be at the other half of its bracket, on the same side of the pair
/// (in or out): so the next press comes back. Away from any bracket, to the end of what it is in.
pub fn jump(text: &Rope, tree: Option<&Tree>, caret: usize) -> Option<usize> {
    // the one the caret is outside of first, as the highlight has it
    if let Some(at) = bracket_beside(text, caret)
        && let Some(other) = other_half(text, tree, at)
    {
        let opens = other > at;
        let outside = opens == (caret == at);
        return Some(if outside == opens { other + 1 } else { other });
    }
    tree.and_then(|tree| around(tree, caret)).map(|(_, close)| close)
}

/// The smallest thing of the language that is more than `selected`: the word, then what has it, up to the
/// whole text. Without a grammar: the word, the line, the text.
pub fn grown(text: &Rope, tree: Option<&Tree>, selected: &Range<usize>) -> Range<usize> {
    let more = |r: &Range<usize>| r.start <= selected.start && r.end >= selected.end && r.len() > selected.len();
    if selected.is_empty()
        && let Some(word) = text.word_range(selected.start).filter(more)
    {
        return word;
    }
    if let Some(tree) = tree {
        let mut node = tree.root_node().descendant_for_byte_range(selected.start, selected.end);
        while let Some(n) = node {
            // (a node may end with its line's break)
            let range = n.byte_range();
            let whole = text.slice(range.start..range.end.min(text.len())).to_string();
            let end = range.start + whole.trim_end().len();
            // what is between two brackets or quotes comes before them
            let inner = n
                .child(0)
                .zip(n.child(n.child_count().saturating_sub(1) as _))
                .filter(|(a, b)| a.id() != b.id() && !a.is_named() && !b.is_named() && a.byte_range().len() == 1 && b.byte_range().len() == 1);
            if let Some((a, b)) = inner {
                let between = text.slice(a.end_byte()..b.start_byte()).to_string();
                let start = a.end_byte() + between.len() - between.trim_start().len();
                let within = start..(start + between.trim().len());
                if more(&within) {
                    return within;
                }
            }
            if more(&(range.start..end)) {
                return range.start..end;
            }
            node = n.parent();
        }
    } else {
        let row = text.offset_to_point(selected.start).row;
        let start = text.line_start_offset(row);
        let end = start + text.slice_line(row).to_string().trim_end().len();
        if more(&(start..end)) {
            return start..end;
        }
    }
    0..text.len()
}

/// The start of the character `at` is in.
fn boundary(text: &Rope, at: usize) -> usize {
    let at = at.min(text.len());
    (0..4).filter_map(|back| at.checked_sub(back)).find(|at| text.is_char_boundary(*at)).unwrap_or(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    // the grammar gpui-component always has
    const JSON: &str = "{\"a\": [1, {\"b\": \"(]é\"}, []], // ) }\n  \"c\": {}}\n";

    #[test]
    fn halves_find_each_other_and_a_jump_comes_back() {
        let text = Rope::from_str(JSON);
        let tree = parse("json", &text).unwrap();
        let (mut paired, mut alone) = (0, 0);
        for at in (0..text.len()).filter(|at| bracket(&text, *at).is_some()) {
            let Some(other) = other_half(&text, Some(&tree), at) else {
                alone += 1;
                continue;
            };
            paired += 1;
            assert_eq!(other_half(&text, Some(&tree), other), Some(at));
            for caret in [at, at + 1] {
                if bracket_beside(&text, caret) == Some(at) {
                    let there = jump(&text, Some(&tree), caret).unwrap();
                    assert!((other..=other + 1).contains(&there), "{caret} to {there}, not {other}");
                    if bracket_beside(&text, there) == Some(other) {
                        assert_eq!(jump(&text, Some(&tree), there), Some(caret));
                    }
                }
            }
        }
        assert_eq!((paired, alone), (10, 4), "those in a string and a comment are of nothing");
    }

    /// With no grammar the brackets are counted; where none is in a string, that is the same.
    #[test]
    fn counting_finds_what_the_grammar_does() {
        let text = Rope::from_str("[[1], {\"é\": [2]}, []]\n");
        let tree = parse("json", &text).unwrap();
        for at in (0..text.len()).filter(|at| bracket(&text, *at).is_some()) {
            assert_eq!(other_half(&text, None, at), other_half(&text, Some(&tree), at), "at {at}");
        }
        assert_eq!(other_half(&Rope::from_str("(()"), None, 0), None);
    }

    #[test]
    fn a_selection_grows_to_the_whole_text() {
        let text = Rope::from_str(JSON);
        for tree in [parse("json", &text), None] {
            for at in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
                let (mut r, mut steps) = (at..at, 0);
                while r != (0..text.len()) {
                    let next = grown(&text, tree.as_ref(), &r);
                    assert!(next.start <= r.start && next.end >= r.end && next.len() > r.len(), "{r:?} to {next:?}");
                    (r, steps) = (next, steps + 1);
                }
                assert!(steps <= 20);
            }
        }
    }
}
