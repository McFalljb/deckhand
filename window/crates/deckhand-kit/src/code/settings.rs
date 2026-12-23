//! How the user wants the editors: [`EditorSettings`], one for the whole window (a GPUI global, which every
//! editor follows while it is open).

use gpui_kit::{App, Global, component::input::TabSize};

/// When a file is saved without being asked for.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Autosave {
    #[default]
    Off,
    /// Once nothing was typed for a moment.
    Pause,
    /// When the keyboard goes elsewhere, another program too.
    Leave,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorSettings {
    pub autosave: Autosave,
    /// The user's save takes the spaces and tabs at the ends of lines, but in Markdown, where two of them break
    /// the line.
    pub trim_spaces: bool,
    /// The user's save ends the file with a new line.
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

    /// Whether an editor of this language wraps long lines unless it was told otherwise: prose has lines as
    /// long as its paragraphs, and code is broken where its author broke it.
    pub fn wraps(&self, language: &str) -> bool {
        if language == "markdown" { self.wrap_markdown } else { self.wrap_code }
    }

    /// How a text is indented that says `said` of it ([`indent_of`]).
    pub fn indent(&self, said: Option<TabSize>) -> TabSize {
        let hard_tabs = said.map_or(self.hard_tabs, |said| said.hard_tabs);
        // (tabs do not say how wide they are)
        TabSize { tab_size: said.filter(|said| !said.hard_tabs).map_or(self.tab_size, |said| said.tab_size), hard_tabs }
    }
}

/// How the text is indented: its first indented lines say. None: there are none.
pub fn indent_of(text: &str) -> Option<TabSize> {
    let mut narrowest = usize::MAX;
    for line in text.lines().take(1000).filter(|l| !l.trim().is_empty()) {
        if line.starts_with('\t') {
            return Some(TabSize { tab_size: 4, hard_tabs: true });
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces >= 2 {
            narrowest = narrowest.min(spaces);
        }
    }
    (narrowest <= 8).then_some(TabSize { tab_size: narrowest, hard_tabs: false })
}
