//! The find bar over a terminal: the terminal has the search and marks its matches
//! ([`TerminalView::set_search`]), this has its field. It floats, so that the terminal keeps its size.

use deckhand_kit::{Button, IconButton, IconName, Input, KitThemeExt as _};
use deckhand_terminal::search::Query;
use deckhand_terminal::{TerminalEvent, TerminalView};
use gpui_kit::component::input::{Escape, InputEvent, InputState};
use gpui_kit::prelude::*;
use gpui_kit::{Context, DismissEvent, Entity, EventEmitter, Subscription, Window, div, px};

pub struct TermFind {
    terminal: Entity<TerminalView>,
    field: Entity<InputState>,
    case_sensitive: bool,
    regex: bool,
    _events: [Subscription; 2],
}

/// It closed.
impl EventEmitter<DismissEvent> for TermFind {}

impl TermFind {
    pub fn new(terminal: Entity<TerminalView>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let field = cx.new(|cx| InputState::new(window, cx).placeholder("Find in terminal"));
        let _events = [
            cx.subscribe(&field, |this, _, event: &InputEvent, cx| match event {
                InputEvent::Change => this.search(cx),
                InputEvent::PressEnter { shift, .. } => this.step(!shift, cx),
                _ => {}
            }),
            cx.subscribe(&terminal, |this, _, event, cx| match event {
                TerminalEvent::SearchChanged => cx.notify(),
                TerminalEvent::StateChanged(_) => this.search(cx), // there may be a text to search now
                _ => {}
            }),
        ];
        Self { terminal, field, case_sensitive: false, regex: false, _events }
    }

    /// Takes the keyboard. One selected line is what is looked for.
    pub fn show(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let selected = self.terminal.read(cx).selection_text();
        self.field.update(cx, |field, cx| {
            if !selected.is_empty() && !selected.contains('\n') {
                field.set_value(selected, window, cx);
            }
            field.focus(window, cx);
            field.select_all(window, cx);
        });
        self.search(cx);
    }

    fn search(&mut self, cx: &mut Context<Self>) {
        let query = Query { text: self.field.read(cx).value().to_string(), case_sensitive: self.case_sensitive, regex: self.regex };
        self.terminal.update(cx, |t, cx| t.set_search(query, cx));
        cx.notify();
    }

    fn step(&mut self, forward: bool, cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, cx| t.step_search(forward, cx));
    }

    fn close(&mut self, cx: &mut Context<Self>) {
        self.terminal.update(cx, |t, cx| t.close_search(cx));
        cx.emit(DismissEvent);
    }

    /// "2 of 5"
    fn count(&self, cx: &Context<Self>) -> String {
        let Some(search) = self.terminal.read(cx).search().filter(|s| !s.query().text.is_empty()) else { return String::new() };
        match (search.error(), search.matches().len()) {
            (Some(why), _) => why.into(),
            (None, 0) => "No matches".into(),
            (None, n) => format!("{} of {n}{}", search.current().map_or(0, |at| at + 1), if search.capped() { "+" } else { "" }),
        }
    }
}

impl Render for TermFind {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let search = self.terminal.read(cx).search();
        let none = search.is_none_or(|s| s.matches().is_empty());
        let kit = cx.kit();
        let (palette, spacing, typography) = (kit.palette(), kit.spacing(), kit.typography());
        div()
            .id("term-find")
            .occlude()
            .absolute()
            .top(px(spacing.sm))
            .right(px(spacing.xl))
            .max_w_full()
            .flex()
            .items_center()
            .gap(px(spacing.xs))
            .p(px(spacing.xs))
            .rounded(kit.radius_lg())
            .bg(palette.bg.elevated.hsla())
            .border_1()
            .border_color(palette.border.default.hsla())
            .text_size(px(typography.md))
            .text_color(palette.text.primary.hsla())
            .capture_action(cx.listener(|this, _: &Escape, _, cx| {
                cx.stop_propagation();
                this.close(cx);
            }))
            .child(div().w(px(220.)).min_w_0().child(Input::new(&self.field).accessibility_label("Find in terminal")))
            .child(IconButton::new("term-find-case", IconName::CaseSensitive, "Match case").selected(self.case_sensitive).on_click(cx.listener(|this, _, _, cx| {
                this.case_sensitive = !this.case_sensitive;
                this.search(cx);
            })))
            .child(Button::new("term-find-regex").ghost().label(".*").tooltip("Regular expression").selected(self.regex).on_click(cx.listener(|this, _, _, cx| {
                this.regex = !this.regex;
                this.search(cx);
            })))
            .child(div().min_w(px(72.)).text_color(if search.is_some_and(|s| s.error().is_some()) { palette.status.danger } else { palette.text.muted }.hsla()).child(self.count(cx)))
            .child(IconButton::new("term-find-previous", IconName::ChevronUp, "Previous match").disabled(none).on_click(cx.listener(|this, _, _, cx| this.step(false, cx))))
            .child(IconButton::new("term-find-next", IconName::ChevronDown, "Next match").disabled(none).on_click(cx.listener(|this, _, _, cx| this.step(true, cx))))
            .child(IconButton::new("term-find-close", IconName::Close, "Close").on_click(cx.listener(|this, _, _, cx| this.close(cx))))
    }
}
