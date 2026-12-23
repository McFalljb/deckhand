//! What goes for one file whatever the user wants of the editors ([`EditorSettings`]): [`FileRules`]. And what
//! the user's save does to a text first ([`tidied`]).

use std::fs::File;
use std::path::Path;

use deckhand_kit::code::settings as kit;
use ec4rs::property::{FinalNewline, IndentSize, IndentStyle, TabWidth, TrimTrailingWs};
use ec4rs::{ConfigFile, ConfigParser, Properties, PropertiesSource as _};
use gpui_kit::component::input::Rope;

use crate::doc_sync::BATCH_OPS_MAX;
use crate::ops::Op;

pub use kit::{Autosave, EditorSettings};

/// How wide a tab can be.
pub const TAB_SIZES: std::ops::RangeInclusive<usize> = 1..=16;

/// What goes for one file, whatever the settings say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileRules {
    /// It may hold a secret: the user's own save writes it, just as it is, and nothing else does.
    pub secret: bool,
    /// Only the user's own save writes it: it has another name too, or is on another machine.
    pub by_hand: bool,
    pub tab_size: Option<usize>,
    pub hard_tabs: Option<bool>,
    pub trim_spaces: Option<bool>,
    pub final_newline: Option<bool>,
}

impl FileRules {
    /// What the `.editorconfig` files over `path` say of it, those that `open` gives; nothing when one of them
    /// makes no sense. It reads files: not on the window's thread.
    pub fn read(path: &Path, open: impl Fn(&Path) -> Option<File>) -> Self {
        let mut files = Vec::new();
        for dir in path.ancestors().skip(1) {
            let path = dir.join(".editorconfig");
            let reader = open(&path).and_then(|file| ConfigParser::new_buffered_with_path(file, Some(path.as_path())).ok());
            if let Some(reader) = reader {
                files.push(ConfigFile { path, reader });
                if files.last().is_some_and(|file| file.reader.is_root) {
                    break;
                }
            }
        }
        let mut said = Properties::new();
        if files.iter_mut().rev().any(|file| file.apply_to(&mut said, path).is_err()) {
            return Self::default();
        }
        said.use_fallbacks();
        let width = said.get::<TabWidth>().ok().map(|TabWidth::Value(n)| n);
        let size = said.get::<IndentSize>().ok().and_then(|size| if let IndentSize::Value(n) = size { Some(n) } else { width });
        let hard_tabs = said.get::<IndentStyle>().ok().map(|style| style == IndentStyle::Tabs);
        Self {
            // (with tabs an indent is one of them, as wide as a tab)
            tab_size: if hard_tabs == Some(true) { width.or(size) } else { size }.filter(|n| TAB_SIZES.contains(n)),
            hard_tabs,
            trim_spaces: said.get::<TrimTrailingWs>().ok().map(|TrimTrailingWs::Value(on)| on),
            final_newline: said.get::<FinalNewline>().ok().map(|FinalNewline::Value(on)| on),
            ..Default::default()
        }
    }
}

/// What the user's save does to the text first.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Tidy {
    /// The spaces and tabs at the ends of lines go.
    pub trim: bool,
    /// The text ends with a new line.
    pub newline: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Tidied {
    Ops(Vec<Op>),
    /// They are more than the core takes in one batch: they would not be one step, that is there whole or not.
    TooMuch,
}

/// What `tidy` changes in `text`, whose lines end with `eol`: one batch, which can be undone.
pub fn tidied(text: &Rope, tidy: Tidy, eol: &str) -> Tidied {
    let mut out: Vec<Op> = Vec::new();
    if tidy.trim {
        // where the spaces began that nothing followed yet
        let mut blank = None;
        let mut before = 0; // the byte before them
        let mut ends = |blank: Option<usize>, before: u8, end: usize, next: u8| {
            // (between "\r" and "\n" the core lets nothing be put back)
            if let Some(blank) = blank.filter(|_| (before, next) != (b'\r', b'\n')) {
                out.push(Op::new(blank, end - blank, ""));
            }
            out.len() <= BATCH_OPS_MAX
        };
        let mut bytes = text.bytes().enumerate().peekable();
        while let Some((at, byte)) = bytes.next() {
            let ended = match byte {
                b' ' | b'\t' => {
                    blank = blank.or(Some(at));
                    continue;
                }
                b'\n' => true,
                // (a line ends before both)
                b'\r' => bytes.peek().is_some_and(|(_, next)| *next == b'\n'),
                _ => false,
            };
            if !ends(blank.take().filter(|_| ended), before, at, byte) {
                return Tidied::TooMuch;
            }
            before = byte;
        }
        ends(blank, before, text.len(), 0);
    }
    if tidy.newline {
        // (a last line that goes whole leaves the end of the one before)
        let left = out.last().filter(|op| op.end() == text.len()).map_or(text.len(), |op| op.at);
        if left > 0 && !matches!(text.byte(left - 1), b'\n' | b'\r') {
            match out.last_mut().filter(|op| op.end() == text.len()) {
                Some(last) => last.ins = eol.into(),
                None => out.push(Op::new(text.len(), 0, eol)),
            }
        }
    }
    if out.len() > BATCH_OPS_MAX { Tidied::TooMuch } else { Tidied::Ops(out) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops;

    fn saved(text: &str, trim: bool, newline: bool) -> String {
        let mut rope = Rope::from_str(text);
        let Tidied::Ops(ops) = tidied(&rope, Tidy { trim, newline }, if text.contains("\r\n") { "\r\n" } else { "\n" }) else { panic!("{text:?}: too much") };
        assert!(ops::valid(&rope, &ops), "{text:?}: {ops:?}");
        let back = ops::invert(&rope, &ops);
        ops::apply(&mut rope, &ops);
        assert!(ops::valid(&rope, &back), "{text:?}: cannot be undone: {ops:?}");
        rope.to_string()
    }

    #[test]
    fn a_save_takes_the_spaces_at_the_ends() {
        for (text, want) in [("a \nb\t \n  c", "a\nb\n  c"), ("a \r\n \r\nb ", "a\r\n\r\nb"), ("é  \n\n", "é\n\n"), ("a \rb", "a \rb"), ("", ""), ("  ", "")] {
            assert_eq!(saved(text, true, false), want, "{text:?}");
            assert_eq!(saved(text, false, false), text);
        }
        for (text, want) in [("a", "a\n"), ("a\n", "a\n"), ("", ""), ("a\r\nb", "a\r\nb\r\n"), ("a\nb  ", "a\nb\n"), ("a\n  ", "a\n"), ("  ", "")] {
            assert_eq!(saved(text, true, true), want, "{text:?}");
        }
        // what the core takes in one batch, and one more
        let lines = |n: usize| tidied(&Rope::from_str(&"a \n".repeat(n)), Tidy { trim: true, newline: true }, "\n");
        assert!(matches!(lines(BATCH_OPS_MAX), Tidied::Ops(ops) if ops.len() == BATCH_OPS_MAX));
        assert_eq!(lines(BATCH_OPS_MAX + 1), Tidied::TooMuch);
    }

    /// Whatever the text and the line ends: a second save changes nothing, only spaces at the ends of lines
    /// went, and all of it can be undone.
    #[test]
    fn tidying_twice_is_tidying_once() {
        const PIECES: [&str; 6] = ["a", " ", "\t", "\n", "é", "\r"];
        let texts = |n: usize| (0..PIECES.len().pow(n as u32)).map(move |mut i| std::iter::from_fn(|| Some((PIECES[i % PIECES.len()], i /= PIECES.len()).0)).take(n).collect::<String>());
        for text in (0..=5).flat_map(texts) {
            let once = saved(&text, true, true);
            assert_eq!(saved(&once, true, true), once, "{text:?}");
            if !text.contains('\r') {
                let words = |s: &str| s.lines().map(|l| l.trim_end().to_owned()).collect::<Vec<_>>().join("\n").trim_end().to_owned();
                assert_eq!(words(&once), words(&text), "{text:?}");
                assert!(once.trim().is_empty() || once.ends_with('\n'), "{text:?}");
            }
        }
    }

    #[test]
    fn editorconfig_says_how_a_file_is_written() {
        let dir = tempfile::tempdir().unwrap();
        let dir = dir.path();
        std::fs::create_dir_all(dir.join("in")).unwrap();
        let read = |file: &str, hidden: &str| FileRules::read(&dir.join(file), |path| if path.strip_prefix(dir).ok()? == Path::new(hidden) { None } else { File::open(path).ok() });
        let rules = |text: &str, file: &str| {
            std::fs::write(dir.join(".editorconfig"), format!("root = true\n{text}")).unwrap();
            read(file, "")
        };
        let own = FileRules { tab_size: Some(2), hard_tabs: Some(false), trim_spaces: Some(true), final_newline: Some(false), ..Default::default() };
        assert_eq!(rules("[*.js]\nindent_style = space\nindent_size = 2\ntrim_trailing_whitespace = true\ninsert_final_newline = false\n", "in/a.js"), own);
        assert_eq!(rules("[*.js]\nindent_size = 2\n", "in/a.rs"), FileRules::default());
        let tabs = |size| FileRules { tab_size: size, hard_tabs: Some(true), ..Default::default() };
        assert_eq!(rules("[*]\nindent_style = tab\ntab_width = 8\nindent_size = 2\n", "a"), tabs(Some(8)));
        assert_eq!(rules("[*]\nindent_style = tab\nindent_size = tab\ntab_width = 3\n", "a"), tabs(Some(3)));
        assert_eq!(rules("[*]\nindent_style = tab\n", "a"), tabs(None));
        assert_eq!(rules("[*]\nindent_size = 0\ntrim_trailing_whitespace = maybe\n", "a"), FileRules::default());
        // the nearer one goes before the one above it, unless it is not given
        rules("[*]\nindent_size = 2\n", "a");
        std::fs::write(dir.join("in/.editorconfig"), "[*]\nindent_size = 5\n").unwrap();
        assert_eq!((read("in/a", "").tab_size, read("in/a", "in/.editorconfig").tab_size), (Some(5), Some(2)));
    }
}
