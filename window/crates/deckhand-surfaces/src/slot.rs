//! A frame ring on screen: [`SurfaceSlot`] is the view's handle on it, [`GpuSurfaceElement`] draws
//! it. The newest frame is picked while painting, as late as a window can.

use std::cell::{Ref, RefCell, RefMut};
use std::rc::Rc;

use gpui_kit::prelude::*;
use gpui_kit::{App, Bounds, ContentMask, Context, Pixels, StyleRefinement, Task, Window, black, canvas, div, fill, point, px, size};

use crate::ring::{Frame, FrameRing, Polled};
use crate::wake::Wake;

/// Where the element is, in whole device pixels: the edges rounded, as the window draws them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SurfaceLayout {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    pub scale: f32,
}

impl SurfaceLayout {
    pub fn of(bounds: Bounds<Pixels>, scale: f32) -> Self {
        let edge = |v: Pixels| (f32::from(v) * scale).round() as i32;
        let (x, y) = (edge(bounds.left()), edge(bounds.top()));
        Self { x, y, width: (edge(bounds.right()) - x).max(0) as u32, height: (edge(bounds.bottom()) - y).max(0) as u32, scale }
    }

    /// A window position in the surface's logical px, from the origin the frame is drawn at.
    pub fn local(&self, position: gpui_kit::Point<Pixels>) -> (f32, f32) {
        (f32::from(position.x) - self.x as f32 / self.scale, f32::from(position.y) - self.y as f32 / self.scale)
    }

    /// `[x, y, w, h]` in device px from the origin, as window bounds.
    pub fn rect(&self, [x, y, w, h]: [f32; 4]) -> Bounds<Pixels> {
        let to = |v: f32| px(v / self.scale);
        Bounds { origin: point(to(self.x as f32 + x), to(self.y as f32 + y)), size: size(to(w), to(h)) }
    }

    /// `[x, y, w, h]` (device px, from the origin) of a frame of `width` x `height` px.
    fn place(&self, fit: SurfaceFit, width: u32, height: u32) -> [f32; 4] {
        let (w, h, pw, ph) = (width as f32, height as f32, self.width as f32, self.height as f32);
        match fit {
            SurfaceFit::Native => [0.0, 0.0, w, h],
            SurfaceFit::Fill => [0.0, 0.0, pw, ph],
            SurfaceFit::Contain => {
                let k = (pw / w).min(ph / h);
                let (w, h) = ((w * k).round(), (h * k).round());
                [((pw - w) / 2.0).round(), ((ph - h) / 2.0).round(), w, h]
            }
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SurfaceFit {
    /// One frame pixel is one screen pixel, from the top left; what is too large is clipped.
    #[default]
    Native,
    /// As large as fits, in its own proportions, centred.
    Contain,
    /// Stretched over the element.
    Fill,
}

struct Slot {
    ring: FrameRing,
    layout: Option<SurfaceLayout>,
}

/// A ring and where it was last laid out. Clones are the same slot.
#[derive(Clone)]
pub struct SurfaceSlot {
    slot: Rc<RefCell<Slot>>,
    wake: Wake,
}

impl SurfaceSlot {
    pub fn new(ring: FrameRing) -> Self {
        Self { slot: Rc::new(RefCell::new(Slot { ring, layout: None })), wake: Wake::new() }
    }

    pub fn ring(&self) -> Ref<'_, FrameRing> {
        Ref::map(self.slot.borrow(), |s| &s.ring)
    }

    pub fn ring_mut(&self) -> RefMut<'_, FrameRing> {
        RefMut::map(self.slot.borrow_mut(), |s| &mut s.ring)
    }

    /// Where the element was last drawn.
    pub fn layout(&self) -> Option<SurfaceLayout> {
        self.slot.borrow().layout
    }

    /// Runs `on_event` whenever something arrived for the ring, and at no other time; what arrived
    /// before this counts too. It decides what becomes of a frame: `cx.notify()` to draw it, or
    /// [`FrameRing::discard`].
    #[must_use = "dropping the task stops it"]
    pub fn watch<V: 'static>(&self, cx: &mut Context<V>, on_event: impl Fn(&mut V, Polled, &mut Context<V>) + 'static) -> Task<()> {
        let (slot, wake) = (Rc::downgrade(&self.slot), self.wake.clone());
        wake.look();
        cx.spawn(async move |view, cx| {
            let mut last = Polled::default();
            loop {
                wake.arrived().await;
                let Some(slot) = slot.upgrade() else { return };
                let done = slot.borrow().ring.done();
                let polled = slot.borrow_mut().ring.poll();
                // the bell rings for every tab
                if polled == last && !polled.frame && slot.borrow().ring.done() == done {
                    continue;
                }
                last = Polled { frame: false, connected: false, rejected: false, ..polled };
                if view.update(cx, |view, cx| on_event(view, polled, cx)).is_err() {
                    return;
                }
            }
        })
    }

    /// An element that draws the ring's newest frame. One per slot in a window's tree.
    pub fn element(&self) -> GpuSurfaceElement {
        GpuSurfaceElement { slot: self.clone(), fit: SurfaceFit::default(), radius: px(0.), opaque: true, dim: 0.0, on_layout: None, style: StyleRefinement::default() }
    }
}

type OnLayout = Box<dyn FnOnce(SurfaceLayout, &mut Window, &mut App)>;

/// Draws a [`SurfaceSlot`]. Size it as any element.
#[derive(IntoElement)]
pub struct GpuSurfaceElement {
    slot: SurfaceSlot,
    fit: SurfaceFit,
    radius: Pixels,
    opaque: bool,
    dim: f32,
    on_layout: Option<OnLayout>,
    style: StyleRefinement,
}

impl GpuSurfaceElement {
    pub fn fit(mut self, fit: SurfaceFit) -> Self {
        self.fit = fit;
        self
    }

    pub fn corner_radius(mut self, radius: impl Into<Pixels>) -> Self {
        self.radius = radius.into();
        self
    }

    /// What is under the frame shows where its alpha says so (premultiplied). By default a frame's
    /// alpha is ignored: engines leave anything there.
    pub fn translucent(mut self) -> Self {
        self.opaque = false;
        self
    }

    /// Darkens the frame: 0 not at all, 1 to black.
    pub fn dim(mut self, dim: f32) -> Self {
        self.dim = dim;
        self
    }

    /// Runs once this frame is drawn if the element's pixels or scale changed since the last one.
    pub fn on_layout(mut self, f: impl FnOnce(SurfaceLayout, &mut Window, &mut App) + 'static) -> Self {
        self.on_layout = Some(Box::new(f));
        self
    }
}

impl Styled for GpuSurfaceElement {
    fn style(&mut self) -> &mut StyleRefinement {
        &mut self.style
    }
}

impl RenderOnce for GpuSurfaceElement {
    fn render(self, _: &mut Window, _: &mut App) -> impl IntoElement {
        let Self { slot, fit, radius, opaque, dim, on_layout, style } = self;
        let measured = slot.clone();
        let mut outer = div().overflow_hidden().rounded(radius);
        outer.style().refine(&style);
        outer.child(
            canvas(
                move |bounds, window, cx| {
                    let layout = SurfaceLayout::of(bounds, window.scale_factor());
                    if measured.slot.borrow_mut().layout.replace(layout) != Some(layout)
                        && let Some(on_layout) = on_layout
                    {
                        window.defer(cx, move |window, cx| on_layout(layout, window, cx));
                    }
                    layout
                },
                move |bounds, layout, window, _| paint(&slot, layout, bounds, (fit, opaque, dim), window),
            )
            .size_full(),
        )
    }
}

fn paint(slot: &SurfaceSlot, layout: SurfaceLayout, bounds: Bounds<Pixels>, (fit, opaque, dim): (SurfaceFit, bool, f32), window: &mut Window) {
    let mut ring = slot.ring_mut();
    let Some((buffer, frame)) = ring.present() else { return };
    let placed = layout.place(fit, frame.width, frame.height);
    let visible = layout.rect(placed);
    let whole = whole_slot(&frame, buffer, placed);
    window.with_content_mask(Some(ContentMask { bounds: visible.intersect(&bounds) }), |window| {
        if opaque {
            window.paint_quad(fill(visible, black()));
        }
        buffer.paint(layout.rect(whole), window);
        if dim > 0.0 {
            window.paint_quad(fill(visible, black().opacity(dim)));
        }
    });
}

/// Where the whole slot goes when its frame, which may be smaller, is drawn at `placed`.
fn whole_slot(frame: &Frame, buffer: &crate::PixelBuffer, [x, y, w, h]: [f32; 4]) -> [f32; 4] {
    let (sw, sh) = buffer.size();
    [x, y, w * sw as f32 / frame.width as f32, h * sh as f32 / frame.height as f32]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bounds(x: f32, y: f32, w: f32, h: f32) -> Bounds<Pixels> {
        Bounds { origin: point(px(x), px(y)), size: size(px(w), px(h)) }
    }

    // src/app_tab.odin's app_snap: the ring's size, the frame's place and the pointer's origin all
    // come from the same rounded edges, so panes side by side share theirs.
    #[test]
    fn edges_are_rounded_not_sizes() {
        let left = SurfaceLayout::of(bounds(10.25, 0.0, 100.0, 50.0), 2.0);
        assert_eq!((left.x, left.width, left.height), (21, 200, 100)); // 20.5 → 21, 220.5 → 221
        for split in 0..40 {
            let at = 100.0 + split as f32 * 0.13;
            for scale in [1.0, 1.5, 2.0] {
                let (a, b) = (SurfaceLayout::of(bounds(0.0, 0.0, at, 10.0), scale), SurfaceLayout::of(bounds(at, 0.0, 300.0 - at, 10.0), scale));
                assert_eq!(a.x + a.width as i32, b.x);
                assert_eq!(a.width + b.width, (300.0 * scale) as u32);
            }
        }
        assert_eq!(SurfaceLayout::of(bounds(5.0, 5.0, -1.0, 0.0), 1.0).width, 0);
    }

    #[test]
    fn a_pointer_is_measured_from_the_drawn_origin() {
        let l = SurfaceLayout::of(bounds(10.3, 20.0, 100.0, 50.0), 2.0); // drawn at 21 px = 10.5
        assert_eq!(l.local(point(px(10.5), px(21.0))), (0.0, 1.0));
    }

    #[test]
    fn frames_are_placed_on_whole_pixels() {
        let l = SurfaceLayout { x: 0, y: 0, width: 301, height: 200, scale: 1.0 };
        assert_eq!(l.place(SurfaceFit::Native, 640, 480), [0.0, 0.0, 640.0, 480.0]);
        assert_eq!(l.place(SurfaceFit::Fill, 640, 480), [0.0, 0.0, 301.0, 200.0]);
        assert_eq!(l.place(SurfaceFit::Contain, 100, 100), [51.0, 0.0, 200.0, 200.0]);
        assert_eq!(l.place(SurfaceFit::Contain, 602, 100), [0.0, 75.0, 301.0, 50.0]);
    }
}
