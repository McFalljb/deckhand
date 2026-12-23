use gpui_kit::{
    AppContext as _, Context, Entity, EventEmitter, FocusHandle, FontWeight, IntoElement, ParentElement, Render, SharedString, Styled, Subscription, Window,
    component::{
        h_flex,
        input::{Enter, InputEvent, InputState},
    },
    div,
    prelude::*,
    px,
};

use crate::{
    overlay::{CONTEXT, CommitOutcome, DismissOverlay, OverlayEvent, OverlayId, OverlayKind, Overlays},
    primitives::{Button, Input, read},
    theme::KitThemeExt as _,
};

#[derive(Clone, PartialEq, Eq, Debug)]
pub enum InlineEditEvent {
    Saved(SharedString),
}

/// A value edited where it is shown. Enter saves; Escape puts the old value back and goes no
/// further, so a form around the row stays open. Keep it as an entity, and render it as a child.
pub struct InlineEditRow {
    label: SharedString,
    value: SharedString,
    input: Entity<InputState>,
    overlays: Entity<Overlays>,
    editing: Option<OverlayId>,
    /// The Edit button's. The row keeps it, because the button is not drawn while editing and the
    /// focus comes back to it after.
    edit_focus: FocusHandle,
    _subscriptions: [Subscription; 3],
}

impl EventEmitter<InlineEditEvent> for InlineEditRow {}

impl InlineEditRow {
    pub fn new(label: impl Into<SharedString>, value: impl Into<SharedString>, overlays: &Entity<Overlays>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let input = cx.new(|cx| InputState::new(window, cx));
        let typed = cx.subscribe(&input, |this, input, event: &InputEvent, cx| {
            if let (InputEvent::Change, Some(id)) = (event, this.editing) {
                let dirty = input.read(cx).value() != this.value;
                this.overlays.update(cx, |overlays, cx| overlays.set_dirty(id, dirty, cx));
            }
        });
        let closed = cx.subscribe(overlays, |this, _, OverlayEvent::Closed { id, .. }: &OverlayEvent, cx| {
            if this.editing == Some(*id) {
                this.editing = None;
                cx.notify();
            }
        });
        let released = cx.on_release_in(window, |this, window, cx| {
            if let Some(id) = this.editing {
                this.overlays.update(cx, |overlays, cx| overlays.dismiss(id, window, cx));
            }
        });
        Self { label: label.into(), value: value.into(), input, overlays: overlays.clone(), editing: None, edit_focus: cx.focus_handle(), _subscriptions: [typed, closed, released] }
    }

    pub fn value(&self) -> &SharedString {
        &self.value
    }

    /// Shows a value that changed elsewhere. An edit in progress keeps what was typed.
    pub fn set_value(&mut self, value: impl Into<SharedString>, cx: &mut Context<Self>) {
        self.value = value.into();
        cx.notify();
    }

    pub fn is_editing(&self) -> bool {
        self.editing.is_some()
    }

    pub fn input(&self) -> &Entity<InputState> {
        &self.input
    }

    pub fn edit(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.is_editing() {
            return;
        }
        self.editing = Some(self.overlays.update(cx, |overlays, cx| overlays.open(OverlayKind::InlineEdit, window, cx)));
        self.input.update(cx, |input, cx| {
            input.set_value(self.value.clone(), window, cx);
            input.focus(window, cx);
        });
        cx.notify();
    }

    pub fn save(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(id) = self.editing else { return };
        if let CommitOutcome::BlockedByChild(_) = self.overlays.update(cx, |overlays, cx| overlays.commit(id, window, cx)) {
            return;
        }
        self.editing = None;
        let value = self.input.read(cx).value();
        if value != self.value {
            self.value = value.clone();
            cx.emit(InlineEditEvent::Saved(value));
        }
        cx.notify();
    }

    pub fn cancel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.editing {
            self.overlays.update(cx, |overlays, cx| overlays.request_close(id, window, cx));
        }
    }

    /// Ends the edit, unsaved, and nothing over it: its owner's to call, where [`Self::cancel`] is the
    /// user leaving it.
    pub fn dismiss(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(id) = self.editing {
            self.overlays.update(cx, |overlays, cx| overlays.dismiss(id, window, cx));
        }
    }
}

impl Render for InlineEditRow {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let row = h_flex()
            .id("inline-edit")
            .w_full()
            .min_h(px(32.))
            .gap(px(s.sm))
            .text_size(px(t.md))
            .child(div().w(px(112.)).flex_none().text_color(p.text.secondary.hsla()).child(read(self.label.clone())));
        let Some(id) = self.editing else {
            return row.child(div().flex_1().min_w_0().truncate().font_weight(FontWeight::MEDIUM).text_color(p.text.primary.hsla()).child(read(self.value.clone()))).child(
                Button::new("inline-edit-start")
                    .label("Edit")
                    .ghost()
                    .tooltip(format!("Edit {}", self.label))
                    .track_focus(&self.edit_focus)
                    .on_click(cx.listener(|this, _, window, cx| this.edit(window, cx))),
            );
        };
        let focus = self.overlays.read(cx).focus_handle(id).cloned();
        row.when_some(focus, |row, handle| row.track_focus(&handle))
            .key_context(CONTEXT)
            .on_action(cx.listener(|this, _: &DismissOverlay, window, cx| {
                this.overlays.update(cx, |overlays, cx| overlays.escape(window, cx));
            }))
            .on_action(cx.listener(|this, _: &Enter, window, cx| this.save(window, cx)))
            .child(div().flex_1().min_w_0().child(Input::new(&self.input).accessibility_label(self.label.clone())))
            .child(Button::new("inline-edit-save").label("Save").primary().on_click(cx.listener(|this, _, window, cx| this.save(window, cx))))
            .child(Button::new("inline-edit-cancel").label("Cancel").ghost().on_click(cx.listener(|this, _, window, cx| this.cancel(window, cx))))
    }
}
