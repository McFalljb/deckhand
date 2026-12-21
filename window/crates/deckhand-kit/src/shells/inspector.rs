use gpui_kit::{
    AnyElement, App, ElementId, FontWeight, IntoElement, ParentElement, RenderOnce, SharedString, Styled, Window,
    component::{Icon, IconName, Sizable as _, h_flex, v_flex},
    div,
    prelude::*,
    px,
};

use crate::{
    primitives::{Badge, ClickHandler, IconButton, ScrollArea},
    theme::KitThemeExt as _,
};

/// One collapsible part of an [`InspectorPanel`], which another panel or a mod may fill.
pub struct InspectorSection {
    id: SharedString,
    title: SharedString,
    badge: Option<Badge>,
    open: bool,
    children: Vec<AnyElement>,
}

impl InspectorSection {
    pub fn new(id: impl Into<SharedString>, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), badge: None, open: true, children: Vec::new() }
    }

    pub fn badge(mut self, badge: Badge) -> Self {
        self.badge = Some(badge);
        self
    }

    /// Starts closed. After that it is as the user left it.
    pub fn collapsed(mut self) -> Self {
        self.open = false;
        self
    }
}

impl ParentElement for InspectorSection {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

/// Facts and controls about what is selected, in sections that fold.
#[derive(IntoElement)]
pub struct InspectorPanel {
    id: ElementId,
    title: SharedString,
    on_close: Option<ClickHandler>,
    sections: Vec<InspectorSection>,
}

impl InspectorPanel {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self { id: id.into(), title: title.into(), on_close: None, sections: Vec::new() }
    }

    pub fn on_close(mut self, handler: impl Fn(&gpui_kit::ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_close = Some(std::rc::Rc::new(handler));
        self
    }

    pub fn section(mut self, section: InspectorSection) -> Self {
        self.sections.push(section);
        self
    }
}

impl RenderOnce for InspectorPanel {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let states: Vec<_> = self.sections.iter().map(|section| window.use_keyed_state(ElementId::NamedChild(self.id.clone().into(), section.id.clone()), cx, |_, _| section.open)).collect();
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let sections = self.sections.into_iter().zip(states).map(|(section, state)| {
            let open = *state.read(cx);
            let header = h_flex()
                .id(ElementId::Name(section.id))
                .h(px(32.))
                .px(px(s.md))
                .gap(px(s.xs))
                .cursor_pointer()
                .role(gpui_kit::Role::Button)
                .aria_label(section.title.clone())
                .aria_expanded(open)
                .hover(|style| style.bg(p.bg.hover.hsla()))
                .on_click(move |_, _, cx| {
                    state.update(cx, |open, cx| {
                        *open = !*open;
                        cx.notify();
                    });
                })
                .child(Icon::new(if open { IconName::ChevronDown } else { IconName::ChevronRight }).xsmall().text_color(p.text.muted.hsla()))
                .child(div().flex_1().text_size(px(t.sm)).font_weight(FontWeight::SEMIBOLD).text_color(p.text.secondary.hsla()).child(section.title))
                .children(section.badge);
            v_flex().border_b_1().border_color(p.border.subtle.hsla()).child(header).when(open, |this| this.child(v_flex().px(px(s.md)).pb(px(s.md)).gap(px(s.xs)).children(section.children)))
        });
        v_flex()
            .id(self.id)
            .size_full()
            .bg(p.bg.panel.hsla())
            .text_color(p.text.primary.hsla())
            .text_size(px(t.md))
            .child(
                h_flex()
                    .flex_none()
                    .h(px(44.))
                    .px(px(s.md))
                    .border_b_1()
                    .border_color(p.border.subtle.hsla())
                    .child(div().flex_1().font_weight(FontWeight::SEMIBOLD).child(self.title))
                    .when_some(self.on_close, |this, handler| this.child(IconButton::new("inspector-close", IconName::Close, "Close").on_click(move |event, window, cx| handler(event, window, cx)))),
            )
            .child(ScrollArea::new("inspector-sections").children(sections))
    }
}
