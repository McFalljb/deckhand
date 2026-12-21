//! An image file: decoded on a worker (PNG, JPEG, GIF, WebP, BMP, SVG), over a checkerboard, fitted
//! to the pane or at a zoom, dragged about, with its size under it (src/image_view.odin is the Odin
//! window's).

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::{ActiveTheme as _, Selectable as _, Sizable as _, h_flex, v_flex};
use gpui_kit::prelude::*;
use gpui_kit::{
    App, Bounds, Context, DevicePixels, FocusHandle, Focusable, Image, ImageFormat, MouseButton, MouseDownEvent, MouseMoveEvent, ObjectFit, PinchEvent, Pixels, Point, RenderImage,
    SMOOTH_SVG_SCALE_FACTOR, ScrollEvent, SharedString, Size, SvgRenderer, Task, Window, canvas, checkerboard, div, img, point, px, size,
};

/// src/core/image_file.odin's caps.
const FILE_MAX: u64 = 64 << 20;
const PIXELS_MAX: u64 = 100_000_000;
const ZOOM_MIN: f32 = 0.05;
const ZOOM_MAX: f32 = 32.;
const ZOOM_STEP: f32 = 1.25;
const CHECK: f32 = 8.;

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Zoom {
    /// The whole image in the pane, never larger than its own size.
    #[default]
    Fit,
    /// Points per image pixel.
    Scale(f32),
}

/// Where the image is in its pane. Plain numbers: no window.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ImagePlace {
    pub zoom: Zoom,
    /// The image's centre from the pane's.
    pub pan: Point<Pixels>,
}

impl ImagePlace {
    pub fn scale(&self, image: Size<Pixels>, pane: Size<Pixels>) -> f32 {
        match self.zoom {
            Zoom::Scale(scale) => scale,
            Zoom::Fit if image.width <= px(0.) || image.height <= px(0.) => 1.,
            Zoom::Fit => (pane.width / image.width).min(pane.height / image.height).clamp(f32::MIN_POSITIVE, 1.),
        }
    }

    /// The image's rect, from the pane's corner.
    pub fn bounds(&self, image: Size<Pixels>, pane: Size<Pixels>) -> Bounds<Pixels> {
        let scale = self.scale(image, pane);
        let shown = image.map(|side| side * scale);
        let origin = point((pane.width - shown.width) / 2. + self.pan.x, (pane.height - shown.height) / 2. + self.pan.y);
        Bounds { origin, size: shown }
    }

    /// Zooms by `factor`; the image's point under `at` (from the pane's corner) stays there.
    pub fn zoom_by(&mut self, factor: f32, at: Point<Pixels>, image: Size<Pixels>, pane: Size<Pixels>) {
        let was = self.scale(image, pane);
        let scale = (was * factor).clamp(ZOOM_MIN.min(was), ZOOM_MAX);
        let from_centre = point(at.x - pane.width / 2., at.y - pane.height / 2.);
        let ratio = scale / was;
        self.pan = point(from_centre.x - (from_centre.x - self.pan.x) * ratio, from_centre.y - (from_centre.y - self.pan.y) * ratio);
        self.zoom = Zoom::Scale(scale);
        self.clamp(image, pane);
    }

    pub fn pan_by(&mut self, by: Point<Pixels>, image: Size<Pixels>, pane: Size<Pixels>) {
        self.pan += by;
        self.clamp(image, pane);
    }

    /// A side that fits is centred; a longer one never leaves a gap at an edge.
    fn clamp(&mut self, image: Size<Pixels>, pane: Size<Pixels>) {
        let scale = self.scale(image, pane);
        let side = |pan: Pixels, image: Pixels, pane: Pixels| {
            let room = ((image * scale - pane) / 2.).max(px(0.));
            pan.clamp(-room, room)
        };
        self.pan = point(side(self.pan.x, image.width, pane.width), side(self.pan.y, image.height, pane.height));
    }
}

/// What the first bytes are; an SVG has none to go by, so its name says.
pub fn image_format(name: &str, bytes: &[u8]) -> Option<ImageFormat> {
    match bytes {
        [0x89, b'P', b'N', b'G', b'\r', b'\n', 0x1a, b'\n', ..] => Some(ImageFormat::Png),
        [0xff, 0xd8, 0xff, ..] => Some(ImageFormat::Jpeg),
        [b'G', b'I', b'F', b'8', b'7' | b'9', b'a', ..] => Some(ImageFormat::Gif),
        [b'R', b'I', b'F', b'F', _, _, _, _, b'W', b'E', b'B', b'P', ..] => Some(ImageFormat::Webp),
        [b'B', b'M', ..] if bytes.len() >= 14 => Some(ImageFormat::Bmp),
        _ if name.to_ascii_lowercase().ends_with(".svg") => Some(ImageFormat::Svg),
        _ => None,
    }
}

fn format_name(format: ImageFormat) -> &'static str {
    match format {
        ImageFormat::Png => "PNG",
        ImageFormat::Jpeg => "JPEG",
        ImageFormat::Gif => "GIF",
        ImageFormat::Webp => "WebP",
        ImageFormat::Bmp => "BMP",
        ImageFormat::Svg => "SVG",
        _ => "Image",
    }
}

/// 512 B, 3.4 KB, 12.0 MB.
pub fn size_text(bytes: u64) -> String {
    match bytes {
        0..1024 => format!("{bytes} B"),
        1024..0x10_0000 => format!("{:.1} KB", bytes as f64 / 1024.),
        _ => format!("{:.1} MB", bytes as f64 / 0x10_0000 as f64),
    }
}

/// A decoded image and what the bar says of it.
#[derive(Clone, Debug)]
pub struct Picture {
    pub format: ImageFormat,
    pub image: Arc<RenderImage>,
    /// In its own pixels.
    pub width: u32,
    pub height: u32,
    /// Of the file.
    pub bytes: u64,
}

impl Picture {
    /// Decodes a file's bytes (any thread).
    pub fn decode(name: &str, bytes: Vec<u8>, svg: SvgRenderer) -> Result<Picture, String> {
        let len = bytes.len() as u64;
        if len > FILE_MAX {
            return Err(format!("This image is too large to show ({}).", size_text(len)));
        }
        let format = image_format(name, &bytes).ok_or("This file is not an image that can be shown.")?;
        if let Some((w, h)) = header_size(format, &bytes)
            && u64::from(w) * u64::from(h) > PIXELS_MAX
        {
            return Err(format!("This image is too large to show ({w} × {h} px)."));
        }
        let image = Image::from_bytes(format, bytes).to_image_data(svg).map_err(|why| format!("Can't display this image: {why}"))?;
        let drawn = image.size(0);
        // an SVG is drawn larger than its own size, to be sharp
        let sharp = if format == ImageFormat::Svg { SMOOTH_SVG_SCALE_FACTOR } else { 1. };
        let own = |side: DevicePixels| (side.0 as f32 / sharp).round() as u32;
        let (width, height) = (own(drawn.width), own(drawn.height));
        if width == 0 || height == 0 {
            return Err("Can't display this image: it is empty.".into());
        }
        Ok(Picture { format, image, width, height, bytes: len })
    }

    fn side(&self) -> Size<Pixels> {
        size(px(self.width as f32), px(self.height as f32))
    }
}

/// The size in a PNG's, GIF's or BMP's header, before anything is decoded. The rest is bounded by
/// the decoder (512 MiB of pixels).
fn header_size(format: ImageFormat, b: &[u8]) -> Option<(u32, u32)> {
    let be = |at: usize| Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?));
    let le = |at: usize| Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?));
    match format {
        ImageFormat::Png => Some((be(16)?, be(20)?)),
        ImageFormat::Gif => {
            let both = le(6)?;
            Some((both & 0xffff, both >> 16))
        }
        ImageFormat::Bmp => Some((le(18)?, le(22)?.cast_signed().unsigned_abs())),
        _ => None,
    }
}

enum Load {
    Loading,
    Shown(Picture),
    Failed(SharedString),
}

pub struct ImageView {
    name: String,
    load: Load,
    place: ImagePlace,
    /// The pane as last drawn, in the window.
    pane: Bounds<Pixels>,
    drag: Option<Point<Pixels>>,
    focus: FocusHandle,
    task: Option<Task<()>>,
}

impl ImageView {
    /// The image file at `path`, read and decoded on a worker.
    pub fn open(path: impl Into<PathBuf>, cx: &mut Context<Self>) -> Self {
        let path = path.into();
        let mut this = Self::empty(path.to_string_lossy().into_owned(), cx);
        this.load_from(cx, move || {
            let file = std::fs::File::open(&path).map_err(|why| why.to_string())?;
            let about = file.metadata().map_err(|why| why.to_string())?;
            if !about.is_file() {
                return Err("This is not a file.".into());
            }
            if about.len() > FILE_MAX {
                return Err(format!("This image is too large to show ({}).", size_text(about.len())));
            }
            let mut bytes = Vec::with_capacity(about.len() as usize);
            std::io::Read::read_to_end(&mut std::io::Read::take(file, FILE_MAX + 1), &mut bytes).map_err(|why| why.to_string())?;
            Ok(bytes)
        });
        this
    }

    /// An image whose bytes the caller has (another machine's file); `name` only tells an SVG.
    pub fn from_bytes(name: impl Into<String>, bytes: Vec<u8>, cx: &mut Context<Self>) -> Self {
        let mut this = Self::empty(name.into(), cx);
        this.load_from(cx, move || Ok(bytes));
        this
    }

    /// The file changed: its new bytes, at the zoom and place of the old.
    pub fn set_bytes(&mut self, bytes: Vec<u8>, cx: &mut Context<Self>) {
        self.load_from(cx, move || Ok(bytes));
    }

    fn empty(name: String, cx: &mut Context<Self>) -> Self {
        cx.on_release(|this, cx| {
            if let Load::Shown(p) = &this.load {
                cx.drop_image(p.image.clone(), None);
            }
        })
        .detach();
        Self { name, load: Load::Loading, place: ImagePlace::default(), pane: Bounds::default(), drag: None, focus: cx.focus_handle(), task: None }
    }

    fn load_from(&mut self, cx: &mut Context<Self>, read: impl FnOnce() -> Result<Vec<u8>, String> + Send + 'static) {
        let (name, svg) = (self.name.clone(), cx.svg_renderer());
        let decoded = cx.background_executor().spawn(async move { Picture::decode(&name, read()?, svg) });
        self.task = Some(cx.spawn(async move |this, cx| {
            let decoded = decoded.await;
            let _ = this.update(cx, |this, cx| {
                let new = match decoded {
                    Ok(picture) => Load::Shown(picture),
                    Err(why) => Load::Failed(why.into()),
                };
                if let Load::Shown(old) = std::mem::replace(&mut this.load, new) {
                    cx.drop_image(old.image, None);
                }
                cx.notify();
            });
        }));
    }

    pub fn picture(&self) -> Option<&Picture> {
        if let Load::Shown(p) = &self.load { Some(p) } else { None }
    }

    pub fn error(&self) -> Option<&str> {
        if let Load::Failed(why) = &self.load { Some(why) } else { None }
    }

    pub fn place(&self) -> ImagePlace {
        self.place
    }

    /// Points per image pixel, as drawn.
    pub fn scale(&self) -> f32 {
        self.picture().map_or(1., |p| self.place.scale(p.side(), self.pane.size))
    }

    pub fn fit(&mut self, cx: &mut Context<Self>) {
        self.place = ImagePlace::default();
        cx.notify();
    }

    pub fn actual_size(&mut self, cx: &mut Context<Self>) {
        self.zoom_at(1. / self.scale(), self.pane.center(), cx);
    }

    pub fn zoom_in(&mut self, cx: &mut Context<Self>) {
        self.zoom_at(ZOOM_STEP, self.pane.center(), cx);
    }

    pub fn zoom_out(&mut self, cx: &mut Context<Self>) {
        self.zoom_at(1. / ZOOM_STEP, self.pane.center(), cx);
    }

    /// `at`: in the window.
    fn zoom_at(&mut self, factor: f32, at: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(image) = self.picture().map(Picture::side) else { return };
        self.place.zoom_by(factor, at - self.pane.origin, image, self.pane.size);
        cx.notify();
    }

    fn pan_by(&mut self, by: Point<Pixels>, cx: &mut Context<Self>) {
        let Some(image) = self.picture().map(Picture::side) else { return };
        self.place.pan_by(by, image, self.pane.size);
        cx.notify();
    }

    /// "PNG · 640 × 480 px · 12.3 KB"
    pub fn caption(&self) -> Option<String> {
        let p = self.picture()?;
        Some(format!("{} · {} × {} px · {}", format_name(p.format), p.width, p.height, size_text(p.bytes)))
    }

    fn bar(&self, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let zoom = self.place.zoom;
        h_flex()
            .w_full()
            .px_3()
            .py_1()
            .gap_1()
            .text_sm()
            .border_t_1()
            .border_color(cx.theme().border)
            .child(div().flex_1().min_w_0().truncate().text_color(cx.theme().muted_foreground).children(self.caption()))
            .child(Button::new("zoom-out").xsmall().ghost().label("−").tooltip("Zoom out").on_click(cx.listener(|this, _, _, cx| this.zoom_out(cx))))
            .child(div().w(px(48.)).text_center().child(format!("{}%", (self.scale() * 100.).round())))
            .child(Button::new("zoom-in").xsmall().ghost().label("+").tooltip("Zoom in").on_click(cx.listener(|this, _, _, cx| this.zoom_in(cx))))
            .child(Button::new("zoom-fit").xsmall().ghost().label("Fit").selected(zoom == Zoom::Fit).on_click(cx.listener(|this, _, _, cx| this.fit(cx))))
            .child(Button::new("zoom-actual").xsmall().ghost().label("100%").selected(zoom == Zoom::Scale(1.)).on_click(cx.listener(|this, _, _, cx| this.actual_size(cx))))
    }
}

impl Focusable for ImageView {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for ImageView {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let root = v_flex().size_full().bg(cx.theme().background).track_focus(&self.focus);
        let picture = match &self.load {
            Load::Shown(picture) => picture,
            Load::Loading => return root,
            Load::Failed(why) => return root.items_center().justify_center().p_4().text_color(cx.theme().muted_foreground).child(why.clone()),
        };
        let at = self.place.bounds(picture.side(), self.pane.size);
        let check = checkerboard(cx.theme().muted_foreground.opacity(0.18), CHECK);
        let measured = cx.entity().downgrade();
        let pane = div()
            .id("image-pane")
            .flex_1()
            .min_h_0()
            .w_full()
            .relative()
            .overflow_hidden()
            .child(
                // the pane's size decides the fit: known at the first layout, and after each resize
                canvas(
                    move |bounds, window, cx| {
                        let _ = measured.update(cx, |this, _| {
                            if this.pane != bounds {
                                this.pane = bounds;
                                let measured = measured.clone();
                                window.on_next_frame(move |_, cx| {
                                    let _ = measured.update(cx, |this, cx| this.pan_by(Point::default(), cx));
                                });
                            }
                        });
                    },
                    |_, _, _, _| {},
                )
                .absolute()
                .size_full(),
            )
            .child(div().absolute().left(at.origin.x).top(at.origin.y).w(at.size.width).h(at.size.height).bg(check).child(img(picture.image.clone()).size_full().object_fit(ObjectFit::Fill)))
            .on_scroll(cx.listener(|this, event: &ScrollEvent, window, cx| {
                let by = event.delta.pixel_delta(window.line_height());
                if event.modifiers.platform || event.modifiers.control {
                    this.zoom_at((f32::from(by.y) * 0.01).exp(), event.position, cx);
                } else {
                    this.pan_by(by, cx);
                }
            }))
            .on_pinch(cx.listener(|this, event: &PinchEvent, _, cx| this.zoom_at(1. + event.delta, event.position, cx)))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, event: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    if event.click_count == 2 {
                        if this.place.zoom == Zoom::Fit { this.zoom_at(1. / this.scale(), event.position, cx) } else { this.fit(cx) }
                    } else {
                        this.drag = Some(event.position);
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, event: &MouseMoveEvent, _, cx| match this.drag {
                Some(from) if event.pressed_button == Some(MouseButton::Left) => {
                    this.drag = Some(event.position);
                    this.pan_by(event.position - from, cx);
                }
                _ => this.drag = None,
            }));
        root.child(pane).child(self.bar(cx))
    }
}
