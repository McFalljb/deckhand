use std::ops::Range;

use gpui_kit::{
    AnyElement, App, ElementId, Entity, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    component::{h_flex, h_resizable, input::InputState, resizable_panel, v_flex},
    div,
    prelude::*,
    px,
};

use crate::{
    primitives::{EmptyState, ScrollArea, SearchInput, SectionHeader},
    theme::KitThemeExt as _,
};

/// A list, and the thing chosen in it. The divider between them drags.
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

impl RenderOnce for ListDetailShell {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, s) = (cx.kit().palette(), cx.kit().spacing());
        let mut header = SectionHeader::new(self.title);
        if let Some(count) = self.count {
            header = header.count(count);
        }
        for action in self.actions {
            header = header.action(action);
        }
        let list = v_flex()
            .size_full()
            .bg(p.bg.panel.hsla())
            .child(
                v_flex()
                    .flex_none()
                    .gap(px(s.sm))
                    .p(px(s.md))
                    .border_b_1()
                    .border_color(p.border.subtle.hsla())
                    .child(header)
                    .when_some(self.search, |this, state| this.child(SearchInput::new(&state)))
                    .when(!self.filters.is_empty(), |this| this.child(h_flex().flex_wrap().gap(px(s.xs)).children(self.filters))),
            )
            .child(if self.rows.is_empty() { self.empty_list.into_any_element() } else { ScrollArea::new("list").child(v_flex().p(px(s.xs)).gap(px(s.xxs)).children(self.rows)).into_any_element() });
        let detail = div().size_full().bg(p.bg.base.hsla()).child(self.detail.unwrap_or_else(|| self.empty_detail.into_any_element()));
        div()
            .size_full()
            .text_color(p.text.primary.hsla())
            .child(h_resizable(self.id).child(resizable_panel().size(self.width).size_range(self.width_range).child(list)).child(resizable_panel().child(detail)))
    }
}
