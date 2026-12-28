use std::{ops::Range, rc::Rc};

use gpui_kit::{
    AnyElement, App, ElementId, Entity, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    base::{ResizeHandleRenderer, ResizeHandleState},
    component::{h_flex, h_resizable, input::InputState, resizable_panel, resize_handle_appearance, v_flex},
    div,
    prelude::*,
    px,
};

use crate::{
    primitives::{EmptyState, ScrollArea, SearchInput, SectionHeader},
    theme::KitThemeExt as _,
};

/// A list, and the thing chosen in it. The divider between them drags. Without a title, count or
/// actions the search field is at the top.
#[derive(IntoElement)]
pub struct ListDetailShell {
    id: ElementId,
    title: SharedString,
    count: Option<usize>,
    actions: Vec<AnyElement>,
    search: Option<Entity<InputState>>,
    filters: Vec<AnyElement>,
    rows: Vec<AnyElement>,
    empty_list: EmptyState,
    detail: Option<AnyElement>,
    empty_detail: EmptyState,
    width: Pixels,
    width_range: Range<Pixels>,
}

impl ListDetailShell {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            count: None,
            actions: Vec::new(),
            search: None,
            filters: Vec::new(),
            rows: Vec::new(),
            empty_list: EmptyState::new("Nothing here yet"),
            detail: None,
            empty_detail: EmptyState::new("Nothing selected"),
            width: px(300.),
            width_range: px(220.)..px(520.),
        }
    }

    pub fn count(mut self, count: usize) -> Self {
        self.count = Some(count);
        self
    }

    /// A button beside the list's title: "New job".
    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn search(mut self, state: &Entity<InputState>) -> Self {
        self.search = Some(state.clone());
        self
    }

    pub fn filter(mut self, filter: impl IntoElement) -> Self {
        self.filters.push(filter.into_any_element());
        self
    }

    pub fn row(mut self, row: impl IntoElement) -> Self {
        self.rows.push(row.into_any_element());
        self
    }

    /// Shown when there are no rows. Say whether a filter hides them or there are none.
    pub fn empty_list(mut self, empty: EmptyState) -> Self {
        self.empty_list = empty;
        self
    }

    pub fn detail(mut self, detail: Option<impl IntoElement>) -> Self {
        self.detail = detail.map(IntoElement::into_any_element);
        self
    }

    pub fn empty_detail(mut self, empty: EmptyState) -> Self {
        self.empty_detail = empty;
        self
    }

    pub fn list_width(mut self, width: Pixels, range: Range<Pixels>) -> Self {
        (self.width, self.width_range) = (width, range);
        self
    }
}

/// The library's handle, without its own line until the pointer is on it: at rest the list's edge is the
/// only one. It is drawn all the same, for what it animates.
fn divider() -> ResizeHandleRenderer {
    let drawn = resize_handle_appearance();
    Rc::new(move |handle, window, cx| {
        let line = drawn(handle, window, cx)?;
        Some(div().flex_none().h_full().when(handle.state() == ResizeHandleState::Idle, |this| this.opacity(0.)).child(line).into_any_element())
    })
}

impl RenderOnce for ListDetailShell {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, s) = (cx.kit().palette(), cx.kit().spacing());
        // A narrow dialog needs room for the detail's controls. Keep the user's drag range.
        let width = self.width.min((window.viewport_size().width * 0.35).max(self.width_range.start));
        let header = (!self.title.is_empty() || self.count.is_some() || !self.actions.is_empty()).then(|| {
            let mut header = SectionHeader::new(self.title);
            if let Some(count) = self.count {
                header = header.count(count);
            }
            for action in self.actions {
                header = header.action(action);
            }
            header
        });
        let list = v_flex()
            .size_full()
            .bg(p.bg.panel.hsla())
            .border_r_1()
            .border_color(p.border.subtle.hsla())
            .when(header.is_some() || self.search.is_some() || !self.filters.is_empty(), |this| {
                this.child(
                    v_flex()
                        .flex_none()
                        .gap(px(s.sm))
                        .p(px(s.md))
                        .border_b_1()
                        .border_color(p.border.subtle.hsla())
                        .children(header)
                        .when_some(self.search, |this, state| this.child(SearchInput::new(&state)))
                        .when(!self.filters.is_empty(), |this| this.child(h_flex().flex_wrap().gap(px(s.xs)).children(self.filters))),
                )
            })
            .child(if self.rows.is_empty() { self.empty_list.into_any_element() } else { ScrollArea::new("list").child(v_flex().p(px(s.xs)).gap(px(s.xxs)).children(self.rows)).into_any_element() });
        let detail = div().size_full().bg(p.bg.base.hsla()).child(self.detail.unwrap_or_else(|| self.empty_detail.into_any_element()));
        div()
            .size_full()
            .text_color(p.text.primary.hsla())
            .child(h_resizable(self.id).with_handle_appearance(divider()).child(resizable_panel().size(width).size_range(self.width_range).child(list)).child(resizable_panel().child(detail)))
    }
}
