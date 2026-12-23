//! A Markdown file: its preview or its source, both of the one live document (the source is the
//! code editor). Links go to the caller, who has the core open them; `#section` scrolls here.

use std::collections::HashMap;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use deckhand_kit::code::same_text;
use deckhand_kit::{ControlSize, IconButton, action};
use gpui_kit::assets::IconName;
use gpui_kit::base::text::editor_host::parse_markdown;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::Rope;
use gpui_kit::component::text::{RangeHighlight, TextView, TextViewState, TextViewStyle};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, Context, Entity, EventEmitter, FocusHandle, Focusable, ImageCacheError, ImageSource, KeyBinding, ListOffset, SharedString, Subscription, WeakEntity, Window, actions, div, px};

use crate::code_editor::{CodeEditorView, bar};
use crate::doc_store::Document;
use crate::find::{FindBar, FindEvent};
use crate::local_images::{HELD_BYTES_MAX, LocalImages, Places};

actions!(deckhand_markdown, [TogglePreview]);

const CONTEXT: &str = "DeckhandMarkdown";
/// The text column's widest (MD_MAX_W).
const COLUMN: f32 = 860.;

pub(crate) fn init(cx: &mut App) {
    #[cfg(target_os = "macos")]
    cx.bind_keys([KeyBinding::new("cmd-shift-v", TogglePreview, Some(CONTEXT))]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([KeyBinding::new("ctrl-shift-v", TogglePreview, Some(CONTEXT))]);
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MarkdownMode {
    #[default]
    Preview,
    Source,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum MarkdownEvent {
    /// A click on a link to anywhere but this document, as it is written there: the core's
    /// markdown_follow says what it is and opens it.
    LinkClicked(SharedString),
    ModeChanged(MarkdownMode),
    /// Its buttons: this file, in a pane that has not the focus too.
    Edit,
    Reveal,
}

pub struct MarkdownView {
    doc: Entity<Document>,
    source: Entity<CodeEditorView>,
    preview: Entity<TextViewState>,
    /// The text the preview has.
    previewed: Rope,
    /// Its number (`DocSync::text_id`).
    previewed_id: u64,
    images: Entity<LocalImages>,
    mode: MarkdownMode,
    focus: FocusHandle,
    /// Find in the preview (the source has its own), and the text it looked in last.
    finding: Option<(Entity<FindBar>, Rope, Subscription)>,
    _changed: [Subscription; 2],
}

impl EventEmitter<MarkdownEvent> for MarkdownView {}

impl MarkdownView {
    pub fn new(doc: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let source = cx.new(|cx| CodeEditorView::new(doc.clone(), window, cx).show_toolbar(false));
        let (previewed, previewed_id) = (doc.read(cx).sync().text().clone(), doc.read(cx).sync().text_id());
        let preview = cx.new(|cx| TextViewState::markdown(&previewed.to_string(), cx).hit_testable(deckhand_kit::scripted())); // (a script clicks its text)
        let images = cx.new(|cx| LocalImages::new(Places::of_this_user(), HELD_BYTES_MAX, cx));
        let changed = [cx.observe(&doc, |this, _, cx| this.refresh(cx)), cx.observe(&preview, |this, _, cx| this.look_again(cx))];
        Self { doc, source, preview, previewed, previewed_id, images, mode: MarkdownMode::default(), focus: cx.focus_handle(), finding: None, _changed: changed }
    }

    pub fn mode(&self) -> MarkdownMode {
        self.mode
    }

    /// The code editor of the source, there in either mode.
    pub fn source(&self) -> &Entity<CodeEditorView> {
        &self.source
    }

    pub fn preview(&self) -> &Entity<TextViewState> {
        &self.preview
    }

    /// The images the preview shows.
    pub fn images(&self) -> &Entity<LocalImages> {
        &self.images
    }

    pub fn set_mode(&mut self, mode: MarkdownMode, window: &mut Window, cx: &mut Context<Self>) {
        if self.mode == mode {
            return;
        }
        self.mode = mode;
        self.close_find(cx);
        self.refresh(cx);
        window.focus(&self.focus_handle(cx), cx);
        cx.emit(MarkdownEvent::ModeChanged(mode));
        cx.notify();
    }

    pub fn toggle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let other = if self.mode == MarkdownMode::Preview { MarkdownMode::Source } else { MarkdownMode::Preview };
        self.set_mode(other, window, cx);
    }

    /// The preview follows the live text, unsaved edits and all; not while nobody sees it.
    fn refresh(&mut self, cx: &mut Context<Self>) {
        if self.mode == MarkdownMode::Preview {
            let (text, id) = (self.doc.read(cx).sync().text().clone(), self.doc.read(cx).sync().text_id());
            if id != self.previewed_id {
                self.images.update(cx, |i, cx| i.document_changed(cx));
                self.preview.update(cx, |p, cx| p.set_text(&text.to_string(), cx));
                (self.previewed, self.previewed_id) = (text, id);
            }
            cx.notify();
        }
    }

    /// A link was clicked.
    pub fn follow(&mut self, url: &str, cx: &mut Context<Self>) {
        match url.strip_prefix('#') {
            Some(anchor) => {
                self.scroll_to_heading(&percent_decode(anchor), cx);
            }
            None => cx.emit(MarkdownEvent::LinkClicked(url.to_owned().into())),
        }
    }

    /// Shows the heading with this id in the preview, its section below it. False: there is none.
    pub fn scroll_to_heading(&mut self, id: &str, cx: &mut Context<Self>) -> bool {
        self.preview.update(cx, |p, cx| {
            let text = p.rendered_text();
            let Some((_, at)) = headings(text.source()).into_iter().find(|(known, _)| known == id) else { return false };
            // `reveal_range` alone goes no further than it must: from above, a heading would be the last line
            // on screen. (It is what gets there in a page that was not laid out yet.)
            let blocks = parse_markdown(text.source(), Arc::default()).unwrap_or_default();
            let block = blocks.iter().rposition(|b| b.span().is_some_and(|span| span.start <= at.start));
            let revealed = text.range_for_source(at).is_some_and(|range| p.reveal_range(range, cx).is_ok());
            if let Some(item_ix) = block.filter(|_| revealed) {
                p.list_state().scroll_to(ListOffset { item_ix, offset_in_item: px(0.) });
            }
            revealed
        })
    }

    // ---- find in the preview ----

    /// Opens find over the preview, or goes back to it.
    pub fn find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.preview.read(cx).selected_text();
        let (bar, ..) = self.finding.get_or_insert_with(|| {
            let bar = cx.new(|cx| FindBar::new(window, cx));
            let events = cx.subscribe_in(&bar, window, Self::on_find);
            (bar, Rope::new(), events)
        });
        bar.update(cx, |bar, cx| bar.show(selected.trim(), window, cx));
        cx.notify();
    }

    pub fn finding(&self) -> Option<&Entity<FindBar>> {
        self.finding.as_ref().map(|(bar, ..)| bar)
    }

    pub fn find_step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.finding().cloned() {
            Some(bar) => bar.update(cx, |bar, cx| bar.step_on(back, cx)),
            None => self.find(window, cx),
        }
    }

    fn close_find(&mut self, cx: &mut Context<Self>) {
        if self.finding.take().is_some() {
            self.preview.update(cx, |p, cx| p.clear_range_highlights(cx));
            cx.notify();
        }
    }

    fn look(&mut self, goes: bool, cx: &mut Context<Self>) {
        let Some((bar, looked, _)) = &mut self.finding else { return };
        *looked = self.previewed.clone();
        let text = self.preview.read(cx).rendered_text();
        let text = text.as_str().to_owned();
        bar.update(cx, |bar, cx| {
            let near = bar.current_match().map_or(0, |m| m.start);
            bar.look(move || text, Vec::new(), near, goes, cx);
        });
    }

    /// The text changed, and its page is there.
    fn look_again(&mut self, cx: &mut Context<Self>) {
        if self.finding.as_ref().is_some_and(|(_, looked, _)| !same_text(looked, &self.previewed)) && !self.preview.read(cx).is_parsing() {
            self.look(false, cx);
        }
    }

    fn on_find(&mut self, bar: &Entity<FindBar>, event: &FindEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FindEvent::Asked => self.look(true, cx),
            FindEvent::Found { goes } => {
                let marks = bar.read(cx).marks().map(|(range, current)| {
                    let (ground, ink) = FindBar::colors(current, cx);
                    let mark = RangeHighlight::new(range, ground);
                    if let Some(ink) = ink { mark.with_foreground(ink) } else { mark }
                });
                let (marks, current) = (marks.collect::<Vec<_>>(), bar.read(cx).current_match().filter(|_| *goes));
                self.preview.update(cx, |p, cx| {
                    // (a page that is another by now has its own search coming)
                    let _ = p.set_range_highlights(marks, cx);
                    if let Some(current) = current {
                        let _ = p.reveal_range(current, cx);
                    }
                });
                cx.notify(); // (how many there are is told, be it none)
            }
            FindEvent::Step { back } => self.find_step(*back, window, cx),
            FindEvent::Replace { .. } | FindEvent::Within(_) => {}
            FindEvent::Closed => {
                self.close_find(cx);
                window.focus(&self.focus, cx);
            }
        }
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let button = |id: &'static str, label: &'static str, mode: MarkdownMode, cx: &mut Context<Self>| {
            Button::new(id).xsmall().ghost().label(label).selected(self.mode == mode).on_click(cx.listener(move |this, _, window, cx| this.set_mode(mode, window, cx)))
        };
        let modes = [button("preview", "Preview", MarkdownMode::Preview, cx), button("source", "Source", MarkdownMode::Source, cx)];
        let caret = self.mode == MarkdownMode::Source;
        let title = self.source.update(cx, |source, cx| source.title(caret, cx).into_any_element());
        // (the caret, the lines and what is found are the source's)
        let tools = (self.mode == MarkdownMode::Source).then(|| self.source.update(cx, |source, cx| source.bar_tools(cx).into_any_element()));
        // (not the window's actions themselves: those are about the tab the core has the focus on, which a click
        // in another pane changes only later)
        let tool = |id: &'static str, icon: IconName, like: &str, does: fn(&mut Self, &mut Window, &mut Context<Self>), cx: &mut Context<Self>| {
            let label = action(like).expect("an action of the window").label;
            IconButton::new(id, icon, label).size(ControlSize::Sm).on_click(cx.listener(move |this, _, window, cx| does(this, window, cx)))
        };
        let page = (self.mode == MarkdownMode::Preview).then(|| {
            [
                tool("markdown-find", IconName::Search, "find_in_file", Self::find, cx),
                tool("markdown-edit", IconName::Pencil, "markdown_edit", |_, _, cx| cx.emit(MarkdownEvent::Edit), cx),
                tool("markdown-reveal", IconName::FolderOpen, "reveal_file", |_, _, cx| cx.emit(MarkdownEvent::Reveal), cx),
            ]
        });
        bar(cx).children(modes).child(title).children(tools).children(page.into_iter().flatten())
    }
}

impl Focusable for MarkdownView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.mode {
            MarkdownMode::Preview => self.focus.clone(),
            MarkdownMode::Source => self.source.focus_handle(cx),
        }
    }
}

impl Render for MarkdownView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = v_flex()
            .size_full()
            .bg(cx.theme().background)
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &TogglePreview, window, cx| this.toggle(window, cx)))
            .child(self.bar(cx))
            .children(self.finding().cloned());
        let body = div().flex_1().min_h_0().w_full();
        let refused = self.doc.read(cx).sync().refused().is_some();
        if self.mode == MarkdownMode::Source || refused {
            return root.child(body.child(self.source.clone())); // which says why it was refused
        }
        let this = cx.entity().downgrade();
        let style = TextViewStyle { highlight_theme: cx.theme().highlight_theme.clone(), is_dark: cx.theme().is_dark(), ..Default::default() };
        let (file, images) = (PathBuf::from(self.doc.read(cx).sync().path()), self.images.downgrade());
        let text = TextView::new(&self.preview).scrollable(true).selectable(true).style(style).image_source(move |url| image_source(&file, url, &images)).on_link_click(move |url, _, _, cx| {
            let _ = this.update(cx, |this, cx| this.follow(url, cx));
        });
        root.child(body.track_focus(&self.focus).flex().justify_center().child(div().h_full().w_full().max_w(px(COLUMN)).px_8().py_4().child(text)))
    }
}

/// A local image shows; of any other only its alt text, so that no document reaches the network.
/// GPUI's own loader never gets its path: it reads any file, and all of it.
fn image_source(document: &Path, url: &str, images: &WeakEntity<LocalImages>) -> ImageSource {
    let (path, images) = (image_path(document, url), images.clone());
    ImageSource::from(move |window: &mut Window, cx: &mut App| {
        let shown = path.as_ref().and_then(|path| images.update(cx, |images, cx| images.get(path, window, cx)).ok());
        shown.unwrap_or_else(|| Some(Err(ImageCacheError::Asset("not a local image".into()))))
    })
}

/// The image file `url` names, relative to the document or absolute (md_embed_path).
fn image_path(document: &Path, url: &str) -> Option<PathBuf> {
    let path = percent_decode(url.trim().split(['?', '#']).next()?);
    let scheme = path.split('/').next()?.contains(':');
    if scheme || path.starts_with("//") || path.contains(|c: char| c.is_control() || c == '\\') {
        return None;
    }
    let path = document.parent()?.join(path);
    let kind = path.extension()?.to_str()?.to_ascii_lowercase();
    ["png", "jpg", "jpeg", "gif", "webp", "bmp", "svg"].contains(&kind.as_str()).then_some(path)
}

/// Each heading's id (GitHub's: a link's `#section`) and where its line is in `source`.
fn headings(source: &str) -> Vec<(String, Range<usize>)> {
    let mut out: Vec<(String, Range<usize>)> = Vec::new();
    // each id taken, and the last number given to a heading that would have had it
    let mut taken: HashMap<String, usize> = HashMap::new();
    let mut fence: Option<&str> = None;
    let mut above: Option<Range<usize>> = None; // the paragraph line an underline makes a heading of
    let mut at = 0;
    for raw in source.split_inclusive('\n') {
        let start = at;
        at += raw.len();
        let line = raw.trim_end();
        let text = line.trim_start();
        let indented = line.len() - text.len() > 3;
        let ticks = ["```", "~~~"].into_iter().find(|f| text.starts_with(f) && !indented);
        if fence.is_some() || ticks.is_some() {
            fence = match fence {
                Some(open) if ticks == Some(open) => None,
                Some(open) => Some(open),
                None => ticks,
            };
            above = None;
            continue;
        }
        let begin = start + line.len() - text.len();
        let hashes = text.bytes().take_while(|b| *b == b'#').count();
        let underline = !text.is_empty() && (text.bytes().all(|b| b == b'=') || text.bytes().all(|b| b == b'-'));
        let found = if !indented && (1..=6).contains(&hashes) && text[hashes..].starts_with([' ', '\t']) {
            Some(begin + hashes..start + line.len())
        } else if !indented && underline {
            above.take()
        } else {
            None
        };
        above = None;
        if let Some(range) = found {
            let title = source[range.clone()].trim().trim_end_matches('#').trim();
            let inner = range.start + source[range.clone()].find(title).unwrap_or(0);
            let base = slug(title);
            let mut id = base.clone();
            if let Some(last) = taken.get(&base) {
                let mut n = last + 1;
                id = format!("{base}-{n}");
                while taken.contains_key(&id) {
                    n += 1;
                    id = format!("{base}-{n}");
                }
                taken.insert(base, n);
            }
            taken.insert(id.clone(), 0);
            out.push((id, inner..inner + title.len()));
        } else if !text.is_empty() && !indented && !text.starts_with(['>', '#', '|']) {
            above = Some(begin..start + line.len());
        }
    }
    out
}

/// Lower case, spaces to dashes, other punctuation gone; a link's text without its address.
fn slug(title: &str) -> String {
    let mut out = String::new();
    let mut chars = title.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ']' if chars.peek() == Some(&'(') => while chars.next().is_some_and(|c| c != ')') {},
            ' ' | '-' => out.push(if c == ' ' { '-' } else { c }),
            c if c.is_alphanumeric() || c == '_' => out.extend(c.to_lowercase()),
            _ => {}
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let hex = |at: usize| b.get(at).and_then(|c| (*c as char).to_digit(16));
    let (mut out, mut i) = (Vec::with_capacity(b.len()), 0);
    while i < b.len() {
        match (b[i], hex(i + 1), hex(i + 2)) {
            (b'%', Some(hi), Some(lo)) => {
                out.push((hi * 16 + lo) as u8);
                i += 3;
            }
            (c, ..) => {
                out.push(c);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::time_budget;

    #[test]
    fn heading_ids_are_githubs() {
        let text = "# Hello, *World*! #\n\n```\n# not one\n```\nSet\nup it\n---\n## See [the docs](http://x/#y)\r\n# Hello World\n####### no\n    # code\nÉté_1\n=====\n";
        let found = headings(text);
        let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!(ids, ["hello-world", "up-it", "see-the-docs", "hello-world-1", "été_1"]);
        assert_eq!(&text[found[0].1.clone()], "Hello, *World*!");
        assert_eq!(&text[found[4].1.clone()], "Été_1");
        assert!(headings("").is_empty() && headings("---\n").is_empty());
        assert_eq!(percent_decode("a%20b%C3%A9%2"), "a bé%2");
    }

    #[test]
    fn thousands_of_the_same_heading_have_ids_at_once() {
        const N: usize = 20_000;
        let text = "# Same\n".repeat(N) + "# Same 5\n# Same-20000\n# Same\n# Same 5\n";
        let start = time_budget::ran();
        let found = headings(&text);
        let took = time_budget::ran() - start;
        let ids: Vec<&str> = found.iter().map(|(id, _)| id.as_str()).collect();
        assert_eq!((ids[0], ids[1], ids[N - 1]), ("same", "same-1", "same-19999"));
        assert_eq!(ids[N..], ["same-5-1", "same-20000", "same-20001", "same-5-2"]);
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len());
        // minutes when each looks through all before it, for every number
        time_budget::expect("20,000 headings that are the same", took, std::time::Duration::from_millis(100), time_budget::REST);
    }

    #[test]
    fn only_local_images_are_read() {
        // (`\` between folders is Windows' own)
        let at = |url: &str| image_path(Path::new("/p/docs/a.md"), url).map(|p| if cfg!(windows) { p.to_string_lossy().replace('\\', "/") } else { p.to_string_lossy().into_owned() });
        assert_eq!(at("img/x%20y%23.png?raw=1#f").as_deref(), Some("/p/docs/img/x y#.png"));
        assert_eq!(at("/abs/x.JPG").as_deref(), Some("/abs/x.JPG"));
        for refused in
            ["http://h/x.png", "https://h/x.png", "HTTPS%3A//h/x.png", "//h/x.png", "%2F%2Fh/x.png", "file:///x.png", "data:image/png;base64,AA", "a\\x.png", "a%00.png", "", "notes.txt", ".env"]
        {
            assert_eq!(at(refused), None, "{refused}");
        }
    }
}
