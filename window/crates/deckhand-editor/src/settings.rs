//! How the user wants the editors: [`EditorSettings`], one for the whole window (a GPUI global, which
//! every editor follows while it is open), and what goes before it for one file, [`FileRules`]. And
//! what a save does to a text first ([`tidied`]).

use std::path::Path;

use ec4rs::property::{FinalNewline, IndentSize, IndentStyle, TabWidth, TrimTrailingWs};
use gpui_kit::component::input::Rope;
use gpui_kit::{App, Global};

use crate::ops::Op;

/// How wide a tab can be.
pub const TAB_SIZES: std::ops::RangeInclusive<usize> = 1..=16;

/// When a file is saved without being asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Autosave {
    #[default]
    Off,
    /// Once nothing was typed for a moment ([`crate::doc_store::PAUSE`]).
    Pause,
    /// When the keyboard goes elsewhere, another program too.
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorSettings {
    pub autosave: Autosave,
    /// A save takes the spaces and tabs at the ends of lines, but in Markdown, where two of them break the line.
    pub trim_spaces: bool,
    /// A save ends the file with a new line.
    pub final_newline: bool,
    pub wrap_code: bool,
    pub wrap_markdown: bool,
    pub line_numbers: bool,
    pub indent_guides: bool,
    /// Of a file that does not say itself.
    pub tab_size: usize,
    pub hard_tabs: bool,
}

impl Default for EditorSettings {
    fn default() -> Self {
        Self { autosave: Autosave::Off, trim_spaces: false, final_newline: false, wrap_code: false, wrap_markdown: true, line_numbers: true, indent_guides: true, tab_size: 4, hard_tabs: false }
    }
}

impl Global for EditorSettings {}

impl EditorSettings {
    pub fn of(cx: &App) -> &Self {
        cx.global()
    }
}

/// What goes for one file, whatever the settings say.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileRules {
    /// It may hold a secret: the user's own save writes it, just as it is, and nothing else does.
    pub secret: bool,
    pub tab_size: Option<usize>,
    pub hard_tabs: Option<bool>,
    pub trim_spaces: Option<bool>,
    pub final_newline: Option<bool>,
}

impl FileRules {
    /// What the `.editorconfig` files over `path` say of it; nothing when one cannot be read. It reads
    /// files: not on the window's thread.
    pub fn read(path: &Path) -> Self {
        let Ok(mut said) = ec4rs::properties_of(path) else { return Self::default() };
        said.use_fallbacks();
        let width = said.get::<TabWidth>().ok().map(|TabWidth::Value(n)| n);
        let size = said.get::<IndentSize>().ok().and_then(|size| if let IndentSize::Value(n) = size { Some(n) } else { width });
        let hard_tabs = said.get::<IndentStyle>().ok().map(|style| style == IndentStyle::Tabs);
        Self {
            secret: false,
            // (with tabs an indent is one of them, as wide as a tab)
            tab_size: if hard_tabs == Some(true) { width.or(size) } else { size }.filter(|n| TAB_SIZES.contains(n)),
            hard_tabs,
            trim_spaces: said.get::<TrimTrailingWs>().ok().map(|TrimTrailingWs::Value(on)| on),
            final_newline: said.get::<FinalNewline>().ok().map(|FinalNewline::Value(on)| on),
        }
    }
}

/// What a save changes in `text`: with `trim`, the spaces and tabs at the ends of lines go; with
/// `newline`, the text ends with that. No caret is moved: on its line only what is behind it goes, and
/// nothing when that line is still being typed in (`typing`).
pub fn tidied(text: &Rope, trim: bool, newline: Option<&str>, carets: &[usize], typing: bool) -> Vec<Op> {
    let mut out = Vec::new();
    if trim {
        // the line's start, and where the spaces began that nothing followed yet
        let (mut line, mut blank) = (0, None);
        let mut ends = |line: usize, blank: Option<usize>, end: usize| {
            let Some(blank) = blank else { return };
            let here = carets.iter().copied().filter(|at| (line..=end).contains(at)).max();
            let from = match here {
                Some(_) if typing => return,
                Some(caret) => blank.max(caret),
                None => blank,
            };
            if from < end {
                out.push(Op::new(from, end - from, ""));
            }
        };
        let mut bytes = text.bytes().enumerate().peekable();
        while let Some((at, byte)) = bytes.next() {
            match byte {
                b' ' | b'\t' => blank = blank.or(Some(at)),
                b'\n' => {
                    ends(line, blank.take(), at);
                    line = at + 1;
                }
                // (a line ends before both)
                b'\r' if bytes.peek().is_some_and(|(_, next)| *next == b'\n') => ends(line, blank.take(), at),
                _ => blank = None,
            }
        }
        ends(line, blank, text.len());
    }
    if let Some(newline) = newline
        && text.len() > 0
        && text.byte(text.len() - 1) != b'\n'
    {
        // (a last line that goes whole leaves the end of the one before)
        let left = out.last().filter(|op| op.end() == text.len()).map_or(text.len(), |op| op.at);
        if left > 0 && text.byte(left - 1) != b'\n' {
            match out.last_mut().filter(|op| op.end() == text.len()) {
                Some(last) => last.ins = newline.into(),
                None => out.push(Op::new(text.len(), 0, newline)),
            }
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ops;

    fn saved(text: &str, trim: bool, newline: bool, carets: &[usize], typing: bool) -> String {
        let mut rope = Rope::from_str(text);
        let ops = tidied(&rope, trim, newline.then_some(if text.contains("\r\n") { "\r\n" } else { "\n" }), carets, typing);
        assert!(ops::valid(&rope, &ops), "{text:?}: {ops:?}");
        for caret in carets {
            let place = ops::map_pos(*caret, &ops, false, true);
            assert_eq!(rope.slice(..*caret).to_string().matches('\n').count(), ops_applied(&rope, &ops).slice(..place).to_string().matches('\n').count(), "{text:?}: the caret's line");
        }
        ops::apply(&mut rope, &ops);
        rope.to_string()
    }

    fn ops_applied(text: &Rope, ops: &[Op]) -> Rope {
        let mut text = text.clone();
        ops::apply(&mut text, ops);
        text
    }

    #[test]
    fn a_save_takes_the_spaces_at_the_ends_and_leaves_the_carets() {
        for (text, want) in [("a \nb\t \n  c", "a\nb\n  c"), ("a \r\n \r\nb ", "a\r\n\r\nb"), ("é  \n\n", "é\n\n"), ("a \rb", "a \rb"), ("", ""), ("  ", "")] {
            assert_eq!(saved(text, true, false, &[], false), want, "{text:?}");
            assert_eq!(saved(text, false, false, &[], false), text);
        }
        for (text, want) in [("a", "a\n"), ("a\n", "a\n"), ("", ""), ("a\r\nb", "a\r\nb\r\n"), ("a\nb  ", "a\nb\n"), ("a\n  ", "a\n"), ("  ", "")] {
            assert_eq!(saved(text, true, true, &[], false), want, "{text:?}");
        }
        // a caret in the spaces keeps what is before it; one that types keeps its whole line
        assert_eq!(saved("a   \nb   \n", true, false, &[2], false), "a \nb\n");
        assert_eq!(saved("a   \nb   \n", true, false, &[2], true), "a   \nb\n");
        assert_eq!(saved("a  ", true, true, &[3], true), "a  \n");
        assert_eq!(saved("a  \n", true, false, &[4], true), "a\n", "the empty last line is the caret's, not the one before");
    }

    /// Whatever the text, the carets and the line ends: a second save changes nothing, and only spaces at
    /// the ends of lines went.
    #[test]
    fn tidying_twice_is_tidying_once() {
        const PIECES: [&str; 5] = ["a", " ", "\t", "\n", "é"];
        let texts = |n: usize| (0..PIECES.len().pow(n as u32)).map(move |mut i| std::iter::from_fn(|| Some((PIECES[i % PIECES.len()], i /= PIECES.len()).0)).take(n).collect::<String>());
        for text in (0..=5).flat_map(texts) {
            let once = saved(&text, true, true, &[], false);
            assert_eq!(saved(&once, true, true, &[], false), once, "{text:?}");
            let words = |s: &str| s.lines().map(|l| l.trim_end().to_owned()).collect::<Vec<_>>().join("\n").trim_end().to_owned();
            assert_eq!(words(&once), words(&text), "{text:?}");
            assert!(once.is_empty() || once.trim().is_empty() || once.ends_with('\n'), "{text:?}");
            for caret in (0..=text.len()).filter(|at| text.is_char_boundary(*at)) {
                for typing in [true, false] {
                    saved(&text, true, true, &[caret], typing);
                }
            }
        }
    }

    #[test]
    fn editorconfig_says_how_a_file_is_written() {
        let dir = std::env::temp_dir().join(format!("deckhand-editorconfig-{}", std::process::id()));
        std::fs::create_dir_all(dir.join("in")).unwrap();
        let rules = |text: &str, file: &str| {
            std::fs::write(dir.join(".editorconfig"), format!("root = true\n{text}")).unwrap();
            FileRules::read(&dir.join(file))
        };
        let own = FileRules { tab_size: Some(2), hard_tabs: Some(false), trim_spaces: Some(true), final_newline: Some(false), secret: false };
        assert_eq!(rules("[*.js]\nindent_style = space\nindent_size = 2\ntrim_trailing_whitespace = true\ninsert_final_newline = false\n", "in/a.js"), own);
        assert_eq!(rules("[*.js]\nindent_size = 2\n", "in/a.rs"), FileRules::default());
        let tabs = |size| FileRules { tab_size: size, hard_tabs: Some(true), ..Default::default() };
        assert_eq!(rules("[*]\nindent_style = tab\ntab_width = 8\nindent_size = 2\n", "a"), tabs(Some(8)));
        assert_eq!(rules("[*]\nindent_style = tab\nindent_size = tab\ntab_width = 3\n", "a"), tabs(Some(3)));
        assert_eq!(rules("[*]\nindent_style = tab\n", "a"), tabs(None));
        assert_eq!(rules("[*]\nindent_size = 0\ntrim_trailing_whitespace = maybe\n", "a"), FileRules::default());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
