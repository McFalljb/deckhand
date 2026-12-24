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

use std::borrow::Cow;
use std::ops::ControlFlow;
use std::sync::OnceLock;
use std::sync::atomic::AtomicBool;

use tree_sitter::{ParseOptions, Parser, Query, Tree};

use languages::GRAMMARS;
pub use languages::Language;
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
///
/// It comes back a few milliseconds after it is told to stop when the text is ordinary. Texts written to hurt, of up to
/// 512 KiB and with half a second for them, took up to 6 seconds more: long chains of operators with an error after them,
/// which Tree-sitter goes through without asking. They took up to 3 KB of memory for each byte, and at most 460 MB. So
/// choose the number of reads at the same time by that, not by what ordinary texts take.
#[derive(Clone, Copy)]
pub struct Limits<'a> {
    /// The longest text it reads.
    pub bytes: usize,
    pub symbols: usize,
    /// The longest embedded code that is read: a code block or the front matter of a Markdown text. A longer one is plain.
    pub embedded_bytes: usize,
    /// Set it from another thread to stop the work.
    pub cancelled: &'a AtomicBool,
    /// Whether the time is up. Asked every few milliseconds at most, so it must be quick.
    pub out_of_time: &'a (dyn Fn() -> bool + Sync),
    /// Whether the time for all embedded code is up, which is less than that for the whole text. What isn't read by
    /// then is plain.
    pub embedded_out_of_time: &'a (dyn Fn() -> bool + Sync),
}

/// Tree-sitter goes through what is open by recursion, and overflowing the stack would end the process. So each text is
/// read on a thread of its own, with room for all that can be open: what is open took a byte of the text to open, and one
/// call takes at most 160 bytes, in builds with and without optimisation. This is twice that. The system only provides
/// what is touched.
const STACK_FOR_A_BYTE: usize = 320;
/// For everything that doesn't depend on the text.
const STACK_BASE: usize = 1 << 20;

/// Why there is no [`Code`]. It is never half done.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refused {
    TooLong,
    /// It holds a NUL, so it is no text. Some grammars take that for the end and never come back.
    NotText,
    /// It has an expression with more than 20,000 operators, in a language where they nest.
    TooDeep,
    /// Reading the same text again would take as long again: wait until it changes.
    OutOfTime,
    Cancelled,
    /// The system has no room for another thread.
    NoThread,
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

    /// Reads all of `text`. Lines end with `\n` or `\r\n`; a lone `\r` ends none. What is cancelled before this returns
    /// gives [`Refused::Cancelled`]; whether it was cancelled since then is for the caller to look at.
    pub fn read(&self, language: Language, text: &str, limits: &Limits) -> Result<Code, Refused> {
        if text.len() > limits.bytes.min(u32::MAX as usize - 1) {
            return Err(Refused::TooLong);
        }
        if text.contains('\0') {
            return Err(Refused::NotText);
        }
        let code = std::thread::scope(|scope| {
            let stack = STACK_BASE + STACK_FOR_A_BYTE * text.len();
            let reader = std::thread::Builder::new().name("syntax".into()).stack_size(stack).spawn_scoped(scope, || self.read_here(language, text, limits));
            reader.map_err(|_| Refused::NoThread)?.join().unwrap_or_else(|panic| std::panic::resume_unwind(panic))
        })?;
        Watch::new(limits).check()?; // here, because taking the syntax tree apart takes time as well
        Ok(code)
    }

    fn read_here(&self, language: Language, text: &str, limits: &Limits) -> Result<Code, Refused> {
        let watch = Watch::new(limits);
        watch.check()?;
        // Markdown sees a heading's underline only when its line ends, so it gets an end, which is cut off below
        let ended = if language == Language::MARKDOWN && !text.ends_with('\n') { Cow::Owned(format!("{text}\n")) } else { Cow::Borrowed(text) };
        let tree = parse(language, &ended, &watch)?;
        let mut colours = vec![Token::Plain; ended.len()];
        self.highlights(language).paint(&tree, &ended, &mut colours, &watch)?;
        let (symbols, more_symbols) = if language == Language::MARKDOWN {
            self.paint_markdown(&tree, &ended, &mut colours, &watch)?;
            let last_line = 1 + text.matches('\n').count() as u32;
            markdown::headings(&tree, &ended, last_line, limits.symbols, &watch)?
        } else {
            outline::symbols(language, &tree, &ended, limits.symbols, &watch)?
        };
        let spans = highlight::spans(&colours[..text.len()], &watch)?;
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

/// Operators in one expression nest, and an error after them makes Tree-sitter go through them all many times without
/// asking whether to go on. In 75,000 files of packages in these languages none has 3,000.
const MAX_OPERATORS: usize = 20_000;

/// Whether one expression has more operators, in a language of [`Language::operators_nest`]. A `;` or `,` ends it, and so
/// does the end of a line, unless an operator is the last thing before it or the first after it. There a `>` that ends the
/// line and the `<` of a tag that begins the next are none. What is in a comment up to the line's end, or in a string that
/// ends on its line, is no operator.
fn too_deep(language: Language, text: &[u8]) -> bool {
    let has_tags = matches!(language.name(), "javascript" | "tsx");
    let (mut operators, mut at) = (0, 0);
    let mut goes_on = false; // the last thing was an operator
    let mut line_ended = false; // since the last thing
    let mut unclosed = 0; // a quote before this isn't closed on its line
    while at < text.len() && operators <= MAX_OPERATORS {
        let rest = &text[at..];
        let mut length = 1;
        let operator = match rest[0] {
            b'\n' | b'\r' | b'\t' | b' ' => {
                line_ended |= rest[0] == b'\n';
                at += 1;
                continue;
            }
            b'/' if rest.starts_with(b"//") => {
                at += rest.iter().position(|b| *b == b'\n').unwrap_or(rest.len());
                continue;
            }
            b'"' | b'\'' | b'`' if at >= unclosed => {
                length = string(rest).unwrap_or_else(|line| {
                    unclosed = at + line;
                    1
                });
                false
            }
            b'"' | b'\'' | b'`' | b';' | b',' | b'(' | b')' | b'[' | b']' | b'{' | b'}' | b'_' | b'\\' => false,
            other => other.is_ascii_punctuation(),
        };
        let tag = has_tags && rest[0] == b'<' && rest.get(1).is_some_and(|b| b.is_ascii_alphabetic() || matches!(b, b'/' | b'>'));
        if matches!(rest[0], b';' | b',') || (line_ended && !goes_on && (!operator || tag)) {
            operators = 0;
        }
        operators += usize::from(operator);
        (goes_on, line_ended) = (operator && rest[0] != b'>', false);
        at += length;
    }
    operators > MAX_OPERATORS
}

/// The length of the string that `rest` begins with, or that of the rest of the line when it doesn't end there.
fn string(rest: &[u8]) -> Result<usize, usize> {
    let mut at = 1;
    while at < rest.len() && rest[at] != b'\n' {
        match rest[at] {
            b'\\' if rest.get(at + 1) != Some(&b'\n') => at += 1,
            b if b == rest[0] => return Ok(at + 1),
            _ => {}
        }
        at += 1;
    }
    Err(at)
}

/// Some grammars look ahead to the end of the text for each word, and Tree-sitter asks whether to go on only after a
/// hundred such steps. So the text is handed over in pieces, and asking for one is a question too. Within a piece a
/// grammar that finds nothing starts again at every character, so the time between two questions grows with its square.
const PIECE_BYTES: usize = 4096;

fn parse(language: Language, text: &str, watch: &Watch) -> Result<Tree, Refused> {
    watch.work(text.len())?;
    if language.operators_nest() && too_deep(language, text.as_bytes()) {
        return Err(Refused::TooDeep);
    }
    let mut parser = Parser::new();
    parser.set_language(&language.grammar()).expect("the grammars fit this Tree-sitter: tested");
    let mut piece = |at: usize, _| match watch.check() {
        // never half a character: Tree-sitter would ask for its other half, and an empty answer ends the process
        Ok(()) => text.as_bytes().get(at..text.floor_char_boundary(at + PIECE_BYTES)).unwrap_or_default(),
        Err(_) => &[], // the end, which stops every look ahead
    };
    let mut go_on = |_: &_| -> ControlFlow<()> { watch.go_on() };
    let options = ParseOptions::new().progress_callback(&mut go_on);
    let tree = parser.parse_with_options(&mut piece, None, Some(options));
    watch.stopped()?;
    Ok(tree.expect("a parse with a language ends only when it is told to"))
}
