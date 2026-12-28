//! A menu at the pointer: what can be done with the thing that was pressed.
//!
//! It is a layer of the window's [`Overlays`], so Escape, a click outside and the way the keyboard goes
//! back are those of every other layer.

use gpui_kit::{
    AnyElement, App, Context, Entity, EventEmitter, IntoElement, KeyDownEvent, ParentElement, Pixels, Point, Render, Role, ScrollHandle, SharedString, Styled, Subscription, Window,
    component::{Icon, IconName, Sizable as _, h_flex, v_flex},
    div,
    prelude::*,
    px,
};

use crate::{
    overlay::{CommitOutcome, OverlayEvent, OverlayId, OverlayKind, Overlays},
    primitives::{Divider, Kbd, seen},
    shells::{Dock, card, overlay_layer},
    theme::KitThemeExt as _,
};

/// One line of a [`ContextMenu`].
#[derive(Clone, PartialEq, Debug)]
pub struct MenuItem {
    pub id: SharedString,
    pub label: SharedString,
    /// The path of an icon, `icons/pencil.svg`.
    pub icon: Option<SharedString>,
    /// In keystroke syntax, as [`Kbd`] takes it.
    pub shortcut: Option<SharedString>,
    /// Of a setting: whether it is on.
    pub checked: bool,
    /// Shown, but it cannot run now.
    pub disabled: bool,
    /// It takes something away.
    pub danger: bool,
    /// A line is over it: another kind of thing starts.
    pub separated: bool,
}

impl MenuItem {
    pub fn new(id: impl Into<SharedString>, label: impl Into<SharedString>) -> Self {
        Self { id: id.into(), label: label.into(), icon: None, shortcut: None, checked: false, disabled: false, danger: false, separated: false }
    }
}

/// The item the arrow keys go to from `at`: the next that can run, and around at the ends.
fn step(items: &[MenuItem], at: Option<usize>, forward: bool) -> Option<usize> {
    let len = items.len();
    let start = at.unwrap_or(if forward { len.wrapping_sub(1) } else { 0 });
    (1..=len).map(|by| if forward { start.wrapping_add(by) % len } else { (start + len - by) % len }).find(|&i| !items[i].disabled)
}

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum MenuEvent {
    /// The user chose this item; the menu has closed.
    Run(SharedString),
}

/// Keep it as an entity and render it as a child anywhere: it draws only while open, over the window.
pub struct ContextMenu {
    items: Vec<MenuItem>,
    selected: Option<usize>,
    at: Point<Pixels>,
    overlays: Entity<Overlays>,
    open: Option<OverlayId>,
    scroll: ScrollHandle,
    _subscriptions: [Subscription; 2],
}

impl EventEmitter<MenuEvent> for ContextMenu {}

impl ContextMenu {
    pub fn new(overlays: &Entity<Overlays>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let closed = cx.subscribe(overlays, |this, _, OverlayEvent::Closed { id, .. }: &OverlayEvent, cx| {
            if this.open == Some(*id) {
                this.open = None;
                cx.notify();
            }
        });
        let released = cx.on_release_in(window, |this, window, cx| {
            if let Some(id) = this.open {
                this.overlays.update(cx, |overlays, cx| overlays.dismiss(id, window, cx));
            }
        });
        Self { items: Vec::new(), selected: None, at: Point::default(), overlays: overlays.clone(), open: None, scroll: ScrollHandle::new(), _subscriptions: [closed, released] }
    }

    pub fn is_open(&self) -> bool {
        self.open.is_some()
    }

    /// Opens it with its corner at `at`, a point of the window. One with no items does not open.
    pub fn open(&mut self, items: Vec<MenuItem>, at: Point<Pixels>, window: &mut Window, cx: &mut Context<Self>) {
        if items.is_empty() {
            return;
        }
        (self.items, self.at, self.selected) = (items, at, None);
        if self.open.is_none() {
            self.open = Some(self.overlays.update(cx, |overlays, cx| overlays.open(OverlayKind::Menu, window, cx)));
        }
        cx.notify();
    }

    fn select(&mut self, item: Option<usize>, cx: &mut Context<Self>) {
        if self.selected != item {
            self.selected = item;
            if let Some(item) = item {
                self.scroll.scroll_to_item(item);
            }
            cx.notify();
        }
    }

    fn key(&mut self, event: &KeyDownEvent, window: &mut Window, cx: &mut Context<Self>) {
        match event.keystroke.key.as_str() {
            _ if event.keystroke.modifiers.modified() => return,
            "down" => self.select(step(&self.items, self.selected, true), cx),
            "up" => self.select(step(&self.items, self.selected, false), cx),
            "home" => self.select(step(&self.items, None, true), cx),
            "end" => self.select(step(&self.items, None, false), cx),
            "enter" | "space" => {
                if let Some(item) = self.selected {
                    self.run(item, window, cx);
                }
            }
            // the next one that starts so
            key if key.chars().count() == 1 => {
                let len = self.items.len();
                let start = self.selected.map_or(0, |at| at + 1);
                let found = (0..len).map(|by| (start + by) % len).find(|&i| !self.items[i].disabled && self.items[i].label.to_lowercase().starts_with(key));
                if found.is_some() {
                    self.select(found, cx);
                }
            }
            _ => return,
        }
        cx.stop_propagation();
    }

    fn run(&mut self, item: usize, window: &mut Window, cx: &mut Context<Self>) {
        let (Some(open), Some(item)) = (self.open, self.items.get(item).filter(|item| !item.disabled)) else { return };
        let id = item.id.clone();
        if self.overlays.update(cx, |overlays, cx| overlays.commit(open, window, cx)) == CommitOutcome::Committed {
            self.open = None;
            cx.emit(MenuEvent::Run(id));
            cx.notify();
        }
    }

    /// An item, with the line over it: one child, so its place in the list is the item's.
    fn row(&self, index: usize, item: &MenuItem, marks: bool, cx: &Context<Self>) -> AnyElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let ink = if item.danger { p.status.danger } else { p.text.primary };
        let icon = if item.danger { ink } else { p.text.secondary };
        let glyph = |mark: Icon| mark.xsmall().text_color(icon.hsla()).into_any_element();
        let mark = if item.checked {
            Some(glyph(Icon::new(IconName::Check)))
        } else {
            item.icon.clone().map(|path| match path.as_ref() {
                "icons/pi.svg" => crate::pi_mark(gpui_kit::component::Size::XSmall).into_any_element(),
                _ => glyph(Icon::default().path(path)),
            })
        };
        let line = h_flex()
            .id(index)
            .h(px(26.))
            .px(px(s.sm))
            .gap(px(s.sm))
            .rounded(cx.kit().radius_sm())
            .role(Role::MenuItem)
            .when(item.checked, |this| this.role(Role::MenuItemCheckBox).aria_toggled(gpui_kit::Toggled::True))
            .aria_label(item.label.clone())
            .aria_disabled(item.disabled)
            .text_size(px(t.sm))
            .text_color(ink.hsla())
            .when(self.selected == Some(index), |this| this.aria_active_descendant().bg(p.bg.selected.hsla()))
            .map(|this| {
                if item.disabled {
                    return this.opacity(0.5);
                }
                this.cursor_pointer().on_mouse_move(cx.listener(move |this, _, _, cx| this.select(Some(index), cx))).on_click(cx.listener(move |this, _, window, cx| this.run(index, window, cx)))
            })
            .when(marks, |this| this.child(div().flex_none().size(px(12.)).children(mark)))
            .child(div().flex_1().whitespace_nowrap().child(item.label.clone()))
            .children(item.shortcut.as_ref().map(|keys| div().flex_none().pl(px(s.lg)).text_size(px(t.xs)).text_color(p.text.muted.hsla()).child(glyphs(keys, cx))));
        v_flex().flex_none().when(item.separated && index > 0, |this| this.child(div().py(px(s.xs)).child(Divider::horizontal()))).child(seen(line)).into_any_element()
    }
}

fn glyphs(keys: &SharedString, cx: &App) -> SharedString {
    Kbd::format(keys, cx).map_or_else(|| keys.clone(), Into::into)
}

impl Render for ContextMenu {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let Some(id) = self.open else { return div().absolute() };
        let s = cx.kit().spacing();
        let marks = self.items.iter().any(|item| item.icon.is_some() || item.checked);
        let rows: Vec<AnyElement> = self.items.iter().enumerate().map(|(index, item)| self.row(index, item, marks, cx)).collect();
        let room = window.viewport_size().height - px(2. * s.sm);
        let list = v_flex().id("menu-items").max_h(room).p(px(s.xs)).overflow_y_scroll().track_scroll(&self.scroll).children(rows);
        let card = card(cx).min_w(px(200.)).rounded(cx.kit().radius_md()).on_key_down(cx.listener(Self::key)).child(list);
        div().absolute().children(overlay_layer(&self.overlays, id, Dock::At(self.at), "Menu".into(), card, window, cx))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_arrow_keys_pass_what_cannot_run_and_go_around() {
        let off = |id: &str| MenuItem { disabled: true, ..MenuItem::new(id.to_string(), id.to_string()) };
        let on = |id: &str| MenuItem::new(id.to_string(), id.to_string());
        let items = [off("a"), on("b"), off("c"), on("d")];
        let go = |at, forward| step(&items, at, forward);
        assert_eq!([go(None, true), go(Some(1), true), go(Some(3), true)], [Some(1), Some(3), Some(1)]);
        assert_eq!([go(None, false), go(Some(3), false), go(Some(1), false)], [Some(3), Some(1), Some(3)]);
        assert_eq!(step(&[off("a")], None, true), None);
        assert_eq!(step(&[], None, true), None);
    }
}
