use gpui_kit::{AnyElement, App, IntoElement, ParentElement as _, Point, Role, SharedString, Styled as _, Window, anchored, deferred, div, prelude::*, px};

use super::card;
use crate::theme::KitThemeExt as _;

/// What there is to choose from while a key is held (⌃Tab), where the palette is. Nothing is darkened, and it
/// takes neither the keyboard nor the mouse: whoever hears the key says which of `rows` is chosen.
pub fn held_list(label: impl Into<SharedString>, rows: Vec<AnyElement>, window: &Window, cx: &App) -> AnyElement {
    let (spacing, viewport) = (cx.kit().spacing(), window.viewport_size());
    let list = card(cx).id("held-list").role(Role::List).aria_label(label.into()).w(px(420.)).max_w_full().max_h_full().rounded(cx.kit().radius_lg()).p(px(spacing.xs)).children(rows);
    let place = div().w(viewport.width).h(viewport.height).flex().justify_center().items_start().pt(px(96.)).px(px(spacing.xl)).child(list);
    deferred(anchored().position(Point::default()).child(place)).with_priority(1).into_any_element()
}
