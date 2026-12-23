//! What is around a file's text in the code editor: its toolbar, and what "More" and a right-click list.

use deckhand_kit::code::{CodeCommand, RunCode};
use deckhand_kit::{Button as KitButton, ControlSize, IconButton, Kbd, KitThemeExt as _, RunAction, action};
use gpui_kit::assets::IconName;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Copy, Cut, Paste, SelectAll};
use gpui_kit::component::menu::{DropdownMenu as _, PopupMenu, PopupMenuItem};
use gpui_kit::component::native_menu::NativeMenu;
use gpui_kit::component::{ActiveTheme as _, Icon, Sizable as _, h_flex};
use gpui_kit::prelude::*;
use gpui_kit::{Action, Anchor, App, Context, Focusable as _, SharedString, div, px};

use crate::blame::Blames;
use crate::code_editor::CodeEditorView;

/// An item of a menu; None: a line between two groups.
type Row = Option<Item>;

struct Item {
    label: SharedString,
    keys: Option<&'static str>,
    enabled: bool,
    checked: bool,
    does: Box<dyn Action>,
}

impl Item {
    fn new(label: impl Into<SharedString>, does: impl Action) -> Self {
        Self { label: label.into(), keys: None, enabled: true, checked: false, does: Box::new(does) }
    }

    /// Of the editor, by its name in the palette.
    fn code(command: CodeCommand) -> Self {
        let row = command.row();
        Self { keys: command.key(), ..Self::new(action(row.id).map_or("", |a| a.label), RunCode(command)) }
    }

    /// One of the window's actions.
    fn window(id: &str) -> Self {
        let run = RunAction::new(id).expect("an action of the window");
        Self::new(run.spec().label, run)
    }

    fn enabled(self, enabled: bool) -> Self {
        Self { enabled, ..self }
    }

    fn checked(self, checked: bool) -> Self {
        Self { checked, ..self }
    }
}

/// `label` with the keys of `command`, for a tooltip.
fn tip(label: &str, command: CodeCommand, cx: &App) -> String {
    let keys = command.key().and_then(|keys| Kbd::format(keys, cx));
    keys.map_or(label.to_owned(), |keys| format!("{label}  {keys}"))
}

/// An item of a right click's menu: the label, whether it can be chosen now, and what it does.
pub type MenuItem = (SharedString, bool, Box<dyn Action>);

impl CodeEditorView {
    /// The tools, how the file is written and where the caret is, Save, and the rest under More. In a
    /// narrow pane the tools that do not fit wrap below the bar, out of sight; More has them all.
    pub(crate) fn bar_tools(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let (edits, saves) = {
            let sync = self.document().read(cx).sync();
            (!sync.readonly(), sync.dirty() && !sync.readonly())
        };
        let (wraps, gap) = (self.soft_wrap(cx), px(cx.kit().spacing().xs));
        let icon = |id: &'static str, icon: IconName, label: &'static str| IconButton::new(id, icon, label).size(ControlSize::Sm);
        let tool = |id: &'static str, picture: IconName, label: &'static str, command: CodeCommand, cx: &mut Context<Self>| {
            icon(id, picture, label).tooltip(tip(label, command, cx)).on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle(cx), cx);
                this.run(command, window, cx);
            }))
        };
        let window_tool = |id: &'static str, picture: IconName, does: &'static str| {
            let run = RunAction::new(does).expect("an action of the window");
            icon(id, picture, run.spec().label).on_click(move |_, window, cx| window.dispatch_action(Box::new(run.clone()), cx))
        };
        let steps = |id, picture, label: &'static str, keys: &str, step: fn(&mut Self, &mut Context<Self>), cx: &mut Context<Self>| {
            let label_keys = Kbd::format(keys, cx).map_or(label.to_owned(), |keys| format!("{label}  {keys}"));
            icon(id, picture, label).tooltip(label_keys).disabled(!edits).on_click(cx.listener(move |this, _, window, cx| {
                window.focus(&this.focus_handle(cx), cx);
                step(this, cx);
            }))
        };
        let tools = [
            Some(steps("editor-undo", IconName::Undo2, "Undo", "cmd-z", Self::undo, cx)),
            Some(steps("editor-redo", IconName::Redo2, "Redo", "shift-cmd-z", Self::redo, cx)),
            Some(tool("editor-find", IconName::Search, "Find", CodeCommand::Find, cx)),
            Some(tool("editor-replace", IconName::Replace, "Find and replace", CodeCommand::Replace, cx).disabled(!edits)),
            Some(tool("editor-wrap", IconName::TextWrap, "Wrap long lines", CodeCommand::ToggleWrap, cx).selected(wraps)),
            Some(window_tool("editor-diff", IconName::FileDiff, "diff_head")),
            self.previews().then(|| window_tool("editor-preview", IconName::Eye, "markdown_preview")),
        ];
        let save = KitButton::new("editor-save").ghost().size(ControlSize::Sm).label("Save").tooltip(tip("Save the file", CodeCommand::Save, cx)).disabled(!saves);
        let row = h_flex().flex_wrap().justify_end().gap(gap).h(ControlSize::Sm.height()).overflow_hidden();
        h_flex()
            .min_w_0()
            .gap(gap)
            .child(row.min_w_0().children(tools.into_iter().flatten()).child(self.status(cx)))
            .child(save.on_click(cx.listener(|this, _, window, cx| this.run(CodeCommand::Save, window, cx))))
            .child(self.more(cx))
    }

    /// "Read-only", the carets when there are several, the language, the indent, the line ends and the
    /// caret's place.
    fn status(&self, cx: &App) -> impl IntoElement + use<> {
        let (sync, (line, column)) = (self.document().read(cx).sync(), self.cursor(cx));
        let (carets, indent) = (self.editor().read(cx).selections().len(), self.indent());
        let facts = [
            (carets > 1).then(|| format!("{carets} cursors")),
            Some(self.language().to_string()),
            Some(if indent.hard_tabs { "Tabs".into() } else { format!("{} spaces", indent.tab_size) }),
            Some(if sync.eol() == "\r\n" { "CRLF" } else { "LF" }.into()),
            Some(format!("Ln {line}, Col {column}")),
        ];
        let (why, gap) = (self.readonly_why().cloned(), px(cx.kit().spacing().xs));
        h_flex()
            .id("editor-status")
            .h_full()
            .flex_none()
            .px(gap)
            .gap(gap)
            .text_color(cx.theme().muted_foreground)
            .when(sync.readonly(), |status| {
                let why = why.unwrap_or_else(|| "This file cannot be changed here".into());
                let lock = h_flex().id("editor-readonly").gap(gap).child(Icon::new(IconName::Lock).xsmall()).child("Read-only ·");
                status.child(lock.tooltip(move |window, cx| deckhand_kit::Tooltip::new(why.clone()).build(window, cx)))
            })
            .child(facts.into_iter().flatten().collect::<Vec<_>>().join(" · "))
    }

    fn more(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let view = cx.weak_entity();
        // (the library's: the kit's has no menu)
        Button::new("editor-more").ghost().xsmall().icon(Icon::new(IconName::Ellipsis)).tooltip("More").accessibility_label("More").dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, cx| {
            let Some(view) = view.upgrade() else { return menu };
            let (rows, focus) = (view.read(cx).more_rows(cx), view.focus_handle(cx));
            rows.into_iter().fold(menu.action_context(focus), drawn)
        })
    }

    fn more_rows(&self, cx: &App) -> Vec<Row> {
        use CodeCommand as C;
        let edits = !self.document().read(cx).sync().readonly();
        let shows = self.tools().read(cx).shows_whitespace();
        let mut rows = vec![
            Some(Item::code(C::Replace).enabled(edits)),
            Some(Item::code(C::GoToLine)),
            None,
            Some(Item::code(C::ToggleComment).enabled(edits)),
            Some(Item::code(C::ToggleBlockComment).enabled(edits)),
            Some(Item::code(C::Indent).enabled(edits)),
            Some(Item::code(C::Outdent).enabled(edits)),
            None,
            Some(Item { label: "Wrap long lines".into(), ..Item::code(C::ToggleWrap) }.checked(self.soft_wrap(cx))),
            Some(Item { label: "Show whitespace".into(), ..Item::code(C::ToggleWhitespace) }.checked(shows)),
            Some(Item::window("toggle_blame").checked(self.blames() == Blames::Line)),
            Some(Item::window("toggle_blame_all").checked(self.blames() == Blames::All)),
            Some(Item::code(C::FoldAll)),
            Some(Item::code(C::UnfoldAll)),
            None,
        ];
        rows.extend(self.file_rows());
        rows
    }

    /// What is done with the file, by the window.
    fn file_rows(&self) -> Vec<Row> {
        let preview = self.previews().then(|| Item::window("markdown_preview"));
        preview.into_iter().chain(["diff_head", "file_history", "files_reveal_active", "reveal_file"].map(Item::window)).map(Some).collect()
    }

    /// The menu of a right-click in the text.
    pub(crate) fn context_menu(&self, menu: NativeMenu, cx: &App) -> NativeMenu {
        self.context_items(cx).into_iter().fold(menu, |menu, item| match item {
            Some((label, enabled, does)) => menu.menu_with_disabled(label, !enabled, does),
            None => menu.separator(),
        })
    }

    /// Its items; None: a line between two groups.
    pub fn context_items(&self, cx: &App) -> Vec<Option<MenuItem>> {
        use CodeCommand as C;
        let edits = !self.document().read(cx).sync().readonly();
        let some = self.editor().read(cx).selections().iter().any(|(r, _)| !r.is_empty());
        let mut rows = vec![
            Some(Item::new("Cut", Cut).enabled(edits && some)),
            Some(Item::new("Copy", Copy).enabled(some)),
            Some(Item::new("Paste", Paste).enabled(edits)),
            Some(Item::new("Select all", SelectAll)),
            None,
            Some(Item::code(C::ToggleComment).enabled(edits)),
            Some(Item::code(C::Indent).enabled(edits)),
            Some(Item::code(C::Outdent).enabled(edits)),
            None,
            Some(Item::code(C::SelectNextOccurrence)),
            Some(Item::code(C::SelectAllOccurrences)),
            None,
            Some(Item::code(C::Find)),
            Some(Item::code(C::GoToLine)),
            None,
            Some(Item::window("show_commit")),
        ];
        rows.extend(self.file_rows());
        rows.into_iter().map(|row| row.map(|item| (item.label, item.enabled, item.does))).collect()
    }
}

fn drawn(menu: PopupMenu, row: Row) -> PopupMenu {
    let Some(item) = row else { return menu.separator() };
    let (label, keys) = (item.label.clone(), item.keys);
    // (the editor's keys are in no keymap, where the menu looks for an action's)
    let shown = PopupMenuItem::element(move |_, cx| {
        let keys = keys.and_then(|keys| Kbd::format(keys, cx));
        h_flex().w_full().gap(px(cx.kit().spacing().lg)).justify_between().child(label.clone()).children(keys.map(|keys| div().text_color(cx.kit().palette().text.muted.hsla()).child(keys)))
    });
    menu.item(shown.accessibility_label(item.label).disabled(!item.enabled).checked(item.checked).action(item.does))
}
