//! Highlighting and symbols, with Tree-sitter and the grammars in vendor/tree-sitter.
//!
//! [`Syntax::read`] takes a whole text and gives its colours and its outline, or the reason there are none.
//! Nothing is kept between two calls but the compiled queries. A text is a file somebody else may have
//! written, so all work asks the caller's [`Limits`] again and again whether to go on.

mod highlight;
mod languages;
mod markdown;
mod outline;
mod watch;

use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

use tree_sitter::{ParseOptions, Parser, Query, Tree};

pub use languages::Language;
use languages::GRAMMARS;
use watch::Watch;

/// What a piece of text is, for its colour. The numbers never change: clients know them.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Token {
    Plain = 0,
    Comment = 1,
    Keyword = 2,
    String = 3,
    Escape = 4,
    Number = 5,
    Constant = 6,
    Function = 7,
    Type = 8,
    Property = 9,
    Attribute = 10,
    Tag = 11,
    Operator = 12,
    Punctuation = 13,
    Heading = 14,
    Link = 15,
}

/// The bytes `start..end` of the text have one colour. Both ends are at character boundaries.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Span {
    pub start: u32,
    pub end: u32,
    pub token: Token,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SymbolKind {
    Function,
    Method,
    Struct,
    Type,
    Class,
    Interface,
    Enum,
    Constant,
    Module,
    Heading,
    Key,
}

impl SymbolKind {
    /// The short word a client shows.
    pub fn label(self) -> &'static str {
        match self {
            SymbolKind::Function => "fn",
            SymbolKind::Method => "method",
            SymbolKind::Struct => "struct",
            SymbolKind::Type => "type",
            SymbolKind::Class => "class",
            SymbolKind::Interface => "iface",
            SymbolKind::Enum => "enum",
            SymbolKind::Constant => "const",
            SymbolKind::Module => "mod",
            SymbolKind::Heading => "heading",
            SymbolKind::Key => "key",
        }
    }
}

/// One entry of the outline.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Symbol {
    /// One line, never empty, at most [`Symbol::NAME_BYTES`] long.
    pub name: String,
    pub kind: SymbolKind,
    /// The first line, from 1.
    pub line: u32,
    /// The last line; never before `line`.
    pub end_line: u32,
    /// How deep it is nested; 0 is the top.
    pub depth: u32,
}

impl Symbol {
    pub const NAME_BYTES: usize = 160;
}

/// What [`Syntax::read`] found.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Code {
    /// In order and never overlapping. Text between them is [`Token::Plain`], which is never in a span.
    pub spans: Vec<Span>,
    /// In the order of the text.
    pub symbols: Vec<Symbol>,
    /// The text has more symbols than [`Limits::symbols`].
    pub more_symbols: bool,
}

/// How much one [`Syntax::read`] may do.
#[derive(Clone, Copy)]
pub struct Limits<'a> {
    /// The longest text it reads. The memory it takes grows with the text.
    pub bytes: usize,
    pub symbols: usize,
    /// Set it from another thread to stop the work.
    pub cancelled: &'a AtomicBool,
    /// Whether the time is up. Asked every few milliseconds at most, so it must be quick.
    pub out_of_time: &'a dyn Fn() -> bool,
}

/// Why there is no [`Code`]. It is never half done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    TooLong,
    OutOfTime,
    Cancelled,
}

/// The grammars, each with its queries, compiled when first used. Make one and share it between threads.
#[derive(Default)]
pub struct Syntax {
    highlights: [OnceLock<highlight::Highlights>; GRAMMARS.len()],
    markdown_blocks: OnceLock<Query>,
}

impl Syntax {
    pub fn new() -> Self {
        Self::default()
    }

    /// Reads all of `text`. Lines end with `\n` or `\r\n`; a lone `\r` ends none.
    pub fn read(&self, language: Language, text: &str, limits: &Limits) -> Result<Code, Refused> {
        if text.len() > limits.bytes.min(u32::MAX as usize) {
            return Err(Refused::TooLong);
        }
        let watch = Watch::new(limits);
        watch.check()?;
        let tree = parse(language, text, &watch)?;
        let mut colours = vec![Token::Plain; text.len()];
        self.highlights(language).paint(&tree, text, &mut colours, &watch)?;
        let (symbols, more_symbols) = if language == Language::MARKDOWN {
            self.paint_markdown(&tree, text, &mut colours, &watch)?;
            markdown::headings(&tree, text, limits.symbols, &watch)?
        } else {
            outline::symbols(language, &tree, text, limits.symbols, &watch)?
        };
        let spans = highlight::spans(&colours, &watch)?;
        watch.check()?; // what was cancelled at the very end isn't sent either
        let code = Code { spans, symbols, more_symbols };
        debug_assert_eq!(code.check(text, limits), Ok(()));
        Ok(code)
    }

    fn highlights(&self, language: Language) -> &highlight::Highlights {
        self.highlights[language.index()].get_or_init(|| highlight::Highlights::new(language))
    }
}

impl Code {
    /// Whether everything this type promises about the result for `text` is so; says what isn't.
    pub fn check(&self, text: &str, limits: &Limits) -> Result<(), String> {
        let mut at = 0;
        for span in &self.spans {
            let (start, end) = (span.start as usize, span.end as usize);
            if start < at || end <= start || span.token == Token::Plain || !text.is_char_boundary(start) || !text.is_char_boundary(end) {
                return Err(format!("{span:?} after byte {at}"));
            }
            at = end;
        }
        let lines = 1 + text.bytes().filter(|b| *b == b'\n').count();
        for symbol in &self.symbols {
            let name = &symbol.name;
            if name.trim().is_empty() || name.len() > Symbol::NAME_BYTES || name.contains('\n') || symbol.line == 0 || symbol.end_line < symbol.line || symbol.end_line as usize > lines {
                return Err(format!("{symbol:?} in {lines} lines"));
            }
        }
        if self.symbols.len() > limits.symbols || (self.more_symbols && self.symbols.len() < limits.symbols) {
            return Err(format!("{} symbols, more: {}", self.symbols.len(), self.more_symbols));
        }
        Ok(())
    }
}

fn parse(language: Language, text: &str, watch: &Watch) -> Result<Tree, Refused> {
    let mut parser = Parser::new();
    parser.set_language(&language.grammar()).expect("the grammars fit this Tree-sitter: tested");
    let mut go_on = |_: &_| -> ControlFlow<()> { watch.go_on() };
    let options = ParseOptions::new().progress_callback(&mut go_on);
    let tree = parser.parse_with_options(&mut |at, _| text.as_bytes().get(at..).unwrap_or_default(), None, Some(options));
    watch.stopped()?;
    Ok(tree.expect("a parse with a language ends only when it is told to"))
}
