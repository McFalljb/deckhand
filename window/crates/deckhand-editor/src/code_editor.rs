//! The code editor: gpui-component's Editor over a [`Document`]. The component has the text the
//! user sees, the carets, find and the syntax tree; the document has the truth. What the user
//! types goes to the document as ops, other clients' batches come back as ops, and undo, redo and
//! save are the core's (src/editor_view.odin is the Odin window's editor).

use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;
use std::time::{SystemTime, UNIX_EPOCH};

use deckhand_find::symbols::{self, Symbol};
use deckhand_kit::code::edits::{Change, Edit};
use deckhand_kit::code::settings::indent_of;
use deckhand_kit::code::{CODE_CONTEXT, CodeCommand, CodeTools, FILE_CONTEXT, RunCode, TEXT_CONTEXT};
use deckhand_kit::{Button as KitButton, ControlSize, Input, KitThemeExt as _};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{
    Editor, EditorState, Escape, GutterDecorationCollection, GutterStyle, InputEditsEvent, InputEvent, InputState, OverviewRulerDecorationCollection, Position, RangeDecoration,
    RangeDecorationCollection, RangeDecorationStyle, Redo, Rope, RopeExt as _, TabSize, Undo,
};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{ActiveTheme as _, Disableable as _, Icon, IconName, Sizable as _, Theme, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{App, ClickEvent, Context, Div, Entity, EventEmitter, FocusHandle, Focusable, KeyDownEvent, MouseButton, SharedString, Subscription, Task, Window, div, point, px, relative};

use crate::blame::{Blame, BlameCommit, Blames};
use crate::diff_view::DiffView;
use crate::doc_store::{Comparison, Document, Recover};
use crate::doc_sync::{SyncEvent, ViewId};
use crate::find::{self, FindBar, FindEvent};
use crate::git_marks::{GitBase, GitMark};
use crate::languages;
use crate::ops::{self, Op};
use crate::settings::EditorSettings;

mod blamed;
mod peek;

/// A batch of more ops than this goes into the component as one.
const APPLY_OPS_MAX: usize = 32;

/// Find, while it is open.
struct Finding {
    bar: Entity<FindBar>,
    marks: RangeDecorationCollection,
    /// What was selected when it opened.
    selected: Vec<Range<usize>>,
    /// The only parts that are looked in; none: all of the text.
    within: Vec<Range<usize>>,
    /// Where the next match is looked for from, once the text has changed: behind what was replaced.
    after: Option<usize>,
    _events: Subscription,
}

pub enum EditorEvent {
    /// The caret went to another line or column.
    Moved,
    /// Something in its title row was clicked: the window's action it stands for.
    Run(&'static str),
    /// The user stages this change of the text, or takes it out of the index when it is staged
    /// ([`crate::git_marks::stage`]). No other is staged here until [`CodeEditorView::set_git`] is told what
    /// git has then.
    Stage { base: Arc<GitBase>, text: Rope, mark: GitMark },
    /// It shows who wrote the lines, and has none of the text as it is now: [`CodeEditorView::set_blame`].
    Blame,
    /// The user wants to see this commit.
    Commit(BlameCommit),
}

pub struct CodeEditorView {
    doc: Entity<Document>,
    view: ViewId,
    editor: Entity<EditorState>,
    /// Lines, comments, pairs and brackets.
    tools: Entity<CodeTools>,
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
    /// The caret the toolbar shows ([`Self::cursor`]), and how many there are.
    at: ((usize, usize), usize),
    indent: TabSize,
    /// How the text itself is indented, where it says so.
    indent_said: Option<TabSize>,
    /// The settings it was last drawn by.
    settings: EditorSettings,
    /// The core's word for why the text cannot be changed.
    readonly_why: Option<SharedString>,
    /// The component's text as the document last knew it, but for the batches still in our outbox.
    shown: Rope,
    /// A place to go once the text is here and laid out.
    pending_goto: Option<(usize, usize)>,
    goto_bar: Option<(Entity<InputState>, Subscription, bool)>, // field, events, invalid entry
    finding: Option<Finding>,
    /// The recoverable text beside the file, in the text's place.
    comparison: Option<(Comparison, Entity<DiffView>)>,
    /// Discard was pressed once.
    discards: bool,
    /// A save was asked for while an input method composed: it goes when that is over.
    save_after: bool,
    /// Why the last command failed, until the next one works.
    note: Option<SharedString>,
    /// The file as git has it, as last told.
    git: Option<Arc<GitBase>>,
    /// The same, what changed since and in which text: these three are of each other.
    base: Option<Arc<GitBase>>,
    marks: Vec<GitMark>,
    /// ...and how many lines are other than in HEAD ([`crate::git_marks::counts`]).
    counts: [usize; 3],
    marked: Rope,
    /// How often the marks were made: a press is of those it began on.
    made: usize,
    /// The mark whose popover is open.
    peek: Option<usize>,
    /// A button of the popover is held down.
    pressed: bool,
    /// A change is being staged: what git has is not read again yet.
    staging: bool,
    gutter: GutterDecorationCollection,
    ruler: OverviewRulerDecorationCollection,
    marks_task: Option<Task<()>>,
    /// Who wrote the lines, and the number of the text that is of ([`crate::doc_sync::DocSync::text_id`]).
    blames: Blames,
    blame: Option<(Rc<Blame>, u64)>,
    blame_task: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
}

impl CodeEditorView {
    pub fn new(doc: Entity<Document>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let language = languages::language_of(doc.read(cx).sync().path());
        let settings = EditorSettings::of(cx).clone();
        let soft_wrap = settings.wraps(&language);
        let (editor, gutter, ruler) = {
            let (numbers, guides) = (settings.line_numbers, settings.indent_guides);
            let editor = cx.new(|cx| EditorState::new(window, cx).language(language.clone()).line_number(numbers).folding(true).indent_guides(guides).soft_wrap(soft_wrap).searchable(false));
            let (gutter, ruler) = editor.update(cx, |e, cx| (e.create_gutter_decorations_collection(vec![], cx), e.create_overview_ruler_decorations_collection(vec![], cx)));
            (editor, gutter, ruler)
        };
        let subscriptions = vec![
            cx.subscribe_in(&editor, window, |this, _, event: &InputEditsEvent, window, cx| this.absorb(Some(event_ops(event)), window, cx)),
            // a composition ended, maybe with nothing changed: batches may wait for that. After the
            // component's edits event, which comes behind this and has each caret's own edit
            cx.observe_in(&editor, window, |this, _, window, cx| {
                if this.peek.is_some() {
                    cx.notify(); // it scrolled: the popover goes with its lines
                }
                let at = (this.cursor(cx), this.editor.read(cx).selections().len());
                if std::mem::replace(&mut this.at, at) != at {
                    cx.emit(EditorEvent::Moved);
                    cx.notify();
                }
                cx.defer_in(window, |this, window, cx| this.take_remote(window, cx))
            }),
            cx.subscribe_in(&doc, window, Self::on_sync),
            cx.observe_in(&doc, window, |this, _, window, cx| {
                this.follow_recoverable(window, cx);
                this.follow_indent(cx);
                cx.notify();
            }),
            cx.observe_global_in::<EditorSettings>(window, Self::follow_settings),
            cx.on_focus_in(&editor.focus_handle(cx), window, |this, _, cx| this.keyboard(true, cx)),
            cx.on_focus_out(&editor.focus_handle(cx), window, |this, _, _, cx| this.keyboard(false, cx)),
            cx.observe_global::<Theme>(|this, cx| {
                this.show_marks(cx);
                this.show_found(cx);
            }),
            cx.on_release(|this, cx| {
                let (view, save) = (this.view, this.save_after);
                this.doc.update(cx, |d, cx| {
                    d.not_shown_in(view, cx);
                    d.act(cx, |s| s.remove_view(view));
                    if save {
                        d.save(cx); // what was typed before the composition
                    }
                });
            }),
        ];
        let view = doc.update(cx, |d, cx| {
            let view = d.act(cx, |s| s.add_view());
            d.shown_in(view, editor.downgrade(), cx);
            view
        });
        let tools = cx.new(|cx| CodeTools::new(&editor, cx));
        let mut this = Self {
            doc,
            view,
            editor,
            tools,
            language,
            soft_wrap,
            show_toolbar: true,
            folder: None,
            symbols: Rc::new([]),
            travels: (false, false),
            at: ((1, 1), 1),
            indent: TabSize { tab_size: settings.tab_size, hard_tabs: settings.hard_tabs },
            indent_said: None,
            settings,
            readonly_why: None,
            shown: Rope::new(),
            pending_goto: None,
            goto_bar: None,
            finding: None,
            comparison: None,
            discards: false,
            save_after: false,
            note: None,
            git: None,
            base: None,
            marks: Vec::new(),
            counts: [0; 3],
            marked: Rope::new(),
            made: 0,
            peek: None,
            pressed: false,
            staging: false,
            gutter,
            ruler,
            marks_task: None,
            blames: Blames::Off,
            blame: None,
            blame_task: None,
            _subscriptions: subscriptions,
        };
        let text = this.doc.read(cx).sync().text().clone();
        this.replace_text(text, window, cx);
        this.ask_why(cx);
        this
    }

    pub fn document(&self) -> &Entity<Document> {
        &self.doc
    }

    /// gpui-component's own state: carets, selections, scroll, find.
    pub fn editor(&self) -> &Entity<EditorState> {
        &self.editor
    }

    /// What it has beyond the component: line commands, brackets, …
    pub fn tools(&self) -> &Entity<CodeTools> {
        &self.tools
    }

    /// How the file indents.
    pub fn indent(&self) -> TabSize {
        self.indent
    }

    pub fn readonly_why(&self) -> Option<&SharedString> {
        self.readonly_why.as_ref()
    }

    /// A Markdown file that has no preview beside it here.
    pub(crate) fn previews(&self) -> bool {
        self.show_toolbar && self.language == "markdown"
    }

    /// The core says that a file is read-only when it opens it, and why only when it refuses something:
    /// an undo it always refuses there, and changes nothing.
    fn ask_why(&mut self, cx: &mut Context<Self>) {
        if self.doc.read(cx).sync().readonly() && self.readonly_why.is_none() {
            self.undo(cx);
        }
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

    /// Without its toolbar: whoever shows it has [`Self::title`] and [`Self::bar_tools`] in one of its own.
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

    /// The place in the file's symbols of the innermost one the caret is in.
    pub fn symbol_here(&self) -> Option<usize> {
        let inner = *symbols::around(&self.symbols, self.at.0.0).last()?;
        self.symbols.iter().position(|one| std::ptr::eq(one, inner))
    }

    pub fn set_travels(&mut self, back: bool, forward: bool, cx: &mut Context<Self>) {
        if std::mem::replace(&mut self.travels, (back, forward)) != (back, forward) {
            cx.notify();
        }
    }

    pub fn marks(&self) -> &[GitMark] {
        &self.marks
    }

    /// Why the last command did nothing, as the row over the text says it.
    pub fn note(&self) -> Option<&SharedString> {
        self.note.as_ref()
    }

    // ---- between the component and the document ----

    /// Takes what the user did in the component to the document. The component's events come when
    /// the change that made them is over, so one may be of a text taken already: the texts decide.
    fn absorb(&mut self, ops: Option<Vec<Op>>, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.editor.read(cx).text().clone();
        if text == self.shown {
            return;
        }
        let exact = ops.filter(|ops| ops::shape(ops, self.shown.len()) && applied(&self.shown, ops) == text);
        let ops = exact.map_or_else(|| ops::changes(&self.shown, &text), |ops| ops::narrow(&self.shown, ops));
        self.shown = text;
        self.note = None;
        self.follow_parts(&ops);
        // a line typed or pasted ends as the file's lines do
        let eol = self.doc.read(cx).sync().eol().to_owned();
        let fixes = eol_fixes(&ops, &eol);
        let ops = if fixes.is_empty() { ops } else { ops::compose(&ops, &fixes) };
        let view = self.view;
        let now = cx.background_executor().now();
        if self.doc.update(cx, |d, cx| d.act(cx, |s| s.local_edit(view, ops, now))) {
            self.apply(&fixes, false, window, cx);
        } else {
            self.doc.update(cx, |d, _| d.take_remote(view));
            let text = self.doc.read(cx).sync().text().clone();
            self.apply(&ops::diff(&self.shown, &text), false, window, cx);
        }
        self.changed(cx);
    }

    /// Takes the document's batches into the component; not while an input method composes in it.
    fn take_remote(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let view = self.view;
        let editor = self.editor.read(cx);
        // The caret blinks and the text scrolls here too. What is typed comes by its own event, but of a
        // composition that is given up none does: it has taken out what was selected, and so the text is shorter.
        let idle = !self.save_after && editor.text().len() == self.shown.len() && !self.doc.read(cx).sync().has_remote(view);
        if editor.is_composing() || idle {
            return;
        }
        self.absorb(None, window, cx);
        let batches = self.doc.update(cx, |d, _| d.take_remote(view));
        if !batches.is_empty() {
            for batch in batches {
                self.apply(&batch.ops, batch.own, window, cx);
            }
            self.changed(cx);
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
        self.follow_parts(ops);
    }

    /// A text with nothing to keep of the one before: the first of a document.
    fn replace_text(&mut self, text: Rope, window: &mut Window, cx: &mut Context<Self>) {
        let whole = text.to_string();
        self.indent_said = indent_of(&whole);
        self.editor.update(cx, |e, cx| e.set_value(whole, window, cx));
        self.shown = text;
        self.follow_indent(cx);
        self.changed(cx);
    }

    /// How the file indents: as its `.editorconfig` says, else as its text does, else as the settings say.
    fn follow_indent(&mut self, cx: &mut Context<Self>) {
        let rules = self.doc.read(cx).rules().copied().unwrap_or_default();
        let hard_tabs = rules.hard_tabs.unwrap_or(self.settings.indent(self.indent_said).hard_tabs);
        let said = self.indent_said.filter(|said| said.hard_tabs == hard_tabs);
        let tab_size = rules.tab_size.unwrap_or(self.settings.indent(said).tab_size);
        let set = self.editor.read(cx).indent_tab_size();
        self.indent = TabSize { tab_size, hard_tabs };
        if (set.tab_size, set.hard_tabs) != (tab_size, hard_tabs) {
            self.editor.update(cx, |e, cx| e.set_tab_size(self.indent, cx));
        }
    }

    /// The user changed how editors are. Wrapping that was turned over here alone stays, unless that is what changed.
    fn follow_settings(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let was = std::mem::replace(&mut self.settings, EditorSettings::of(cx).clone());
        let (wrap, numbers, guides) = (self.settings.wraps(&self.language), self.settings.line_numbers, self.settings.indent_guides);
        if wrap != was.wraps(&self.language) {
            self.set_soft_wrap(wrap, window, cx);
        }
        self.editor.update(cx, |e, cx| {
            e.set_line_number(numbers, window, cx);
            e.set_indent_guides(guides, window, cx);
        });
        self.follow_indent(cx);
        cx.notify();
    }

    fn keyboard(&mut self, here: bool, cx: &mut Context<Self>) {
        let view = self.view;
        self.doc.update(cx, |d, cx| d.keyboard_at(view, here, cx));
    }

    /// The text is another: what is worked out from it is again.
    fn changed(&mut self, cx: &mut Context<Self>) {
        self.marks_later(cx);
        self.blame_later(cx);
        if let Some(finding) = &mut self.finding {
            let after = finding.after.take();
            let near = after.or(finding.bar.read(cx).current_match().map(|m| m.start)).unwrap_or(0);
            self.look(near, after.is_some(), cx);
        }
    }

    fn on_sync(&mut self, _: &Entity<Document>, event: &SyncEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            SyncEvent::Remote => self.take_remote(window, cx),
            SyncEvent::Opened => {
                self.take_remote(window, cx);
                self.ask_why(cx);
            }
            SyncEvent::Failed(why) => match why.strip_prefix("read-only: ") {
                Some(why) => self.readonly_why = Some(why.to_owned().into()),
                None => self.note = Some(why.clone().into()),
            },
            SyncEvent::Saved => self.note = None,
            SyncEvent::Untidied | SyncEvent::OpOver { .. } | SyncEvent::Conflict | SyncEvent::Compared { .. } | SyncEvent::Refused(_) | SyncEvent::Closed => {}
        }
        cx.notify();
    }

    // ---- commands ----

    /// What a key, a menu, the toolbar or the palette asks of the editor.
    pub fn run(&mut self, command: CodeCommand, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(diff) = self.comparison().filter(|_| command != CodeCommand::Save) {
            // (it is what is seen: nothing is done to the text behind it)
            return diff.update(cx, |diff, cx| match command {
                CodeCommand::Find | CodeCommand::Replace => diff.find(window, cx),
                CodeCommand::FindNext | CodeCommand::FindPrevious => diff.find_step(command == CodeCommand::FindPrevious, window, cx),
                CodeCommand::NextChange => diff.next_hunk(cx),
                CodeCommand::PreviousChange => diff.previous_hunk(cx),
                _ => {}
            });
        }
        match command {
            CodeCommand::Save => {
                self.save(window, cx);
            }
            CodeCommand::GoToLine => self.open_goto_bar(window, cx),
            CodeCommand::Find => self.find(false, window, cx),
            CodeCommand::Replace => self.find(true, window, cx),
            CodeCommand::FindNext | CodeCommand::FindPrevious => self.find_step(command == CodeCommand::FindPrevious, window, cx),
            CodeCommand::ToggleWrap => self.set_soft_wrap(!self.soft_wrap, window, cx),
            CodeCommand::NextChange | CodeCommand::PreviousChange => self.step_change(command == CodeCommand::PreviousChange, cx),
            CodeCommand::RevertChange => self.revert_change(window, cx),
            CodeCommand::StageChange => self.stage_change(cx),
            _ => {
                self.with_tools(window, cx, |tools, window, cx| tools.run(command, window, cx));
            }
        }
    }

    /// Lets the tools change the text: whatever they do to it is one undo step.
    fn with_tools(&mut self, window: &mut Window, cx: &mut Context<Self>, act: impl FnOnce(&mut CodeTools, &mut Window, &mut Context<CodeTools>) -> bool) -> bool {
        self.absorb(None, window, cx);
        let (did, made) = self.tools.update(cx, |tools, cx| (act(tools, window, cx), tools.take_made()));
        if let Some(change) = made {
            self.doc.update(cx, |d, cx| d.act(cx, |s| s.end_burst()));
            self.absorb(Some(change.edits.into_iter().map(|e| Op::new(e.range.start, e.range.len(), e.text)).collect()), window, cx);
            self.doc.update(cx, |d, cx| d.act(cx, |s| s.end_burst()));
        }
        did
    }

    /// While an input method composes, its text is not the user's yet: the save waits for the end.
    /// Its number, when it is asked for now ([`DocSync::save_op`](crate::doc_sync::DocSync::save_op)).
    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) -> Option<u64> {
        if self.editor.read(cx).is_composing() {
            self.save_after = true;
            return None;
        }
        self.absorb(None, window, cx);
        self.doc.update(cx, |d, cx| d.save(cx))
    }

    /// What is typed and not in the document yet, is; not while an input method composes.
    pub fn absorb_typed(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.editor.read(cx).is_composing() {
            self.absorb(None, window, cx);
        }
    }

    pub fn undo(&mut self, cx: &mut Context<Self>) {
        self.doc.update(cx, |d, cx| d.act(cx, |s| s.undo()));
    }

    pub fn redo(&mut self, cx: &mut Context<Self>) {
        self.doc.update(cx, |d, cx| d.act(cx, |s| s.redo()));
    }

    // ---- find ----

    /// Opens find, or goes back to it; `replaces`: with the field for what takes the matches' place.
    pub fn find(&mut self, replaces: bool, window: &mut Window, cx: &mut Context<Self>) {
        let selections = self.editor.read(cx).selections();
        let main = selections[0].0.clone();
        let selected = if main.len() < 1000 { self.shown.slice(main).to_string() } else { String::new() };
        let edits = !self.doc.read(cx).sync().readonly();
        let fresh = self.finding.is_none();
        let finding = self.finding.get_or_insert_with(|| {
            let bar = cx.new(|cx| FindBar::new(window, cx));
            let _events = cx.subscribe_in(&bar, window, Self::on_find);
            let marks = self.editor.update(cx, |e, cx| e.create_range_decorations_collection(vec![], cx));
            Finding { bar, marks, selected: Vec::new(), within: Vec::new(), after: None, _events }
        });
        if fresh {
            finding.selected = selections.into_iter().map(|(r, _)| r).filter(|r| !r.is_empty()).collect();
        }
        let looks_within = !finding.within.is_empty();
        finding.bar.update(cx, |bar, cx| {
            if fresh || replaces {
                bar.set_replaces(edits, replaces && edits, cx);
            }
            bar.set_within(Some(looks_within), cx);
            bar.show(&selected, window, cx);
        });
        cx.notify();
    }

    pub fn finding(&self) -> Option<&Entity<FindBar>> {
        self.finding.as_ref().map(|f| &f.bar)
    }

    /// To the next match, or the one before; what was last looked for is gone when find closed, so then it opens.
    pub fn find_step(&mut self, back: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(finding) = &self.finding else { return self.find(false, window, cx) };
        let from = self.editor.read(cx).selections()[0].0.clone();
        finding.bar.update(cx, |bar, cx| bar.step(back, from, cx));
    }

    fn close_find(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(finding) = self.finding.take() {
            finding.marks.dispose(cx);
            self.editor.update(cx, |e, cx| e.focus(window, cx));
            cx.notify();
        }
    }

    fn look(&mut self, near: usize, goes: bool, cx: &mut Context<Self>) {
        let Some(finding) = &self.finding else { return };
        let (text, within) = (self.shown.clone(), finding.within.clone());
        finding.bar.update(cx, |bar, cx| bar.look(move || text.to_string(), within, near, goes, cx));
    }

    /// The parts that are looked in, and what was selected, go with the text.
    fn follow_parts(&mut self, ops: &[Op]) {
        if let Some(finding) = &mut self.finding {
            for part in finding.within.iter_mut().chain(&mut finding.selected) {
                *part = ops::map_pos(part.start, ops, false, false)..ops::map_pos(part.end, ops, false, true);
            }
        }
    }

    fn show_found(&mut self, cx: &mut Context<Self>) {
        let Some(finding) = &self.finding else { return };
        let part = cx.kit().palette().bg.subtle.hsla();
        let ((edge, _), (ground, _)) = (FindBar::colors(true, cx), FindBar::colors(false, cx));
        let mark = |range: Range<usize>, style, color| RangeDecoration::new(range).with_style(style).with_color(color);
        let parts = finding.within.iter().map(|part_of| mark(part_of.clone(), RangeDecorationStyle::Fill, part));
        // (the current one is selected too: a fill of its own under that would be too dark to read on)
        let found = finding.bar.read(cx).marks().map(|(range, current)| match current {
            true => mark(range, RangeDecorationStyle::Frame, edge),
            false => mark(range, RangeDecorationStyle::Fill, ground),
        });
        finding.marks.set(parts.chain(found).collect(), cx);
    }

    fn on_find(&mut self, bar: &Entity<FindBar>, event: &FindEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            FindEvent::Asked => {
                let near = self.editor.read(cx).selections()[0].0.start;
                self.look(near, true, cx);
            }
            FindEvent::Found { goes } => {
                self.show_found(cx);
                if let Some(found) = bar.read(cx).current_match().filter(|_| *goes) {
                    self.editor.update(cx, |e, cx| {
                        let place = e.text().offset_to_position(found.start);
                        e.unfold_at(place, cx);
                        e.set_selected_range(found, cx);
                        cx.notify();
                    });
                }
            }
            FindEvent::Step { back } => self.find_step(*back, window, cx),
            FindEvent::Replace { all } => self.replace_found(*all, window, cx),
            FindEvent::Within(on) => {
                let found = bar.read(cx).current_match();
                let now: Vec<_> = self.editor.read(cx).selections().into_iter().map(|(r, _)| r).filter(|r| !r.is_empty() && Some(r) != found.as_ref()).collect();
                let Some(finding) = &mut self.finding else { return };
                if !now.is_empty() {
                    finding.selected = now;
                }
                finding.within = if *on { finding.selected.clone() } else { Vec::new() };
                let near = finding.within.first().map_or(0, |part| part.start);
                bar.update(cx, |bar, cx| bar.set_within(Some(!finding.within.is_empty()), cx));
                self.look(near, true, cx);
            }
            FindEvent::Closed => self.close_find(window, cx),
        }
    }

    /// Puts the replacement in the place of the current match, or of all of them, as one step.
    fn replace_found(&mut self, all: bool, window: &mut Window, cx: &mut Context<Self>) {
        self.absorb(None, window, cx);
        let Some(finding) = &self.finding else { return };
        let (query, with, current) = finding.bar.read_with(cx, |bar, cx| (bar.query(cx), bar.replacement(cx), bar.current_match()));
        let only = if all { None } else { Some(current) };
        if only == Some(None) {
            return;
        }
        let made = find::replacements(&self.shown.to_string(), &query, &with, &finding.within, only.flatten().as_ref());
        let edits: Vec<Edit> = made.into_iter().map(|(range, text)| Edit::new(range, text)).collect();
        let Some(first) = edits.first() else { return };
        let caret = first.range.start + if all { 0 } else { first.text.len() };
        if let Some(finding) = &mut self.finding {
            finding.after = Some(caret);
        }
        self.with_tools(window, cx, |tools, window, cx| tools.change(Change { edits, selections: vec![(caret..caret, false)] }, window, cx));
        if let Some(finding) = &mut self.finding {
            finding.after = None; // (nothing was changed)
        }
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
            let Some((_, _, invalid)) = &mut this.goto_bar else { return };
            match event {
                InputEvent::PressEnter { .. } => {
                    let Some((line, column)) = parse_place(&input.read(cx).value()) else {
                        *invalid = true;
                        cx.notify();
                        return;
                    };
                    this.go_to(line, column, cx);
                    this.close_goto_bar(window, cx);
                }
                InputEvent::Change if *invalid => {
                    *invalid = false;
                    cx.notify();
                }
                _ => {}
            }
        });
        self.goto_bar = Some((input, entered, false));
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
        let inside = if caret { symbols::around(&self.symbols, self.at.0.0) } else { Vec::new() };
        let inside = inside
            .into_iter()
            .enumerate()
            .flat_map(|(i, one)| [next().into_any_element(), crumb(2 + i, one.name.clone().into(), "Go to a symbol of the file", "goto_symbol").min_w_0().truncate().into_any_element()]);
        let folder = (!folder.is_empty()).then(|| {
            let mut folder = crumb(0, folder, "Show the project's files", "show_files").min_w_0().truncate();
            // (so much more that the rest loses no part of a pixel, which would cut it)
            folder.style().flex_shrink = Some(100_000.);
            folder
        });
        h_flex()
            .flex_1()
            .min_w_32() // kit-lint-allow: no-raw-size (room for a few letters of the name, however many tools there are)
            .overflow_hidden()
            .gap_1()
            .text_color(muted)
            .child(arrow("editor-back", IconName::ArrowLeft, "Go back (⌃−)", "go_back", self.travels.0))
            .child(arrow("editor-forward", IconName::ArrowRight, "Go forward (⌃⇧−)", "go_forward", self.travels.1))
            // (the folder gives way first, then the name is cut short)
            .when_some(folder, |title, folder| title.child(folder).child(next()))
            .child(crumb(1, name.to_owned().into(), "Open another file", "open_file").min_w_0().truncate().text_color(ink))
            .when(dirty, |title| title.child(div().id("unsaved").flex_none().text_color(cx.theme().warning).role(gpui_kit::Role::Image).aria_label("Unsaved changes").child("●")))
            .children(inside)
    }

    // ---- the text the core kept ----

    /// What that text changes in the file, while it is in the text's place.
    pub fn comparison(&self) -> Option<&Entity<DiffView>> {
        self.comparison.as_ref().map(|(_, diff)| diff)
    }

    fn follow_recoverable(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let doc = self.doc.read(cx);
        let (row, comparison) = (doc.recoverable().is_some(), doc.comparison().cloned());
        self.discards &= row;
        if self.comparison.as_ref().map(|(of, _)| of) == comparison.as_ref() {
            return;
        }
        let path = doc.sync().path().to_owned();
        let focused = self.focus_handle(cx).contains_focused(window, cx) || self.finding.as_ref().is_some_and(|f| f.bar.read(cx).is_typing(window, cx));
        self.comparison = comparison.map(|comparison| {
            let diff = cx.new(|cx| {
                let mut diff = DiffView::new("", cx);
                match (&*comparison.patch, comparison.whole) {
                    ("", true) => diff.set_message(&path, "The kept text is the same as the file.", cx),
                    ("", false) => diff.set_message(&path, "No difference in the first 4 MB. What comes after them was not compared: Restore shows all of the kept text.", cx),
                    (patch, _) => diff.set_patch_for_path(&path, patch, cx),
                }
                diff
            });
            (comparison, diff)
        });
        if focused {
            window.focus(&self.focus_handle(cx), cx);
        }
    }

    /// Unsaved text from before the core stopped, and what can be done with it.
    fn recoverable_bar(&self, cx: &mut Context<Self>) -> Option<impl IntoElement + use<>> {
        let doc = self.doc.read(cx);
        let row = doc.recoverable()?;
        let (dirty, compares) = (doc.sync().dirty(), self.comparison.is_some());
        let text = match &self.comparison {
            Some((comparison, _)) if !comparison.whole => "Only the first 4 MB are compared: there may be more changes after them.".to_owned(),
            _ => format!("Deckhand kept unsaved text of this file, {}.{}", ago(row.created), if row.diverged { " The file has changed since." } else { "" }),
        };
        let button = |id: &'static str, label: &'static str| KitButton::new(id).ghost().size(ControlSize::Sm).label(label);
        let asks = |what: Recover| {
            let doc = self.doc.clone();
            move |_: &ClickEvent, _: &mut Window, cx: &mut App| doc.update(cx, |_, cx| cx.emit(what))
        };
        let compare = if compares {
            button("recover-back", "Back to the file").on_click(cx.listener(|this, _, _, cx| this.doc.update(cx, |d, cx| d.set_comparison(None, cx))))
        } else {
            button("recover-compare", "Compare").on_click(asks(Recover::Compare))
        };
        // it cannot be undone: twice
        let discard = if self.discards {
            button("recover-discard-now", "Discard for good").danger().on_click(asks(Recover::Discard))
        } else {
            button("recover-discard", "Discard").on_click(cx.listener(|this, _, _, cx| {
                this.discards = true;
                cx.notify();
            }))
        };
        let restore = button("recover-restore", "Restore").primary().disabled(dirty).tooltip(if dirty { "Save or undo your own changes first" } else { "Put it in the editor, unsaved" });
        let restore = restore.on_click(asks(Recover::Restore));
        Some(bar(cx).bg(cx.theme().muted).child(div().flex_1().min_w_0().truncate().child(text)).child(compare).child(discard).child(restore))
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
                .child(div().flex_1().min_w_0().truncate().child(deckhand_kit::read(text)))
                .when(conflict, |bar| bar.child(ask("compare", "Compare", |s| s.compare("disk"))).child(ask("reload", "Reload", |s| s.reload())).child(ask("keep", "Keep Mine", |s| s.keep_mine()))),
        )
    }
}

impl EventEmitter<EditorEvent> for CodeEditorView {}

impl Focusable for CodeEditorView {
    fn focus_handle(&self, cx: &App) -> FocusHandle {
        match self.comparison() {
            Some(diff) => diff.focus_handle(cx),
            None => self.editor.read(cx).focus_handle(cx),
        }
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
        let root = v_flex()
            .size_full()
            .bg(cx.theme().background)
            .key_context(&*format!("{CODE_CONTEXT} {FILE_CONTEXT}"))
            .capture_any_mouse_up(cx.listener(|this, _, _, _| this.pressed = false))
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, _, _, _| this.pressed = false))
            .capture_key_up(cx.listener(|this, _, _, _| this.pressed = false));
        if let Some(why) = refused {
            return root.items_center().justify_center().p_4().text_color(cx.theme().muted_foreground).child(why);
        }
        let view = cx.weak_entity();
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
            if this.comparison.is_some() {
                // (its own)
            } else if this.goto_bar.is_some() {
                cx.stop_propagation();
                this.close_goto_bar(window, cx);
            } else if this.close_peek(cx) {
                cx.stop_propagation();
            } else if this.finding.is_some() && this.editor.read(cx).selections().len() == 1 {
                cx.stop_propagation();
                this.close_find(window, cx);
            }
        }))
        .on_action(cx.listener(|this, RunCode(command): &RunCode, window, cx| this.run(*command, window, cx)))
        .when(self.show_toolbar, |root| root.child(bar(cx).child(self.title(true, cx)).child(self.bar_tools(cx))))
        .children(self.banner(cx))
        .children(self.recoverable_bar(cx))
        .map(|root| match &self.comparison {
            Some((_, diff)) => root.child(div().flex_1().min_h_0().w_full().child(diff.clone())),
            None => root
                .children(self.finding.as_ref().map(|f| f.bar.clone()))
                .when_some(self.goto_bar.as_ref(), |root, (input, _, invalid)| {
                    let field = Input::new(input).size(ControlSize::Sm).accessibility_label("Go to line or line:column").invalid(*invalid);
                    root.child(
                        bar(cx)
                            .child(div().min_w_0().w(px(280.)).child(field))
                            .when(*invalid, |row| row.child(div().text_color(cx.kit().palette().status.danger.hsla()).child("Enter a line like 12 or 12:5"))),
                    )
                })
                .child(
                    div()
                        .flex_1()
                        .min_h_0()
                        .w_full()
                        .key_context(TEXT_CONTEXT)
                        .capture_any_mouse_down(cx.listener(Self::press_mark))
                        .capture_key_down(cx.listener(|this, event: &KeyDownEvent, window, cx| {
                            if this.with_tools(window, cx, |tools, window, cx| tools.surround(&event.keystroke, window, cx)) {
                                cx.stop_propagation();
                            }
                        }))
                        // (reversed: what is beside the text is laid out by the text of this same draw)
                        .flex()
                        .flex_row_reverse()
                        .child(
                            div()
                                .relative()
                                .flex_1()
                                .min_w_0()
                                .h_full()
                                .overflow_hidden()
                                .child(Editor::new(&self.editor).h(relative(1.)).bordered(false).rounded_none().readonly(readonly).gutter_style(gutter).context_menu(move |menu, _, cx| {
                                    match view.upgrade() {
                                        Some(view) => view.read(cx).context_menu(menu, cx),
                                        None => menu,
                                    }
                                }))
                                .children(self.blame_line(cx)),
                        )
                        .children(self.blame_column(cx))
                        .children(self.popover(window, cx)),
                ),
        })
    }
}

/// A row over a file's text: its toolbar, what is wrong with it, a field.
pub(crate) fn bar(cx: &App) -> Div {
    h_flex().flex_none().w_full().overflow_hidden().px_3().py_1().gap_2().text_sm().border_b_1().border_color(cx.theme().border)
}

/// Whether the file at `path` can be read as a page, too.
pub fn is_markdown(path: &str) -> bool {
    languages::language_of(path) == "markdown"
}

/// "3 hours ago", of a time in Unix seconds.
fn ago(at: i64) -> String {
    let now = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs() as i64);
    let (n, unit) = match (now - at).max(0) {
        ..60 => return "just now".into(),
        s @ ..3600 => (s / 60, "minute"),
        s @ ..86400 => (s / 3600, "hour"),
        s @ ..5_184_000 => (s / 86400, "day"),
        s @ ..31_536_000 => (s / 2_592_000, "month"),
        s => (s / 31_536_000, "year"),
    };
    format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" })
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

/// "12" or "12:5".
fn parse_place(text: &str) -> Option<(usize, usize)> {
    let (line, column) = text.trim().split_once(':').unwrap_or((text.trim(), "1"));
    let line = line.trim().parse().ok()?;
    let column = match column.trim() {
        "" => 1,
        n => n.parse().ok()?,
    };
    (line > 0 && column > 0).then_some((line, column))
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
    fn places_and_indents() {
        assert_eq!(parse_place(" 12:5 "), Some((12, 5)));
        assert_eq!(parse_place("12:"), Some((12, 1)));
        assert_eq!(parse_place("x"), None);
        assert!(indent_of("a\n\tb").is_some_and(|tab| tab.hard_tabs));
        assert_eq!(indent_of("a\n    b\n  c\n").map(|tab| tab.tab_size), Some(2));
        assert!(indent_of("a\nb").is_none());
    }
}
