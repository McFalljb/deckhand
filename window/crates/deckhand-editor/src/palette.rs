//! The editor's own colours. The views read gpui-component's theme, so a palette is installed into
//! it; deckhand-kit's themes each bring one.

use std::sync::Arc;

use gpui_kit::component::highlighter::{HighlightTheme, ThemeStyle};
use gpui_kit::component::{ActiveTheme as _, Theme};
use gpui_kit::{App, Hsla, rgba};

/// src/syntax's Syntax_Token, without Plain (that is the foreground).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyntaxPalette {
    pub comment: Hsla,
    pub keyword: Hsla,
    pub string: Hsla,
    pub escape: Hsla,
    pub number: Hsla,
    pub constant: Hsla,
    pub function: Hsla,
    pub type_: Hsla,
    pub property: Hsla,
    pub attribute: Hsla,
    pub tag: Hsla,
    pub operator: Hsla,
    pub punctuation: Hsla,
    pub heading: Hsla,
    pub link: Hsla,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorPalette {
    pub background: Hsla,
    pub foreground: Hsla,
    /// behind the line numbers
    pub gutter: Hsla,
    pub line_number: Hsla,
    pub active_line_number: Hsla,
    pub active_line: Hsla,
    /// git marks
    pub added: Hsla,
    pub modified: Hsla,
    pub removed: Hsla,
    pub syntax: SyntaxPalette,
}

impl Default for EditorPalette {
    /// Graphite, Deckhand's default look (src/theme.odin's EDITOR_COLORS).
    fn default() -> Self {
        let c = |hex: u32| Hsla::from(rgba(hex));
        Self {
            background: c(0x1414_15ff),
            foreground: c(0xd4d4_d8ff),
            gutter: c(0x1414_15ff),
            line_number: c(0x9499_a6ff),
            active_line_number: c(0xd4d4_d8ff),
            active_line: c(0xffff_ff08),
            added: c(0x9acd_96ff),
            modified: c(0x93b5_ffff),
            removed: c(0xfa90_90ff),
            syntax: SyntaxPalette {
                comment: c(0x9499_a6ff),
                keyword: c(0xc9a8_edff),
                string: c(0x9acd_96ff),
                escape: c(0x7bc9_ceff),
                number: c(0xf5ae_79ff),
                constant: c(0xf5ae_79ff),
                function: c(0x93b5_ffff),
                type_: c(0xeac3_77ff),
                property: c(0xb0c9_ffff),
                attribute: c(0xeac3_77ff),
                tag: c(0xfa90_90ff),
                operator: c(0xa4ab_baff),
                punctuation: c(0xa4ab_baff),
                heading: c(0x93b5_ffff),
                link: c(0x7bc9_ceff),
            },
        }
    }
}

impl EditorPalette {
    /// Makes this the look of every editor, diff and code block, now and later.
    pub fn install(&self, cx: &mut App) {
        let mut theme = (*cx.theme().highlight_theme).clone();
        let (style, p) = (&mut theme.style, &self.syntax);
        style.editor_background = Some(self.background);
        style.editor_foreground = Some(self.foreground);
        style.editor_gutter_background = Some(self.gutter);
        style.editor_line_number = Some(self.line_number);
        style.editor_active_line_number = Some(self.active_line_number);
        style.editor_active_line = Some(self.active_line);
        // these fields are private, but a theme file sets them
        let mut status = serde_json::to_value(&style.status).unwrap_or_default();
        for (name, color) in [("created", self.added), ("modified", self.modified), ("deleted", self.removed)] {
            status[name] = serde_json::json!(color);
        }
        if let Ok(status) = serde_json::from_value(status) {
            style.status = status;
        }
        let c = |color: Hsla| serde_json::from_value::<ThemeStyle>(serde_json::json!({ "color": color })).ok();
        let s = &mut style.syntax;
        (s.comment, s.comment_doc, s.hint, s.predictive) = (c(p.comment), c(p.comment), c(p.comment), c(p.comment));
        (s.keyword, s.preproc, s.label) = (c(p.keyword), c(p.keyword), c(p.keyword));
        (s.string, s.string_special, s.string_regex, s.text_literal, s.text_code_span) = (c(p.string), c(p.string), c(p.escape), c(p.string), c(p.string));
        (s.string_escape, s.string_special_symbol) = (c(p.escape), c(p.constant));
        (s.number, s.constant, s.boolean, s.variant) = (c(p.number), c(p.constant), c(p.constant), c(p.constant));
        (s.function, s.constructor) = (c(p.function), c(p.type_));
        (s.type_, s.enum_) = (c(p.type_), c(p.type_));
        (s.property, s.attribute, s.variable_special) = (c(p.property), c(p.attribute), c(p.constant));
        (s.variable, s.embedded, s.primary) = (c(self.foreground), c(self.foreground), c(self.foreground));
        (s.tag, s.tag_doctype, s.operator) = (c(p.tag), c(p.comment), c(p.operator));
        (s.punctuation, s.punctuation_bracket, s.punctuation_delimiter) = (c(p.punctuation), c(p.punctuation), c(p.punctuation));
        (s.punctuation_list_marker, s.punctuation_special) = (c(p.punctuation), c(p.escape));
        (s.title, s.link_text, s.link_uri) = (c(p.heading), c(p.link), c(p.link));
        let theme = Arc::<HighlightTheme>::new(theme);
        Theme::update(cx, |t| t.highlight_theme = theme);
    }
}
