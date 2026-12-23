//! Colours from each grammar's own queries/highlights.scm.
//!
//! For the same bytes the later capture wins, which suits both ways the grammars write their queries: the
//! general pattern first (C, JavaScript, Python) or last (Go). Captures that mean plain text never paint, or
//! the usual `(identifier) @variable` would undo what a better pattern found.

use std::ops::ControlFlow;

use tree_sitter::{Query, QueryCursor, QueryCursorOptions, StreamingIterator, Tree};

use crate::languages::{GRAMMARS, Language};
use crate::watch::Watch;
use crate::{Refused, Span, Token};

/// How many matches may be unfinished at once. Broken code can start one with every word, and each step looks
/// at them all. Past this the oldest are dropped and lose their colour; real code has far fewer.
const MATCHES: u32 = 1024;

/// A language's compiled query.
pub(crate) struct Highlights {
    query: Query,
    /// For each of the query's capture names.
    tokens: Vec<Token>,
}

impl Highlights {
    pub(crate) fn new(language: Language) -> Self {
        let source = GRAMMARS[language.index()].highlights.concat();
        let query = Query::new(&language.grammar(), &source).expect("the vendored queries fit their grammars: tested");
        let tokens = query.capture_names().iter().map(|name| token(name)).collect();
        Self { query, tokens }
    }

    /// Paints `colours`, one for each byte of `text`, which `tree` was parsed from.
    pub(crate) fn paint(&self, tree: &Tree, text: &str, colours: &mut [Token], watch: &Watch) -> Result<(), Refused> {
        let mut go_on = |_: &_| -> ControlFlow<()> { watch.go_on() };
        let options = QueryCursorOptions::new().progress_callback(&mut go_on);
        let mut cursor = QueryCursor::new();
        cursor.set_match_limit(MATCHES);
        let mut captures = cursor.captures_with_options(&self.query, tree.root_node(), text.as_bytes(), options);
        while let Some((found, index)) = captures.next() {
            watch.work(MATCHES as usize)?; // each may have looked at all of them
            let capture = &found.captures()[*index];
            let token = self.tokens[capture.index as usize];
            if token != Token::Plain {
                fill(colours, capture.node.byte_range(), token, watch)?;
            }
        }
        watch.stopped()
    }
}

/// Every write of a colour goes through here, because nested captures can paint the same bytes many times.
pub(crate) fn fill(colours: &mut [Token], range: std::ops::Range<usize>, token: Token, watch: &Watch) -> Result<(), Refused> {
    watch.work(range.len())?;
    colours[range].fill(token);
    Ok(())
}

pub(crate) fn spans(colours: &[Token], watch: &Watch) -> Result<Vec<Span>, Refused> {
    let (mut spans, mut start) = (Vec::new(), 0);
    for run in colours.chunk_by(|a, b| a == b) {
        watch.work(run.len())?;
        let end = start + run.len();
        if run[0] != Token::Plain {
            spans.push(Span { start: start as u32, end: end as u32, token: run[0] });
        }
        start = end;
    }
    Ok(spans)
}

/// The capture names of Neovim and of Tree-sitter's own tool. The whole name counts first, then its first word.
fn token(capture: &str) -> Token {
    match capture {
        "variable.builtin" | "constant.builtin" | "boolean" | "label" => Token::Constant,
        "string.escape" | "escape" | "string.regexp" | "string.special" | "string.special.symbol" | "character.special" => Token::Escape,
        "constructor" => Token::Type,
        "function.macro" | "preproc" | "keyword.directive" => Token::Keyword,
        "text.title" | "text.strong" => Token::Heading,
        "text.uri" | "text.reference" | "markup.link" | "markup.link.url" | "markup.link.label" | "string.special.url" => Token::Link,
        "text.literal" | "markup.raw" | "markup.raw.block" => Token::String,
        _ => match capture.split('.').next().unwrap_or(capture) {
            "comment" => Token::Comment,
            "keyword" | "conditional" | "repeat" | "include" | "exception" | "storageclass" | "define" | "import" | "export" => Token::Keyword,
            "string" | "character" => Token::String,
            "number" | "float" => Token::Number,
            "constant" => Token::Constant,
            "function" | "method" => Token::Function,
            "type" | "namespace" | "module" => Token::Type,
            "property" | "field" => Token::Property,
            "attribute" => Token::Attribute,
            "tag" => Token::Tag,
            "operator" => Token::Operator,
            "punctuation" | "delimiter" => Token::Punctuation,
            "markup" => Token::Heading,
            _ => Token::Plain,
        },
    }
}
