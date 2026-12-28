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
        self.show_with_selection(selected.as_str(), window, cx);
    }

    fn show_with_selection(&mut self, selected: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.field.update(cx, |field, cx| {
            if !selected.is_empty() && !selected.contains('\n') {
                field.set_value(selected.to_owned(), window, cx);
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

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use deckhand_protocol::frame::{Grid, SnapshotFormat};
    use deckhand_protocol::id::TabId;
    use deckhand_session::InTerminal;
    use deckhand_terminal::TerminalOptions;
    use gpui_kit::{TestAppContext, VisualTestContext};

    use super::*;

    #[gpui_kit::test]
    fn finds_steps_toggles_and_closes(cx: &mut TestAppContext) {
        cx.update(|cx| {
            gpui_kit::init(cx);
            deckhand_kit::init(cx);
        });
        let terminal_out = Rc::new(std::cell::RefCell::new(None));
        let t_slot = terminal_out.clone();
        let window = cx.add_window(move |window, cx| {
            let terminal = cx.new(|cx| TerminalView::new(TabId::here(7), TerminalOptions::default(), |_| {}, window, cx).unwrap());
            *t_slot.borrow_mut() = Some(terminal.clone());
            TermFind::new(terminal, window, cx)
        });
        let find = cx.update(|cx| window.entity(cx).unwrap());
        let mut cx = VisualTestContext::from_window(window.into(), cx);
        let terminal = terminal_out.borrow().clone().unwrap();
        let closed = Rc::new(Cell::new(false));
        let mark = closed.clone();
        cx.update(|_, cx| cx.subscribe(&find, move |_, _: &DismissEvent, _| mark.set(true)).detach());

        let grid = Grid { cols: 24, rows: 4, width: 0, height: 0 };
        cx.update(|_, cx| {
            terminal.update(cx, |t, cx| {
                t.set_visible(true, cx);
                t.hears(InTerminal::On { is_new: true, takes: true, grid }, cx);
                // Six lines in a 4-row grid push the first "Alpha" into scrollback, giving 3 matches across scrollback + screen.
                t.hears(
                    InTerminal::Picture {
                        grid,
                        format: SnapshotFormat::Vt,
                        bytes: b"Alpha scroll\r\nfiller 1\r\nfiller 2\r\nAlpha beta\r\nalpha BETA\r\n".to_vec(),
                    },
                    cx,
                );
            });
        });

        let set_query = |cx: &mut VisualTestContext, text: &str| {
            cx.update(|window, cx| {
                let field = find.read(cx).field.clone();
                field.update(cx, |f, cx| {
                    f.set_value(text, window, cx);
                    cx.emit(InputEvent::Change);
                });
            });
            cx.run_until_parked();
        };
        let count = |cx: &mut VisualTestContext| cx.update(|_, cx| find.update(cx, |f, cx| f.count(cx)));

        // show focuses the field and searches; single-line selection prefills, multi-line selection does not
        cx.update(|window, cx| find.update(cx, |f, cx| f.show(window, cx)));
        cx.run_until_parked();
        assert_eq!(count(&mut cx), "");
        cx.update(|window, cx| find.update(cx, |f, cx| f.show_with_selection("alpha", window, cx)));
        cx.run_until_parked();
        assert_eq!(count(&mut cx), "3 of 3");
        // Multi-line selection must not replace the existing single-line query.
        cx.update(|window, cx| find.update(cx, |f, cx| f.show_with_selection("line1\nline2", window, cx)));
        cx.run_until_parked();
        assert_eq!(count(&mut cx), "3 of 3");
        // With 3 matches, Shift+Enter steps backward (3 -> 2 -> 1 into scrollback) and Enter steps forward (1 -> 2).
        cx.update(|_, cx| {
            let field = find.read(cx).field.clone();
            field.update(cx, |_, cx| cx.emit(InputEvent::PressEnter { secondary: false, shift: true }));
        });
        cx.run_until_parked();
        assert_eq!(count(&mut cx), "2 of 3");
        cx.update(|_, cx| {
            let field = find.read(cx).field.clone();
            field.update(cx, |_, cx| cx.emit(InputEvent::PressEnter { secondary: false, shift: true }));
        });
        cx.run_until_parked();
        assert_eq!(count(&mut cx), "1 of 3");
        cx.update(|_, cx| {
            let field = find.read(cx).field.clone();
            field.update(cx, |_, cx| cx.emit(InputEvent::PressEnter { secondary: false, shift: false }));
        });
        cx.run_until_parked();
        assert_eq!(count(&mut cx), "2 of 3");

        // case-sensitive narrows to exact case; unmatched shows "No matches"
        cx.update(|_, cx| {
            find.update(cx, |f, cx| {
                f.case_sensitive = true;
                f.search(cx);
            });
        });
        assert_eq!(count(&mut cx), "1 of 1");
        set_query(&mut cx, "missing");
        assert_eq!(count(&mut cx), "No matches");

        // regex mode matches patterns and surfaces invalid regex errors
        cx.update(|_, cx| {
            find.update(cx, |f, cx| {
                f.case_sensitive = false;
                f.regex = true;
                f.search(cx);
            });
        });
        set_query(&mut cx, "b[eE]ta");
        assert_eq!(count(&mut cx), "2 of 2");
        set_query(&mut cx, "[unclosed");
        assert!(!count(&mut cx).is_empty() && count(&mut cx) != "No matches", "regex error shown: {}", count(&mut cx));

        // closing clears terminal search and emits DismissEvent
        cx.update(|_, cx| find.update(cx, |f, cx| f.close(cx)));
        cx.run_until_parked();
        assert!(closed.get());
        assert!(cx.update(|_, cx| terminal.read(cx).search().is_none()));
    }
}
