use gpui_kit::{AnyElement, App, Global, IntoElement, ParentElement as _, Point, Role, SharedString, Styled as _, Window, anchored, deferred, div, prelude::*, px};

use super::card;
use crate::theme::KitThemeExt as _;

/// Whether a key is held that such a list is of: every other press is then the window's, before an editor's
/// or a list's own keys, which are taken before the window hears of them.
#[derive(Default)]
pub struct KeyHeld(pub bool);

impl Global for KeyHeld {}

pub(crate) fn key_held(cx: &App) -> bool {
    cx.try_global::<KeyHeld>().is_some_and(|held| held.0)
}

/// One thing of a [`held_list`]: its name for a screen reader, what is drawn, and whether it is the one chosen.
pub type HeldOption = (SharedString, AnyElement, bool);

/// What there is to choose from while a key is held (⌃Tab), where the palette is. Nothing is darkened, and it
/// takes neither the keyboard nor the mouse: whoever hears the key says which is chosen.
pub fn held_list(label: impl Into<SharedString>, options: Vec<HeldOption>, window: &Window, cx: &App) -> AnyElement {
    let (kit, viewport) = (cx.kit(), window.viewport_size());
    let (spacing, chosen_bg) = (kit.spacing(), kit.palette().bg.selected.hsla());
    let options = options.into_iter().enumerate().map(|(i, (name, content, chosen))| {
        let option = div().id(i).role(Role::ListBoxOption).aria_label(name).aria_selected(chosen);
        option.px(px(spacing.sm)).py(px(spacing.xs)).rounded(kit.radius_md()).when(chosen, |this| this.bg(chosen_bg)).child(content)
    });
    let list = card(cx).id("held-list").role(Role::ListBox).aria_label(label.into()).w(px(420.)).max_w_full().max_h_full().rounded(kit.radius_lg()).p(px(spacing.xs)).children(options);
    let place = div().w(viewport.width).h(viewport.height).flex().justify_center().items_start().pt(px(96.)).px(px(spacing.xl)).child(list);
    deferred(anchored().position(Point::default()).child(place)).with_priority(1).into_any_element()
}
