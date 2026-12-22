//! Atlas and the Dry Docks are known by their colour: violet, and green. A place says which it is once,
//! with an [`AreaScope`] around it, and what the kit draws in it follows: primary buttons, chosen rows and
//! tabs, accent badges and icons, and the header ([`header_bar`]), which gets a tint.

use gpui_kit::{
    AnyElement, App, Bounds, Div, Element, ElementId, GlobalElementId, InspectorElementId, IntoElement, LayoutId, ParentElement, Pixels, StyleRefinement, Styled, Window, component::h_flex, div,
};

use crate::theme::{Area, Color, KitThemeExt as _, enter_area};

/// A column that is drawn, with all that is in it, in the colours of an [`Area`], or of none. What it opens
/// over the window (a dropdown's list, a tooltip) is not in it.
pub struct AreaScope {
    area: Option<Area>,
    column: Div,
}

impl AreaScope {
    pub fn new(area: Option<Area>) -> Self {
        Self { area, column: div().flex().flex_col() }
    }
}

impl Styled for AreaScope {
    fn style(&mut self) -> &mut StyleRefinement {
        self.column.style()
    }
}

impl ParentElement for AreaScope {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.column.extend(elements);
    }
}

impl IntoElement for AreaScope {
    type Element = Scoped;

    fn into_element(self) -> Scoped {
        Scoped { area: self.area, child: self.column.into_any_element() }
    }
}

/// [`AreaScope`] as it is drawn: each step of a draw is done in the area, for what is made on the way.
pub struct Scoped {
    area: Option<Area>,
    child: AnyElement,
}

impl Scoped {
    fn within<R>(&mut self, window: &mut Window, cx: &mut App, step: impl FnOnce(&mut AnyElement, &mut Window, &mut App) -> R) -> R {
        let was = enter_area(self.area, cx);
        let done = step(&mut self.child, window, cx);
        enter_area(was, cx);
        done
    }
}

impl Element for Scoped {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, window: &mut Window, cx: &mut App) -> (LayoutId, ()) {
        (self.within(window, cx, |child, window, cx| child.request_layout(window, cx)), ())
    }

    fn prepaint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), window: &mut Window, cx: &mut App) {
        self.within(window, cx, |child, window, cx| child.prepaint(window, cx));
    }

    fn paint(&mut self, _: Option<&GlobalElementId>, _: Option<&InspectorElementId>, _: Bounds<Pixels>, _: &mut (), _: &mut (), window: &mut Window, cx: &mut App) {
        self.within(window, cx, |child, window, cx| child.paint(window, cx));
    }
}

/// The bar at the top of a place, with a line under it: a row, on `ground` or, in an [`Area`], on the area's
/// tint. Its height and its insets are the caller's.
pub fn header_bar(ground: Option<Color>, cx: &App) -> Div {
    let kit = cx.kit();
    let (ground, line) = kit.area().map_or((ground, kit.palette().border.subtle), |own| (Some(own.band), own.line));
    let this = h_flex().flex_none().w_full().border_b_1().border_color(line.hsla());
    match ground {
        Some(ground) => this.bg(ground.hsla()),
        None => this,
    }
}
