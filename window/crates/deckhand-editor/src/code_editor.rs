//! The code editor: gpui-component's Editor over a [`Document`]. The component has the text the
//! user sees, the carets, find and the syntax tree; the document has the truth. What the user
//! types goes to the document as ops, other clients' batches come back as ops, and undo, redo and
//! save are the core's (src/editor_view.odin is the Odin window's editor).

use std::ops::Range;
use std::rc::Rc;
use std::time::{Duration, Instant};

use deckhand_find::symbols::{self, Symbol};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::diff::DiffFile;
use gpui_kit::component::input::{
    Editor, EditorState, Escape, GutterDecoration, GutterDecorationCollection, GutterStyle, Input, InputEditsEvent, InputEvent, InputState, OverviewRulerDecoration, OverviewRulerDecorationCollection,
    OverviewRulerLane, Position, Redo, Rope, RopeExt as _, TabSize, Undo,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Selectable as _, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Action, App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, Hsla, KeyBinding, SharedString, Subscription, Task, Window, actions, div, point, px, relative};

use crate::doc_store::Document;
use crate::doc_sync::{SyncEvent, ViewId};
use crate::git_marks::{GitMark, GitMarkKind, git_marks};
use crate::ops::{self, Op};

actions!(deckhand_editor, [Save, FindNext, FindPrevious, GoToLine, SelectNextOccurrence, ToggleWrap]);

const CONTEXT: &str = "DeckhandEditor";

/// The editor's keys beside gpui-component's own (find, multi-cursor, indent, word moves).
pub(crate) fn init(cx: &mut App) {
    let on = Some(CONTEXT);
    #[cfg(target_os = "macos")]
    cx.bind_keys([
        KeyBinding::new("cmd-s", Save, on),
        KeyBinding::new("cmd-g", FindNext, on),
        KeyBinding::new("cmd-shift-g", FindPrevious, on),
        KeyBinding::new("cmd-l", GoToLine, on),
        KeyBinding::new("ctrl-g", GoToLine, on),
        KeyBinding::new("cmd-d", SelectNextOccurrence, on),
        KeyBinding::new("alt-z", ToggleWrap, on),
    ]);
    #[cfg(not(target_os = "macos"))]
    cx.bind_keys([
        KeyBinding::new("ctrl-s", Save, on),
        KeyBinding::new("f3", FindNext, on),
        KeyBinding::new("shift-f3", FindPrevious, on),
        KeyBinding::new("ctrl-g", GoToLine, on),
        KeyBinding::new("ctrl-d", SelectNextOccurrence, on),
        KeyBinding::new("alt-z", ToggleWrap, on),
    ]);
}

/// The git marks are worked out again this long after the last change (EDITOR_DIFF_DELAY).
const MARKS_DELAY: Duration = Duration::from_millis(250);
/// A batch of more ops than this goes into the component as one.
const APPLY_OPS_MAX: usize = 32;
/// Carets that "Select all occurrences" makes at most.
const OCCURRENCES_MAX: usize = 10_000;

pub enum EditorEvent {
    /// The caret went to another line or column.
    Moved,
    /// Something in its title row was clicked: the window's action it stands for.
    Run(&'static str),
}

pub struct CodeEditorView {
    doc: Entity<Document>,
    view: ViewId,
    editor: Entity<EditorState>,
    /// What the file is written in, as the toolbar and `editor_state` name it.
    language: SharedString,
    /// The component has it, and does not say it.
    soft_wrap: bool,
    show_toolbar: bool,
    /// Where the file is, as its title row shows it. None: by its path.
    folder: Option<SharedString>,
    symbols: Rc<[Symbol]>,
    /// Whether there is somewhere to go back to, and forward.
    travels: (bool, bool),
    /// The caret the toolbar shows ([`Self::cursor`]).
    at: (usize, usize),
    /// The component's text as the document last knew it, but for the batches still in our outbox.
    shown: Rope,
    /// A place to go once the text is here and laid out.
    pending_goto: Option<(usize, usize)>,
    goto_bar: Option<(Entity<InputState>, Subscription)>,
    /// A save was asked for while an input method composed: it goes when that is over.
    save_after: bool,
    /// Why the last command failed, until the next one works.
    note: Option<SharedString>,
    head: Option<String>,
    marks: Vec<GitMark>,
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    marks_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl CodeEditorView {
    pub fn new(doc: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let (language, grammar) = language_of(doc.read(cx).sync().path());
        // prose has lines as long as its paragraphs; code is broken where its author broke it
        let soft_wrap = language == "markdown";
        let (editor, gutter, ruler) = {
            let editor = cx.new(|cx| EditorState::new(window, cx).language(grammar).line_number(true).folding(true).indent_guides(true).soft_wrap(soft_wrap));
            let (gutter, ruler) = editor.update(cx, |e, cx| (e.create_gutter_decorations_collection(vec![], cx), e.create_overview_ruler_decorations_collection(vec![], cx)));
            (editor, gutter, ruler)
        };
        let subscriptions = vec![
            cx.subscribe_in(&editor, window, |this, _, event: &InputEditsEvent, window, cx| this.absorb(Some(event), window, cx)),
            // a composition ended, maybe with nothing changed: batches may wait for that. After the
            // component's edits event, which comes behind this and has each caret's own edit
            cx.observe_in(&editor, window, |this, _, window, cx| {
                let at = this.cursor(cx);
                if std::mem::replace(&mut this.at, at) != at {
                    cx.emit(EditorEvent::Moved);
                    cx.notify();
                }
                cx.defer_in(window, |this, window, cx| this.take_remote(window, cx))
            }),
            cx.subscribe_in(&doc, window, Self::on_sync),
            cx.observe(&doc, |_, _, cx| cx.notify()),
            cx.observe_global::<Theme>(|this, cx| this.show_marks(cx)),
            cx.on_release(|this, cx| {
                let (view, save) = (this.view, this.save_after);
                this.doc.update(cx, |d, cx| {
                    d.act(cx, |s| {
                        s.remove_view(view);
                        if save {
                            s.save(); // what was typed before the composition
                        }
                    })
                });
            }),
        ];
        let view = doc.update(cx, |d, cx| d.act(cx, |s| s.add_view()));
        let mut this = Self {
            doc,
            view,
            editor,
            language,
            soft_wrap,
            show_toolbar: true,
            folder: None,
            symbols: Rc::new([]),
            travels: (false, false),
            at: (1, 1),
            shown: Rope::new(),
            pending_goto: None,
            goto_bar: None,
            save_after: false,
            note: None,
            head: None,
            marks: Vec::new(),
            gutter,
            ruler,
            marks_task: None,
            _subscriptions: subscriptions,
        };
        let text = this.doc.read(cx).sync().text().clone();
        this.replace_text(text, window, cx);
        this
    }

    pub fn document(&self) -> &Entity<Document> {
        &self.doc
    }

    /// gpui-component's own state: carets, selections, scroll, find.
    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// The main caret's line and column (1-based, in characters).
    pub fn cursor(&self, cx: &App) -> (usize, usize) {
        let at = self.editor.read(cx).cursor_position();
        (at.line as usize + 1, at.character as usize + 1)
    }

    /// What is selected, by the main caret.
    pub fn selected_text(&self, cx: &App) -> String {
        self.editor.read(cx).selected_text().to_string()
    }

    /// What the file is written in: "markdown", "rust", "text" when it is nothing the editor knows.
    pub fn language(&self) -> &SharedString {
        &self.language
    }

    pub fn soft_wrap(&self, _: &App) -> bool {
        self.soft_wrap
    }

    pub fn set_soft_wrap(&mut self, on: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.soft_wrap = on;
        self.editor.update(cx, |e, cx| e.set_soft_wrap(on, window, cx));
        cx.notify();
    }

    /// Without its toolbar: whoever shows it has [`Self::title`] and [`Self::tools`] in one of its own.
    pub fn show_toolbar(mut self, show: bool) -> Self {
        self.show_toolbar = show;
        self
    }

    pub fn set_folder(&mut self, folder: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.folder = Some(folder.into());
        cx.notify();
    }

    /// What is in the file: the title row says which of them the caret is in.
    pub fn set_symbols(&mut self, symbols: Rc<[Symbol]>, cx: &mut Context<Self>) {
        self.symbols = symbols;
        cx.notify();
    }

    pub fn set_travels(&mut self, back: bool, forward: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.travels, (back, forward)) != (back, forward) {
            cx.notify();
        }
    }

    pub fn marks(&self) -> &[GitMark] {
        &self.marks
    }

    // ---- between the component and the document ----

    /// Takes what the user did in the component to the document. The component's events come when
    /// the change that made them is over, so one may be of a text taken already: the texts decide.
    fn absorb(&mut self, event: Option<&InputEditsEvent>, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text().clone();
        if text == self.shown {
            return;
        }
        let exact = event.map(event_ops).filter(|ops| ops::shape(ops, self.shown.len()) && applied(&self.shown, ops) == text);
        let ops = exact.map_or_else(|| ops::changes(&self.shown, &text), |ops| ops::narrow(&self.shown, ops));
        self.shown = text;
        self.note = None;
        // a line typed or pasted ends as the file's lines do
        let eol = self.doc.read(cx).sync().eol().to_owned();
        let fixes = eol_fixes(&ops, &eol);
        let ops = if fixes.is_empty() { ops } else { ops::compose(&ops, &fixes) };
        let view = self.view;
        if self.doc.update(cx, |d, cx| d.act(cx, |s| s.local_edit(view, ops, Instant::now()))) {
            self.apply(&fixes, false, window, cx);
        } else {
            self.doc.update(cx, |d, _| d.take_remote(view));
            let text = self.doc.read(cx).sync().text().clone();
            self.apply(&ops::diff(&self.shown, &text), false, window, cx);
        }
        self.marks_later(cx);
    }

    /// Takes the document's batches into the component; not while an input method composes in it.
    fn take_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.editor.read(cx).is_composing() {
            return;
        }
        self.absorb(None, window, cx);
        let view = self.view;
        let batches = self.doc.update(cx, |d, _| d.take_remote(view));
        if !batches.is_empty() {
            for batch in batches {
                self.apply(&batch.ops, batch.own, window, cx);
            }
            self.marks_later(cx);
        }
        if std::mem::take(&mut self.save_after) {
            self.save(window, cx);
        }
    }

    /// Changes the component's text by `ops`, which the document has. The carets, the selections
    /// and the lines in view stay where they are in the text; `own`: this window's undo or redo,
    /// the caret goes to it.
    fn apply(&mut self, ops: &[Op], own: bool, window: &mut Window, cx: &mut Context<Self>) {
        if ops.is_empty() {
            return;
        }
        let next = applied(&self.shown, ops);
        if self.shown.len() == 0 {
            return self.replace_text(next, window, cx);
        }
        let whole;
        let edits = if ops.len() > APPLY_OPS_MAX {
            whole = ops::diff(&self.shown, &next);
            &whole
        } else {
            ops
        };
        let place = |p: usize| ops::map_pos(p, ops, false, true);
        self.editor.update(cx, |e, cx| {
            let selections = match ops.last() {
                Some(last) if own => {
                    let end = last.end().saturating_add_signed(ops::delta(ops));
                    vec![(end..end, false)]
                }
                _ => e.selections().into_iter().map(|(r, reversed)| (place(r.start)..place(r.end), reversed)).collect(),
            };
            let mut scroll = e.scroll_offset();
            if let (Some(rows), Some(height)) = (e.visible_row_range(), e.line_height()) {
                let top = e.text().line_start_offset(rows.start);
                let moved = next.offset_to_point(place(top)).row as f32 - rows.start as f32;
                scroll = point(scroll.x, scroll.y - height * moved);
            }
            for op in edits.iter().rev() {
                e.set_selected_range(op.at..op.end(), cx);
                e.replace(op.ins.clone(), window, cx);
            }
            if *e.text() != next {
                e.set_value(next.to_string(), window, cx); // never: the component moved an edge
            }
            e.set_selections(selections, cx);
            if !own {
                e.set_scroll_offset(scroll, cx);
            }
        });
        self.shown = next;
    }

    /// A text with nothing to keep of the one before: the first of a document.
    fn replace_text(&mut self, text: Rope, window: &mut Window, cx: &mut Context<Self>) {
        let whole = text.to_string();
        let tabs = indent_of(&whole);
        self.editor.update(cx, |e, cx| {
            e.set_tab_size(tabs, cx);
            e.set_value(whole, window, cx);
        });
        self.shown = text;
        self.marks_later(cx);
    }

    fn on_sync(&mut self, _: &Entity<Document>, event: &SyncEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SyncEvent::Remote | SyncEvent::Opened => self.take_remote(window, cx),
            SyncEvent::Failed(why) => self.note = Some(why.clone().into()),
            SyncEvent::Saved => self.note = None,
            SyncEvent::OpOver { .. } | SyncEvent::Conflict | SyncEvent::Compared { .. } | SyncEvent::Refused(_) | SyncEvent::Closed => {}
        }
        cx.notify();
    }

    // ---- git marks ----

    /// The file's text in HEAD; None: not in a repository, or untracked (no marks).
    pub fn set_head(&mut self, head: Option<String>, cx: &mut Context<Self>) {
        self.head = head;
        self.marks_later(cx);
    }

    fn marks_later(&mut self, cx: &mut Context<Self>) {
        let Some(head) = self.head.clone() else {
            self.marks_task = None;
            if !self.marks.is_empty() {
                self.marks.clear();
                self.show_marks(cx);
            }
            return;
        };
        let text = self.shown.clone();
        let wait = cx.background_executor().timer(MARKS_DELAY);
        self.marks_task = Some(cx.spawn(async move |this, cx| {
            wait.await;
            let marks = cx.background_executor().spawn(async move { git_marks(&head, &text.to_string()) }).await;
            let _ = this.update(cx, |this, cx| {
                this.marks = marks;
                this.show_marks(cx);
            });
        }));
    }

    fn show_marks(&mut self, cx: &mut Context<Self>) {
        let marks: Vec<(Range<usize>, Hsla)> = {
            let status = &cx.theme().highlight_theme.style.status;
            let color = |kind| match kind {
                GitMarkKind::Added => status.created(cx),
                GitMarkKind::Modified => status.modified(cx),
                GitMarkKind::Removed => status.deleted(cx),
            };
            self.marks.iter().map(|m| (m.bytes(&self.shown), color(m.kind))).collect()
        };
        self.gutter.set(marks.iter().map(|(r, c)| GutterDecoration::new(r.clone()).with_color(*c)).collect(), cx);
        self.ruler.set(marks.into_iter().map(|(r, c)| OverviewRulerDecoration::new(r).with_lane(OverviewRulerLane::Left).with_color(c)).collect(), cx);
    }

    // ---- commands ----

    /// While an input method composes, its text is not the user's yet: the save waits for the end.
    /// Its number, when it is asked for now ([`DocSync::save_op`](crate::doc_sync::DocSync::save_op)).
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        if self.editor.read(cx).is_composing() {
            self.save_after = true;
            return None;
        }
        self.absorb(None, window, cx);
        self.doc.update(cx, |d, cx| d.act(cx, |s| s.save_op()))
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.doc.update(cx, |d, cx| d.act(cx, |s| s.undo()));
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.doc.update(cx, |d, cx| d.act(cx, |s| s.redo()));
    }

    pub fn find(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.open_search(false, cx));
    }

    /// Find, with the field for what takes the matches' place.
    pub fn replace(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| e.open_search(true, cx));
    }

    pub fn find_step(&mut self, back: bool, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            if !e.search_session().is_active() {
                e.open_search(false, cx);
            }
            if back { e.previous_search_match(cx) } else { e.next_search_match(cx) }
        });
        cx.notify();
    }

    /// Adds the next place the selected text is at to the selections (the word at the caret first).
    pub fn select_next_occurrence(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            let selections = e.selections();
            let main = selections[0].0.clone();
            if main.is_empty() {
                if let Some(word) = e.text().word_range(main.start) {
                    e.set_selected_range(word, cx);
                }
                return;
            }
            let text = e.text().to_string();
            let from = selections.iter().map(|(r, _)| r.end).max().unwrap_or(main.end);
            let ahead = text[from..].match_indices(&text[main.clone()]).map(|(i, _)| from + i);
            let around = text[..from].match_indices(&text[main.clone()]).map(|(i, _)| i);
            let next = ahead.chain(around).find(|at| selections.iter().all(|(r, _)| at + main.len() <= r.start || r.end <= *at));
            if let Some(at) = next {
                e.add_selection(at..at + main.len(), cx);
            }
        });
    }

    /// Selects every place the selected text is at (the word at the caret's, when nothing is selected).
    /// Two that touch become one selection: the component joins them.
    pub fn select_all_occurrences(&mut self, cx: &mut Context<Self>) {
        self.editor.update(cx, |e, cx| {
            let chosen = e.selections()[0].0.clone();
            let main = if chosen.is_empty() { e.text().word_range(chosen.start).unwrap_or(chosen) } else { chosen };
            if main.is_empty() {
                return;
            }
            let text = e.text().to_string();
            let word = &text[main.clone()];
            let ahead = text[main.end..].match_indices(word).map(|(at, _)| main.end + at);
            let around = text[..main.start].match_indices(word).map(|(at, _)| at);
            // (the first is the main one: the view stays at it)
            let all = std::iter::once(main.start).chain(ahead).chain(around).take(OCCURRENCES_MAX);
            e.set_selections(all.map(|at| (at..at + main.len(), false)).collect(), cx);
            cx.notify();
        });
    }

    /// Puts the caret at a line and a column (1-based, in characters; past the end: the end) and
    /// shows it, now or when the text is there.
    pub fn go_to(&mut self, line: usize, column: usize, cx: &mut Context<Self>) {
        self.pending_goto = Some((line.max(1), column.max(1)));
        self.goto_now(cx);
        cx.notify();
    }

    fn goto_now(&mut self, cx: &mut Context<Self>) {
        let Some((line, column)) = self.pending_goto.filter(|_| self.doc.read(cx).sync().is_open()) else { return };
        let laid_out = self.editor.update(cx, |e, cx| {
            let row = (line - 1).min(e.text().lines_len() - 1);
            let at = e.text().position_to_offset(&Position::new(row as u32, (column - 1).min(u32::MAX as usize) as u32));
            e.set_selected_range(at..at, cx);
            let (Some(rows), Some(height)) = (e.visible_row_range(), e.line_height()) else { return false };
            if !rows.contains(&row) || row + 1 >= rows.end {
                let above = row.saturating_sub(rows.len() / 3);
                e.set_scroll_offset(point(px(0.), -(height * above as f32)), cx);
            }
            true
        });
        if laid_out {
            self.pending_goto = None;
        }
    }

    pub fn open_goto_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).placeholder("line or line:column"));
        input.update(cx, |i, cx| i.focus(window, cx));
        let entered = cx.subscribe_in(&input, window, |this, input, event: &InputEvent, window, cx| {
            if let InputEvent::PressEnter { .. } = event {
                if let Some((line, column)) = parse_place(&input.read(cx).value()) {
                    this.go_to(line, column, cx);
                }
                this.close_goto_bar(window, cx);
            }
        });
        self.goto_bar = Some((input, entered));
        cx.notify();
    }

    fn close_goto_bar(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.goto_bar = None;
        self.editor.update(cx, |e, cx| e.focus(window, cx));
        cx.notify();
    }

    /// Undo and redo in the text are the core's; in the find and go-to fields they are the field's.
    fn takes_keys(&self, window: &Window, cx: &App) -> bool {
        let e = self.editor.read(cx);
        e.focus_handle(cx).is_focused(window) && !e.is_composing()
    }

    // ---- drawing ----

    /// Back and forward, then where the caret is: folder › file › symbol, each of which can be clicked. A
    /// dot is at the file's name while it has unsaved changes. `caret`: without it (a preview) there is no symbol.
    pub(crate) fn title(&self, caret: bool, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let sync = self.doc.read(cx).sync();
        let (folder, name) = sync.path().rsplit_once('/').unwrap_or(("", sync.path()));
        let folder = self.folder.clone().unwrap_or_else(|| folder.to_owned().into());
        let (muted, ink, dirty) = (cx.theme().muted_foreground, cx.theme().foreground, sync.dirty());
        let run = |action: &'static str| cx.listener(move |_, _: &ClickEvent, _, cx| cx.emit(EditorEvent::Run(action)));
        let arrow = |id: &'static str, icon: IconName, tip: &'static str, action: &'static str, on: bool| {
            Button::new(id).xsmall().ghost().icon(icon).tooltip(tip).accessibility_label(tip).disabled(!on).on_click(run(action))
        };
        let crumb = |id: usize, text: SharedString, tip: &'static str, action: &'static str| {
            div()
                .id(("crumb", id))
                .cursor_pointer()
                .hover(move |style| style.text_color(ink))
                .role(gpui_kit::Role::Link)
                .aria_label(text.clone())
                .tooltip(move |window, cx| Tooltip::new(tip).build(window, cx))
                .on_click(run(action))
                .child(text)
        };
        let next = || Icon::new(IconName::ChevronRight).xsmall().flex_none();
        let inside = if caret { symbols::around(&self.symbols, self.at.0) } else { Vec::new() };
        let inside = inside
            .into_iter()
            .enumerate()
            .flat_map(|(i, one)| [next().into_any_element(), crumb(2 + i, one.name.clone().into(), "Go to a symbol of the file", "goto_symbol").min_w_0().truncate().into_any_element()]);
        let folder = (!folder.is_empty()).then(|| {
            let mut folder = crumb(0, folder, "Show the project's files", "show_files").min_w_0().truncate();
            folder.style().flex_shrink = Some(100.);
            folder
        });
        h_flex()
            .flex_1()
            .min_w_0()
            .gap_1()
            .text_color(muted)
            .child(arrow("editor-back", IconName::ArrowLeft, "Go back (⌃−)", "go_back", self.travels.0))
            .child(arrow("editor-forward", IconName::ArrowRight, "Go forward (⌃⇧−)", "go_forward", self.travels.1))
            // (the folder gives way first, the name never)
            .when_some(folder, |title, folder| title.child(folder).child(next()))
            .child(crumb(1, name.to_owned().into(), "Open another file", "open_file").flex_none().text_color(ink))
            .when(dirty, |title| title.child(div().id("unsaved").flex_none().text_color(cx.theme().warning).role(gpui_kit::Role::Image).aria_label("Unsaved changes").child("●")))
            .children(inside)
    }

    /// Wrap, Find, Go to line and Save, then the language and where the caret is.
    pub(crate) fn tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (sync, muted) = (self.doc.read(cx).sync(), cx.theme().muted_foreground);
        let saves = sync.dirty() && !sync.readonly();
        let (line, column) = self.cursor(cx);
        let tool = |id: &'static str, label: &'static str, tip: &'static str, action: &dyn Action| Button::new(id).xsmall().ghost().label(label).tooltip_with_action(tip, action, Some(CONTEXT));
        h_flex()
            .flex_none()
            .gap_1()
            .child(tool("editor-wrap", "Wrap", "Wrap long lines", &ToggleWrap).selected(self.soft_wrap).on_click(cx.listener(|this, _, window, cx| this.set_soft_wrap(!this.soft_wrap, window, cx))))
            .child(Button::new("editor-find").xsmall().ghost().label("Find").on_click(cx.listener(|this, _, _, cx| this.find(cx))))
            .child(tool("editor-goto", "Go to line", "Go to a line, or line:column", &GoToLine).on_click(cx.listener(|this, _, window, cx| this.open_goto_bar(window, cx))))
            .child(tool("editor-save", "Save", "Save the file", &Save).disabled(!saves).on_click(cx.listener(|this, _, window, cx| {
                this.save(window, cx);
            })))
            .child(div().text_color(muted).child(format!("{} · Ln {line}, Col {column}", self.language)))
    }

    fn banner(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let sync = self.doc.read(cx).sync();
        let name = sync.path().rsplit('/').next().unwrap_or_default().to_owned();
        let (text, conflict): (SharedString, bool) = if sync.conflict() {
            (format!("{name} changed on disk. You have unsaved changes.").into(), true)
        } else if sync.missing() {
            (format!("{name} is gone from disk. Save writes it again.").into(), false)
        } else {
            (self.note.clone()?, false)
        };
        let ask = |id: &'static str, label: &'static str, does: fn(&mut crate::doc_sync::DocSync)| {
            let doc = self.doc.clone();
            Button::new(id).small().ghost().label(label).on_click(move |_, _, cx| doc.update(cx, |d, cx| d.act(cx, does)))
        };
        Some(
            bar(cx)
                .bg(cx.theme().muted)
                .child(div().flex_1().min_w_0().truncate().child(text))
                .when(conflict, |bar| bar.child(ask("compare", "Compare", |s| s.compare("disk"))).child(ask("reload", "Reload", |s| s.reload())).child(ask("keep", "Keep Mine", |s| s.keep_mine()))),
        )
    }
}

impl EventEmitter<EditorEvent> for CodeEditorView {}

impl Focusable for CodeEditorView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        self.editor.read(cx).focus_handle(cx)
    }
}

impl Render for CodeEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.pending_goto.is_some() {
            cx.on_next_frame(window, |this, _, cx| this.goto_now(cx));
        }
        let (readonly, refused) = {
            let sync = self.doc.read(cx).sync();
            (sync.readonly() || !sync.is_open(), sync.refused().map(|why| SharedString::from(why.to_owned())))
        };
        let root = v_flex().size_full().bg(cx.theme().background).key_context(CONTEXT);
        if let Some(why) = refused {
            return root.items_center().justify_center().p_4().text_color(cx.theme().muted_foreground).child(why);
        }
        let style = &cx.theme().highlight_theme.style;
        let mut gutter = GutterStyle::default();
        if let Some(color) = style.editor_line_number {
            gutter = gutter.with_line_number_color(color);
        }
        if let Some(color) = style.editor_active_line_number {
            gutter = gutter.with_active_line_number_color(color);
        }
        root.capture_action(cx.listener(|this, _: &Undo, window, cx| {
            if this.takes_keys(window, cx) {
                cx.stop_propagation();
                this.undo(cx);
            }
        }))
        .capture_action(cx.listener(|this, _: &Redo, window, cx| {
            if this.takes_keys(window, cx) {
                cx.stop_propagation();
                this.redo(cx);
            }
        }))
        .capture_action(cx.listener(|this, _: &Escape, window, cx| {
            if this.goto_bar.is_some() {
                cx.stop_propagation();
                this.close_goto_bar(window, cx);
            }
        }))
        .on_action(cx.listener(|this, _: &Save, window, cx| {
            this.save(window, cx);
        }))
        .on_action(cx.listener(|this, _: &FindNext, _, cx| this.find_step(false, cx)))
        .on_action(cx.listener(|this, _: &FindPrevious, _, cx| this.find_step(true, cx)))
        .on_action(cx.listener(|this, _: &GoToLine, window, cx| this.open_goto_bar(window, cx)))
        .on_action(cx.listener(|this, _: &SelectNextOccurrence, _, cx| this.select_next_occurrence(cx)))
        .on_action(cx.listener(|this, _: &ToggleWrap, window, cx| this.set_soft_wrap(!this.soft_wrap, window, cx)))
        .when(self.show_toolbar, |root| root.child(bar(cx).child(self.title(true, cx)).child(self.tools(cx))))
        .children(self.banner(cx))
        .when_some(self.goto_bar.as_ref(), |root, (input, _)| root.child(bar(cx).child(div().w(px(280.)).child(Input::new(input).small()))))
        .child(div().flex_1().min_h_0().w_full().child(Editor::new(&self.editor).h(relative(1.)).bordered(false).rounded_none().readonly(readonly).gutter_style(gutter)))
    }
}

/// A row over a file's text: its toolbar, what is wrong with it, a field.
pub(crate) fn bar(cx: &App) -> Div {
    h_flex().flex_none().w_full().overflow_hidden().px_3().py_1().gap_2().text_sm().border_b_1().border_color(cx.theme().border)
}

/// The language of the file at `path`, and the grammar that colours it.
fn language_of(path: &str) -> (SharedString, SharedString) {
    let file = path.rsplit('/').next().unwrap_or_default().to_ascii_lowercase();
    match file.rsplit_once('.').map(|(_, extension)| extension) {
        // it has no grammar here: Go's knows its comments, strings, numbers and most of its keywords
        Some("odin") => ("odin".into(), "go".into()),
        Some("markdown") => ("markdown".into(), "markdown".into()),
        Some("zsh" | "zshrc" | "bashrc") => ("bash".into(), "bash".into()),
        _ => {
            let language = DiffFile::unchanged(path.to_owned(), "").language();
            (language.clone(), language)
        }
    }
}

fn applied(text: &Rope, ops: &[Op]) -> Rope {
    let mut out = text.clone();
    ops::apply(&mut out, ops);
    out
}

/// The component's edits (each on the text after the one before) as one batch.
fn event_ops(event: &InputEditsEvent) -> Vec<Op> {
    event.edits().iter().fold(Vec::new(), |ops, (edit, after)| {
        let op = Op::new(edit.start_byte, edit.old_end_byte - edit.start_byte, after.slice(edit.start_byte..edit.new_end_byte).to_string());
        ops::compose(&ops, &[op])
    })
}

/// What makes every line break `ops` put in the text one of `eol`, on the text after them
/// (ed_normalize_eol).
fn eol_fixes(ops: &[Op], eol: &str) -> Vec<Op> {
    let mut fixes = Vec::new();
    let mut shift = 0isize;
    for op in ops {
        let (at, bytes) = (op.at.saturating_add_signed(shift), op.ins.as_bytes());
        shift += op.ins.len() as isize - op.del as isize;
        let mut i = 0;
        while let Some(k) = bytes[i..].iter().position(|b| matches!(b, b'\r' | b'\n')) {
            i += k;
            let len = if bytes[i..].starts_with(b"\r\n") { 2 } else { 1 };
            if &op.ins[i..i + len] != eol {
                fixes.push(Op::new(at + i, len, eol));
            }
            i += len;
        }
    }
    fixes
}

/// How the file indents: its first indented lines say.
fn indent_of(text: &str) -> TabSize {
    let mut narrowest = usize::MAX;
    for line in text.lines().take(1000).filter(|l| !l.trim().is_empty()) {
        if line.starts_with('\t') {
            return TabSize { tab_size: 4, hard_tabs: true };
        }
        let spaces = line.len() - line.trim_start_matches(' ').len();
        if spaces >= 2 {
            narrowest = narrowest.min(spaces);
        }
    }
    TabSize { tab_size: if narrowest <= 8 { narrowest } else { 4 }, hard_tabs: false }
}

/// "12" or "12:5".
fn parse_place(text: &str) -> Option<(usize, usize)> {
    let (line, column) = text.trim().split_once(':').unwrap_or((text.trim(), "1"));
    Some((line.trim().parse().ok()?, column.trim().parse().unwrap_or(1)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn line_breaks_become_the_files_own() {
        for (eol, typed, want) in [("\r\n", "a\nb\r\nc\rd", "a\r\nb\r\nc\r\nd"), ("\n", "a\nb\r\nc\rd\r\n", "a\nb\nc\nd\n"), ("\r\n", "\n\n", "\r\n\r\n")] {
            let text = Rope::from_str("é..é");
            let ops = vec![Op::new(0, 2, typed), Op::new(3, 1, typed)];
            let whole = ops::compose(&ops, &eol_fixes(&ops, eol));
            assert_eq!(applied(&text, &whole), *format!("{want}.{want}é"), "{typed:?}");
            assert!(eol_fixes(&whole, eol).is_empty());
        }
    }

    #[test]
    fn a_files_name_says_its_language() {
        let known = [
            ("/n/AGENTS.md", "markdown"),
            ("/n/notes.markdown", "markdown"),
            ("/p/service.toml", "toml"),
            ("/p/settings.json", "json"),
            ("/p/tsconfig.jsonc", "json"),
            ("/p/a.rs", "rust"),
            ("/p/a.js", "javascript"),
            ("/p/a.ts", "typescript"),
            ("/p/run.sh", "bash"),
            ("/h/.zshrc", "bash"),
            ("/p/a.yml", "yaml"),
            ("/p/a.YAML", "yaml"),
            ("/p/a.css", "css"),
            ("/p/a.html", "html"),
            ("/p/a.py", "python"),
            ("/p/a.go", "go"),
            ("/p/a.lua", "lua"),
        ];
        let grammars = gpui_kit::component::highlighter::LanguageRegistry::singleton();
        for (path, language) in known {
            assert_eq!(language_of(path), (language.into(), language.into()), "{path}");
            assert!(grammars.language(language).is_some(), "{language} has no grammar");
        }
        assert_eq!(language_of("/p/main.odin"), ("odin".into(), "go".into()));
        assert_eq!(language_of("/p.odin/README"), ("text".into(), "text".into()));
    }

    #[test]
    fn places_and_indents() {
        assert_eq!(parse_place(" 12:5 "), Some((12, 5)));
        assert_eq!(parse_place("12:"), Some((12, 1)));
        assert_eq!(parse_place("x"), None);
        assert!(indent_of("a\n\tb").hard_tabs);
        assert_eq!(indent_of("a\n    b\n  c\n").tab_size, 2);
        assert_eq!(indent_of("").tab_size, 4);
    }
}
