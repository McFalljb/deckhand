//! What a code editor does beyond the component's own: line commands, comments, pairs, brackets, and a
//! selection that grows by the language. The file editor (`deckhand-editor`) and the kit's
//! [`CodeEditor`](crate::CodeEditor) are both this over an [`EditorState`].
//!
//! [`COMMANDS`] has every command once: its action (`ACTIONS` has the words), and its keys. The window's
//! menus bind their shortcuts to no context, which the keymap puts before any binding of a context; so
//! the rule is one for all of them: with the caret in an editor, an editor's key is the editor's, and
//! it is taken before the keymap is asked. Everywhere else it is what the menus say.

pub mod edits;
pub mod language;
pub mod syntax;

use gpui_kit::{
    Action, App, Context, Entity, Focusable as _, Global, KeyBinding, Keystroke, Task, Window,
    base::input::{AddCursorAbove, AddCursorBelow},
    component::input::{EditorState, Indent, InputEditsEvent, Outdent, RangeDecoration, RangeDecorationCollection, RangeDecorationStyle, Rope, RopeExt as _, SelectToEnd, SelectToStart},
    prelude::*,
};
use tree_sitter::Tree;

use crate::theme::KitThemeExt as _;
use edits::{Change, Selections};

/// The key context of an editor's text. (Its bars are around it: their fields have keys of their own.)
pub const TEXT_CONTEXT: &str = "DeckhandCodeText";
/// The key context of an editor with its bars.
pub const CODE_CONTEXT: &str = "DeckhandCode";
/// Beside [`CODE_CONTEXT`] in the editor of a file, which has what only a file has.
pub const FILE_CONTEXT: &str = "DeckhandEditor";
/// The component's own search field, which is in its editor.
const SEARCH_CONTEXT: &str = "SearchPanel";

/// Carets that "Select all occurrences" makes at most.
const OCCURRENCES_MAX: usize = 10_000;
/// A change of more edits than this goes into the component as one.
const EDITS_MAX: usize = 32;

#[derive(Clone, Copy, PartialEq, Eq, Hash, Debug)]
pub enum CodeCommand {
    Save,
    GoToLine,
    Find,
    Replace,
    FindNext,
    FindPrevious,
    ToggleWrap,
    /// The changes since HEAD: only a file has them.
    NextChange,
    PreviousChange,
    RevertChange,
    StageChange,
    ToggleWhitespace,
    SelectNextOccurrence,
    SelectAllOccurrences,
    AddCursorAbove,
    AddCursorBelow,
    ExpandSelection,
    ShrinkSelection,
    SelectToStart,
    SelectToEnd,
    GoToBracket,
    ToggleComment,
    ToggleBlockComment,
    MoveLineUp,
    MoveLineDown,
    DuplicateLineUp,
    DuplicateLineDown,
    DeleteLine,
    JoinLines,
    Indent,
    Outdent,
    Fold,
    Unfold,
    FoldAll,
    UnfoldAll,
}

/// Where a command's keys are the editor's.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Place {
    /// With the caret in the text.
    Text,
    /// In the fields of its bars too.
    Bars,
    /// The same, in the editor of a file.
    File,
}

pub struct CommandRow {
    pub command: CodeCommand,
    /// Its id in `ACTIONS`, but for the two that only grow the selection.
    pub id: &'static str,
    /// The first is the one shown.
    pub keys: &'static [&'static str],
    pub place: Place,
}

/// Every command. The keys are VS Code's on a Mac, but for the block comment's: ⇧⌥A types a letter.
pub const COMMANDS: &[CommandRow] = {
    use CodeCommand as C;
    use Place::{Bars, File, Text};
    const fn row(command: C, id: &'static str, keys: &'static [&'static str], place: Place) -> CommandRow {
        CommandRow { command, id, keys, place }
    }
    &[
        row(C::Save, "save_file", &["cmd-s"], File),
        row(C::GoToLine, "goto_line", &["cmd-l", "ctrl-g"], File),
        row(C::Find, "find_in_file", &["cmd-f"], Bars),
        row(C::Replace, "find_replace", &["alt-cmd-f"], Bars),
        row(C::FindNext, "find_next", &["cmd-g"], Bars),
        row(C::FindPrevious, "find_prev", &["shift-cmd-g"], Bars),
        row(C::ToggleWrap, "toggle_wrap", &["alt-z"], Bars),
        row(C::NextChange, "next_change", &["alt-f5", "f7"], File),
        row(C::PreviousChange, "prev_change", &["alt-shift-f5", "shift-f7"], File),
        row(C::RevertChange, "revert_change", &[], File),
        row(C::StageChange, "stage_change", &[], File),
        row(C::ToggleWhitespace, "toggle_whitespace", &[], Text),
        row(C::SelectNextOccurrence, "select_next_occurrence", &["cmd-d"], Text),
        row(C::SelectAllOccurrences, "select_all_occurrences", &["shift-cmd-l"], Text),
        row(C::AddCursorAbove, "add_cursor_above", &["alt-cmd-up"], Text),
        row(C::AddCursorBelow, "add_cursor_below", &["alt-cmd-down"], Text),
        row(C::ExpandSelection, "expand_selection", &["ctrl-shift-cmd-right"], Text),
        row(C::ShrinkSelection, "shrink_selection", &["ctrl-shift-cmd-left"], Text),
        row(C::SelectToStart, "select_to_start", &["shift-cmd-up"], Text),
        row(C::SelectToEnd, "select_to_end", &["shift-cmd-down"], Text),
        // (as macOS reports it, the second)
        row(C::GoToBracket, "goto_bracket", &["shift-cmd-\\", "cmd-|"], Text),
        row(C::ToggleComment, "toggle_comment", &["cmd-/"], Text),
        row(C::ToggleBlockComment, "toggle_block_comment", &["alt-cmd-/"], Text),
        row(C::MoveLineUp, "move_line_up", &["alt-up"], Text),
        row(C::MoveLineDown, "move_line_down", &["alt-down"], Text),
        row(C::DuplicateLineUp, "duplicate_line_up", &["alt-shift-up"], Text),
        row(C::DuplicateLineDown, "duplicate_line_down", &["alt-shift-down"], Text),
        row(C::DeleteLine, "delete_line", &["shift-cmd-k"], Text),
        row(C::JoinLines, "join_lines", &["ctrl-j"], Text),
        row(C::Indent, "indent_lines", &["cmd-]"], Text),
        row(C::Outdent, "outdent_lines", &["cmd-["], Text),
        row(C::Fold, "fold", &["alt-cmd-["], Text),
        row(C::Unfold, "unfold", &["alt-cmd-]"], Text),
        row(C::FoldAll, "fold_all", &[], Text),
        row(C::UnfoldAll, "unfold_all", &[], Text),
    ]
};

impl CodeCommand {
    pub fn row(self) -> &'static CommandRow {
        COMMANDS.iter().find(|row| row.command == self).expect("every command has a row")
    }

    /// The command of an action.
    pub fn of(id: &str) -> Option<Self> {
        COMMANDS.iter().find(|row| row.id == id).map(|row| row.command)
    }

    /// The key it has in an editor, in keystroke syntax.
    pub fn key(self) -> Option<&'static str> {
        self.row().keys.first().copied()
    }

    /// Whether it changes the text.
    pub fn edits(self) -> bool {
        use CodeCommand as C;
        matches!(
            self,
            C::Save
                | C::Replace
                | C::RevertChange
                | C::ToggleComment
                | C::ToggleBlockComment
                | C::MoveLineUp
                | C::MoveLineDown
                | C::DuplicateLineUp
                | C::DuplicateLineDown
                | C::DeleteLine
                | C::JoinLines
                | C::Indent
                | C::Outdent
        )
    }
}

/// Has the editor with the keyboard do `0`.
#[derive(Clone, PartialEq, Debug, Action)]
#[action(namespace = deckhand, no_json, no_register)]
pub struct RunCode(pub CodeCommand);

struct Keys(Vec<(KeyBinding, &'static CommandRow)>);

impl Global for Keys {}

/// The command `stroke` is, with the caret in a place of these key contexts.
fn command_at(stroke: &Keystroke, contexts: &[gpui_kit::KeyContext], cx: &App) -> Option<CodeCommand> {
    let within = |name: &str| contexts.iter().any(|context| context.contains(name));
    if !within(CODE_CONTEXT) {
        return None;
    }
    let here = |place: Place| match place {
        Place::Text => within(TEXT_CONTEXT) && !within(SEARCH_CONTEXT),
        Place::Bars => true,
        Place::File => within(FILE_CONTEXT),
    };
    let keys = &cx.global::<Keys>().0;
    keys.iter().find(|(key, row)| here(row.place) && key.match_keystrokes(std::slice::from_ref(stroke)) == Some(false)).map(|(_, row)| row.command)
}

pub(crate) fn init(cx: &mut App) {
    language::init(cx);
    let binding = |key: &str, command: CodeCommand| {
        let native = if cfg!(target_os = "macos") { key.to_owned() } else { key.replace("cmd-", "ctrl-") };
        KeyBinding::load(&native, Box::new(RunCode(command)), None, false, None, cx).expect("a fixed key")
    };
    let mut keys = Vec::new();
    for row in COMMANDS {
        keys.extend(row.keys.iter().map(|key| (binding(key, row.command), row)));
    }
    cx.set_global(Keys(keys));
    cx.intercept_keystrokes(|event, window, cx| {
        // (the path to a prompt of the window's may lead through what is under it)
        if window.has_active_prompt() || crate::shells::key_held(cx) {
            return;
        }
        if let Some(command) = command_at(&event.keystroke, &event.context_stack, cx) {
            // (now: what is typed next is typed after it)
            if let Some(focused) = window.focused(cx) {
                focused.dispatch_action(&RunCode(command), window, cx);
                cx.stop_propagation();
            }
        }
    })
    .detach();
}

/// The commands of one editor: what they need to know from one press to the next.
pub struct CodeTools {
    state: Entity<EditorState>,
    whitespace: bool,
    /// The brackets at the caret.
    brackets: RangeDecorationCollection,
    marked: Vec<usize>,
    /// The text and the bracket at its caret that they are of.
    seen: Option<(Rope, Option<usize>)>,
    /// The last tree made, and the text it is of; None: the language has no grammar.
    tree: Option<(Rope, Option<Tree>)>,
    parsing: Option<Task<()>>,
    /// Commands that wait for the tree, in order.
    waiting: Vec<CodeCommand>,
    /// The selections before each growth, and what the last one made: gone back through while it stands.
    grown: Vec<Selections>,
    grown_to: Option<(Rope, Selections)>,
    /// The last change of a command, until it is taken.
    made: Option<Change>,
}

impl CodeTools {
    pub fn new(state: &Entity<EditorState>, cx: &mut Context<Self>) -> Self {
        let brackets = state.update(cx, |state, cx| state.create_range_decorations_collection(vec![], cx));
        cx.observe(state, |this, _, cx| this.follow_caret(cx)).detach();
        cx.subscribe(state, |this, _, _: &InputEditsEvent, cx| {
            this.seen = None;
            this.follow_caret(cx);
        })
        .detach();
        Self { state: state.clone(), whitespace: false, brackets, marked: Vec::new(), seen: None, tree: None, parsing: None, waiting: Vec::new(), grown: Vec::new(), grown_to: None, made: None }
    }

    pub fn shows_whitespace(&self) -> bool {
        self.whitespace
    }

    /// Where the two brackets are that are marked, the caret's first; none when it is at none.
    pub fn marked_brackets(&self) -> &[usize] {
        &self.marked
    }

    /// The grammar changed: what was made with the one before is of no use.
    pub fn language_changed(&mut self, cx: &mut Context<Self>) {
        (self.tree, self.seen, self.parsing) = (None, None, None);
        self.follow_caret(cx);
    }

    /// Does `command`. False: it is not of the text alone (Save, Find, …), or cannot be done now.
    pub fn run(&mut self, command: CodeCommand, window: &mut Window, cx: &mut Context<Self>) -> bool {
        use CodeCommand as C;
        let state = self.state.read(cx);
        if state.is_composing() || command.edits() && !state.is_editable() {
            return false;
        }
        let component = |action: &dyn Action, window: &mut Window, cx: &mut Context<Self>| {
            self.state.focus_handle(cx).dispatch_action(action, window, cx);
        };
        match command {
            C::Save | C::GoToLine | C::Find | C::Replace | C::FindNext | C::FindPrevious | C::ToggleWrap | C::NextChange | C::PreviousChange | C::RevertChange | C::StageChange => {
                return false;
            }
            C::AddCursorAbove => component(&AddCursorAbove, window, cx),
            C::AddCursorBelow => component(&AddCursorBelow, window, cx),
            C::SelectToStart => component(&SelectToStart, window, cx),
            C::SelectToEnd => component(&SelectToEnd, window, cx),
            C::Indent => component(&Indent, window, cx),
            C::Outdent => component(&Outdent, window, cx),
            C::ToggleWhitespace => {
                self.whitespace = !self.whitespace;
                let on = self.whitespace;
                self.state.update(cx, |state, cx| state.set_show_whitespaces(on, window, cx));
                cx.notify();
            }
            C::SelectNextOccurrence => self.state.update(cx, select_next_occurrence),
            C::SelectAllOccurrences => self.state.update(cx, select_all_occurrences),
            C::Fold | C::Unfold => self.state.update(cx, |state, cx| {
                let row = state.cursor_position().line as usize;
                fold(state, row, command == C::Fold, cx);
            }),
            C::FoldAll => self.state.update(cx, |state, cx| state.fold_all(cx)),
            C::UnfoldAll => self.state.update(cx, |state, cx| state.unfold_all(cx)),
            C::ExpandSelection | C::GoToBracket => {
                if self.waiting.is_empty() && self.has_tree(cx) {
                    self.by_syntax(command, cx);
                } else {
                    self.waiting.push(command);
                    self.make_tree(cx);
                }
            }
            C::ShrinkSelection => {
                self.waiting.clear();
                let now = (state.text().clone(), state.selections());
                if self.grown_to.as_ref() == Some(&now)
                    && let Some(before) = self.grown.pop()
                {
                    self.grown_to = Some((now.0, before.clone()));
                    self.state.update(cx, |state, cx| {
                        state.set_selections(before, cx);
                        cx.notify();
                    });
                }
            }
            C::ToggleComment | C::ToggleBlockComment | C::MoveLineUp | C::MoveLineDown | C::DuplicateLineUp | C::DuplicateLineDown | C::DeleteLine | C::JoinLines => {
                let (text, selections, comments) = (state.text().clone(), state.selections(), language::comments(&state.language_name()));
                let eol = eol_of(&text);
                let change = match command {
                    C::ToggleComment => edits::toggle_comment(&text, &selections, comments),
                    C::ToggleBlockComment => edits::toggle_block_comment(&text, &selections, comments),
                    C::MoveLineUp | C::MoveLineDown => edits::move_lines(&text, &selections, command == C::MoveLineUp, eol),
                    C::DuplicateLineUp | C::DuplicateLineDown => edits::duplicate_lines(&text, &selections, command == C::DuplicateLineUp, eol),
                    C::DeleteLine => edits::delete_lines(&text, &selections),
                    _ => edits::join_lines(&text, &selections),
                };
                if let Some(change) = change {
                    self.make(change, window, cx);
                }
            }
        }
        true
    }

    /// A key pressed in the text that types a bracket or a quote over a selection: the pair goes round
    /// it. False: the key is the component's.
    pub fn surround(&mut self, stroke: &Keystroke, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let state = self.state.read(cx);
        let m = &stroke.modifiers;
        let mut typed = stroke.key_char.as_deref().unwrap_or_default().chars();
        let (Some(open), None, false) = (typed.next(), typed.next(), m.platform || m.control) else { return false };
        if state.is_composing() || !state.is_editable() {
            return false;
        }
        let Some(close) = language::surrounds(&state.language_name(), open) else { return false };
        let Some(change) = edits::surround(&state.selections(), open, close) else { return false };
        self.make(change, window, cx);
        true
    }

    /// Changes the text as one step, if the user may.
    pub fn change(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) -> bool {
        let state = self.state.read(cx);
        let may = !change.edits.is_empty() && state.is_editable() && !state.is_composing();
        if may {
            self.make(change, window, cx);
        }
        may
    }

    fn make(&mut self, change: Change, window: &mut Window, cx: &mut Context<Self>) {
        self.state.update(cx, |state, cx| apply(state, &change, window, cx));
        self.made = Some(change);
    }

    /// What the last command did to the text, once: the component's own events say it less exactly.
    pub fn take_made(&mut self) -> Option<Change> {
        self.made.take()
    }

    // ---- by the syntax ----

    fn has_tree(&self, cx: &App) -> bool {
        self.tree.as_ref().is_some_and(|(text, _)| same_text(text, self.state.read(cx).text()))
    }

    /// Makes the tree of the text as it is now, beside this thread; one at a time.
    fn make_tree(&mut self, cx: &mut Context<Self>) {
        if self.parsing.is_some() {
            return;
        }
        let (text, language) = (self.state.read(cx).text().clone(), self.state.read(cx).language_name());
        let made = cx.background_spawn({
            let text = text.clone();
            async move { syntax::parse(&language, &text) }
        });
        self.parsing = Some(cx.spawn(async move |this, cx| {
            let tree = made.await;
            let _ = this.update(cx, |this, cx| {
                this.parsing = None;
                this.tree = Some((text, tree));
                if !this.has_tree(cx) {
                    // typed in meanwhile: another, if something still asks for it
                    this.seen = None;
                    if this.waiting.is_empty() {
                        this.follow_caret(cx)
                    } else {
                        this.make_tree(cx)
                    }
                    return;
                }
                for command in std::mem::take(&mut this.waiting) {
                    this.by_syntax(command, cx);
                }
                this.seen = None;
                this.follow_caret(cx);
            });
        }));
    }

    /// With the tree of the text as it is.
    fn by_syntax(&mut self, command: CodeCommand, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let (text, before) = (state.text().clone(), state.selections());
        let tree = self.tree.as_ref().and_then(|(_, tree)| tree.as_ref());
        let after: Selections = if command == CodeCommand::GoToBracket {
            let caret = state.cursor();
            let Some(to) = syntax::jump(&text, tree, caret) else { return };
            vec![(to..to, false)]
        } else {
            before.iter().map(|(r, reversed)| (syntax::grown(&text, tree, r), *reversed)).collect()
        };
        if after == before {
            return;
        }
        let now = self.state.update(cx, |state, cx| {
            state.set_selections(after, cx);
            cx.notify();
            state.selections()
        });
        if command == CodeCommand::ExpandSelection {
            if self.grown_to.as_ref() != Some(&(text.clone(), before.clone())) {
                self.grown.clear();
            }
            self.grown.push(before);
            self.grown_to = Some((text, now));
        }
    }

    /// Marks the bracket at the caret and its other half.
    fn follow_caret(&mut self, cx: &mut Context<Self>) {
        let state = self.state.read(cx);
        let (text, selections) = (state.text(), state.selections());
        let caret = selections[0].0.start;
        let now = (selections.len() == 1 && selections[0].0.is_empty()).then(|| syntax::bracket_beside(text, caret)).flatten();
        if now.is_none() && self.marked.is_empty() || self.seen.as_ref().is_some_and(|(seen, at)| *at == now && is_unedited(seen, text)) {
            return;
        }
        self.seen = Some((text.clone(), now));
        let mut marks = Vec::new();
        if let Some(at) = now {
            if !self.has_tree(cx) {
                return self.make_tree(cx);
            }
            let tree = self.tree.as_ref().and_then(|(_, tree)| tree.as_ref());
            if let Some(other) = syntax::other_half(self.state.read(cx).text(), tree, at) {
                let color = cx.kit().palette().text.muted.hsla();
                marks = [at, other].map(|at| RangeDecoration::new(at..at + 1).with_style(RangeDecorationStyle::Frame).with_color(color)).into();
            }
        }
        if marks.is_empty() && self.marked.is_empty() {
            return;
        }
        self.marked = marks.iter().map(|mark| mark.range().start).collect();
        self.brackets.set(marks, cx);
    }
}

/// Whether `text` is the one `seen` is a copy of, when no edit was told of since: only a new text for the whole
/// file is not told of, and that has another first piece. (The copy keeps its own from being used again.)
fn is_unedited(seen: &Rope, text: &Rope) -> bool {
    let first = |rope: &Rope| rope.chunks().next().map(str::as_ptr);
    seen.len() == text.len() && first(seen) == first(text)
}

/// `a == b`, for a text and an earlier look at it: what the two share is not read. (The rope itself
/// compares every byte, also with its own copy. A copy has the same pieces, and a change makes a new one
/// of each it touches.)
pub fn same_text(a: &Rope, b: &Rope) -> bool {
    let mut others = b.chunks();
    a.len() == b.len() && (a.chunks().all(|piece| others.next().is_some_and(|other| std::ptr::eq(piece, other))) || a == b)
}

/// The text's own line break, by its first line.
pub fn eol_of(text: &Rope) -> &'static str {
    let first = if text.lines_len() > 1 { text.line_start_offset(1) } else { 0 };
    if first >= 2 && text.slice(first - 2..first) == *"\r\n" { "\r\n" } else { "\n" }
}

/// Makes a change as one step of the component's undo.
pub fn apply(state: &mut EditorState, change: &Change, window: &mut Window, cx: &mut Context<EditorState>) {
    #[cfg(debug_assertions)]
    change.check(state.text());
    let whole;
    let edits = match (change.edits.first(), change.edits.last()) {
        (Some(first), Some(last)) if change.edits.len() > EDITS_MAX => {
            // as one: the component does its work once for each
            let (range, tail) = (first.range.start..last.range.end, state.text().len() - last.range.end);
            let new = change.applied(state.text());
            whole = [edits::Edit::new(range.clone(), new.slice(range.start..new.len() - tail).to_string())];
            &whole[..]
        }
        _ => &change.edits,
    };
    state.begin_undo_group();
    for edit in edits.iter().rev() {
        state.set_selected_range(edit.range.clone(), cx);
        state.replace(edit.text.clone(), window, cx);
    }
    state.set_selections(change.selections.clone(), cx);
    state.end_undo_group();
    cx.notify();
}

/// Folds what starts at `row` or, there being nothing, the closest fold it is in; or opens it.
fn fold(state: &mut EditorState, row: usize, closed: bool, cx: &mut Context<EditorState>) {
    let start = state.fold_candidates().iter().filter(|f| f.start_line == row || f.start_line < row && row <= f.end_line).map(|f| f.start_line).max();
    if let Some(start) = start {
        if closed {
            // the caret does not stay in what nobody sees
            let end = state.text().line_start_offset(start) + state.text().slice_line(start).to_string().trim_end_matches(['\r', '\n']).len();
            if state.cursor() > end {
                state.set_selected_range(end..end, cx);
            }
        }
        state.set_folded(start, closed, cx);
        cx.notify();
    }
}

/// Adds the next place the selected text is at to the selections (the word at the caret first).
fn select_next_occurrence(state: &mut EditorState, cx: &mut Context<EditorState>) {
    let selections = state.selections();
    let main = selections[0].0.clone();
    if main.is_empty() {
        if let Some(word) = state.text().word_range(main.start) {
            state.set_selected_range(word, cx);
        }
        return;
    }
    let text = state.text().to_string();
    let from = selections.iter().map(|(range, _)| range.end).max().unwrap_or(main.end);
    let ahead = text[from..].match_indices(&text[main.clone()]).map(|(at, _)| from + at);
    let around = text[..from].match_indices(&text[main.clone()]).map(|(at, _)| at);
    if let Some(at) = ahead.chain(around).find(|at| selections.iter().all(|(range, _)| at + main.len() <= range.start || range.end <= *at)) {
        state.add_selection(at..at + main.len(), cx);
    }
}

/// Selects every place the selected text is at (the word at the caret's, when nothing is selected).
/// Two that touch become one selection: the component joins them.
fn select_all_occurrences(state: &mut EditorState, cx: &mut Context<EditorState>) {
    let chosen = state.selections()[0].0.clone();
    let main = if chosen.is_empty() { state.text().word_range(chosen.start).unwrap_or(chosen) } else { chosen };
    if main.is_empty() {
        return;
    }
    let text = state.text().to_string();
    let word = &text[main.clone()];
    let ahead = text[main.end..].match_indices(word).map(|(at, _)| main.end + at);
    let around = text[..main.start].match_indices(word).map(|(at, _)| at);
    // (the first is the main one: the view stays at it)
    let all = std::iter::once(main.start).chain(ahead).chain(around).take(OCCURRENCES_MAX);
    state.set_selections(all.map(|at| (at..at + main.len(), false)).collect(), cx);
    cx.notify();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_text_is_the_same_only_when_every_byte_is() {
        let text: String = (0..5_000).map(|n| format!("line {n} é\n")).collect();
        let rope = Rope::from_str(&text);
        let (mut seed, mut now) = (7usize, rope.clone());
        for _ in 0..300 {
            seed = seed * 48271 % 2147483647;
            let at = now.floor_char_boundary(seed % now.len());
            let (before, mut there) = (now.clone(), now.clone());
            there.insert(at, "x");
            assert!(!same_text(&before, &there), "another length");
            let mut back = there.clone();
            back.remove(at..at + 1);
            assert!(same_text(&before, &back) && same_text(&before, &before.clone()), "put back");
            let end = there.ceil_char_boundary(at + 2);
            if end == at + 2 {
                there.remove(at + 1..end); // one letter for another
                assert_eq!(same_text(&before, &there), before == there, "at {at}");
            }
            now = there;
        }
        assert!(!same_text(&rope, &now) && same_text(&now, &Rope::from_str(&now.to_string())), "in other pieces");
    }
}
