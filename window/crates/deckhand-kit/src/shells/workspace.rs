use std::rc::Rc;

use gpui_kit::{
    AnyElement, App, ClickEvent, ElementId, FontWeight, IntoElement, ParentElement, Pixels, RenderOnce, SharedString, Styled, Window,
    component::{
        breadcrumb::{Breadcrumb, BreadcrumbItem},
        h_flex, v_flex,
    },
    div,
    prelude::*,
    px,
};

use crate::{
    primitives::{ClickHandler, pane_frame},
    theme::KitThemeExt as _,
};

/// One step of the path to a page; the last one is the page.
#[derive(Clone)]
pub struct Crumb {
    label: SharedString,
    on_click: Option<ClickHandler>,
}

impl Crumb {
    pub fn new(label: impl Into<SharedString>) -> Self {
        Self { label: label.into(), on_click: None }
    }

    pub fn on_click(mut self, handler: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static) -> Self {
        self.on_click = Some(Rc::new(handler));
        self
    }
}

/// A page: where you are, its modes and actions, the work, and an optional rail on the right.
#[derive(IntoElement)]
pub struct WorkspacePage {
    id: ElementId,
    path: Vec<Crumb>,
    header: Option<AnyElement>,
    status: Option<AnyElement>,
    modes: Option<AnyElement>,
    actions: Vec<AnyElement>,
    rail: Option<(AnyElement, Pixels)>,
    main: Vec<AnyElement>,
}

impl WorkspacePage {
    pub fn new(id: impl Into<ElementId>, path: impl IntoIterator<Item = Crumb>) -> Self {
        Self { id: id.into(), path: path.into_iter().collect(), header: None, status: None, modes: None, actions: Vec::new(), rail: None, main: Vec::new() }
    }

    /// A header of the page's own ([`crate::header_bar`]), in place of the path, the status, the modes and the actions.
    pub fn header(mut self, header: impl IntoElement) -> Self {
        self.header = Some(header.into_any_element());
        self
    }

    /// A [`StatusPill`](crate::StatusPill) after the path.
    pub fn status(mut self, status: impl IntoElement) -> Self {
        self.status = Some(status.into_any_element());
        self
    }

    /// The mode switcher: a [`SegmentedControl`](crate::SegmentedControl).
    pub fn modes(mut self, modes: impl IntoElement) -> Self {
        self.modes = Some(modes.into_any_element());
        self
    }

    pub fn action(mut self, action: impl IntoElement) -> Self {
        self.actions.push(action.into_any_element());
        self
    }

    pub fn right_rail(mut self, rail: impl IntoElement, width: Pixels) -> Self {
        self.rail = Some((rail.into_any_element(), width));
        self
    }
}

impl ParentElement for WorkspacePage {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.main.extend(elements);
    }
}

impl RenderOnce for WorkspacePage {
    fn render(self, _: &mut Window, cx: &mut App) -> impl IntoElement {
        let (p, t, s) = (cx.kit().palette(), cx.kit().typography(), cx.kit().spacing());
        let crumbs = self.path.into_iter().map(|crumb| {
            let item = BreadcrumbItem::new(crumb.label);
            match crumb.on_click {
                Some(handler) => item.on_click(move |event, window, cx| handler(event, window, cx)),
                None => item,
            }
        });
        let header = h_flex()
            .w_full()
            .flex_none()
            .h(px(45.))
            .px(px(s.lg))
            .gap(px(s.md))
            .child(h_flex().flex_1().min_w_0().gap(px(s.sm)).font_weight(FontWeight::MEDIUM).child(Breadcrumb::new().children(crumbs)).children(self.status))
            .children(self.modes)
            .child(h_flex().flex_1().justify_end().gap(px(s.xs)).children(self.actions));
        // A stacked page must hide the previous header, but continue the window tint, not its area's.
        let title = cx.kit().theme.palette(cx.kit().appearance).title_gradient();
        let top = v_flex().flex_none().w_full().bg(title).child(self.header.unwrap_or_else(|| header.into_any_element()));
        let body = h_flex().size_full().bg(p.bg.base.hsla()).child(div().flex_1().min_w_0().h_full().overflow_hidden().children(self.main)).when_some(self.rail, |this, (rail, width)| {
            this.child(div().flex_none().w(width).h_full().overflow_hidden().bg(p.bg.panel.hsla()).border_l_1().border_color(p.border.subtle.hsla()).child(rail))
        });
        v_flex().id(self.id).size_full().bg(p.bg.base.hsla()).text_color(p.text.primary.hsla()).text_size(px(t.md)).child(top).child(pane_frame(body, cx).flex_1())
    }
}
