//! Image bytes nobody vouches for, made into one still picture: the first frame of a GIF or a
//! WebP, and an SVG that reaches no file. GPUI's own loaders keep every frame, and their SVG
//! parser opens the paths an `<image>` names.

use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use gpui_kit::{DevicePixels, ImageFormat, RenderImage, SMOOTH_SVG_SCALE_FACTOR, SvgRenderer, SvgSize, size};
use image::codecs::webp::WebPDecoder;
use image::{DynamicImage, Frame, ImageDecoder, ImageReader, Limits, Rgba, imageops};

/// What a decoder may take, its output and its own buffers.
const DECODE_BYTES_MAX: u64 = 512 << 20;
/// All the images inside one SVG.
const SVG_PIXELS_MAX: u64 = 16_000_000;

/// How large a picture may be.
#[derive(Clone, Copy)]
pub(crate) struct Caps {
    /// The file's own pixels, known before any is decoded.
    pub pixels: u64,
    /// A wider one is made this wide.
    pub width: u32,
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

/// Decodes `bytes` into a picture of one frame (any thread).
pub(crate) fn still(format: ImageFormat, bytes: &[u8], svg: &SvgRenderer, caps: Caps) -> Result<Arc<RenderImage>, String> {
    let fails = |why: image::ImageError| format!("Can't display this image: {why}");
    let kind = match format {
        ImageFormat::Svg => return still_svg(bytes, svg, caps),
        ImageFormat::Webp => {
            let mut decoder = WebPDecoder::new(Cursor::new(bytes)).map_err(fails)?;
            if decoder.has_animation() {
                let _ = decoder.set_background_color(Rgba([0; 4]));
            }
            return first_frame(decoder, caps);
        }
        ImageFormat::Png => image::ImageFormat::Png,
        ImageFormat::Jpeg => image::ImageFormat::Jpeg,
        ImageFormat::Gif => image::ImageFormat::Gif,
        ImageFormat::Bmp => image::ImageFormat::Bmp,
        _ => return Err("This file is not an image that can be shown.".into()),
    };
    if let Some((w, h)) = header_size(format, bytes) {
        fits(w, h, caps)?;
    }
    first_frame(ImageReader::with_format(Cursor::new(bytes), kind).into_decoder().map_err(fails)?, caps)
}

fn fits(w: u32, h: u32, caps: Caps) -> Result<(), String> {
    if u64::from(w) * u64::from(h) > caps.pixels { Err(format!("This image is too large to show ({w} × {h} px).")) } else { Ok(()) }
}

/// The size in a PNG's, GIF's or BMP's header, for a file whose header the decoder refuses.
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

/// The decoder's image; of an animation that is its first frame, and no other is decoded.
fn first_frame(mut decoder: impl ImageDecoder, caps: Caps) -> Result<Arc<RenderImage>, String> {
    let fails = |why: image::ImageError| format!("Can't display this image: {why}");
    let (w, h) = decoder.dimensions();
    fits(w, h, caps)?;
    let mut limits = Limits::default();
    limits.max_alloc = Some(DECODE_BYTES_MAX);
    limits.reserve(decoder.total_bytes()).map_err(fails)?;
    decoder.set_limits(limits).map_err(fails)?;
    let turned = decoder.orientation().map_err(fails)?;
    let mut image = DynamicImage::from_decoder(decoder).map_err(fails)?;
    image.apply_orientation(turned);
    if image.width() > caps.width {
        let high = u64::from(image.height()) * u64::from(caps.width) / u64::from(image.width());
        image = image.resize_exact(caps.width, (high as u32).max(1), imageops::FilterType::Triangle);
    }
    let mut data = image.into_rgba8();
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2); // GPUI's are BGRA
    }
    Ok(Arc::new(RenderImage::new(vec![Frame::new(data)])))
}

// ---- SVG ----

fn still_svg(bytes: &[u8], svg: &SvgRenderer, caps: Caps) -> Result<Arc<RenderImage>, String> {
    let fails = |why: usvg::Error| format!("Can't display this image: {why}");
    let tree = svg_tree(bytes)?;
    let (w, h) = (tree.size().width(), tree.size().height());
    // GPUI draws what was parsed here, written out again: shapes and inline images, no path
    let parsed = svg.parse_svg(tree.to_string(&usvg::WriteOptions::default()).as_bytes()).map_err(fails)?;
    // drawn larger than its own size, to be sharp; GPUI draws no side over 8192
    let scale = SMOOTH_SVG_SCALE_FACTOR.min(caps.width as f32 / w);
    if scale < SMOOTH_SVG_SCALE_FACTOR {
        svg.render_parsed(&parsed, SvgSize::Size(size(DevicePixels(caps.width as i32), DevicePixels((h * scale).ceil() as i32)))).map_err(fails)
    } else {
        svg.render_parsed(&parsed, 1.).map_err(fails)
    }
}

/// An SVG with nothing in it from outside its own text. No entities: they only make a small file
/// a large one. Gzip is not opened either (it is not UTF-8), for the same reason.
fn svg_tree(bytes: &[u8]) -> Result<usvg::Tree, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Can't display this image: it is not UTF-8 text.")?;
    if text.contains("<!ENTITY") {
        return Err("Can't display this image: it defines entities.".into());
    }
    let left = AtomicU64::new(SVG_PIXELS_MAX);
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            // a path or an address: never opened
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(move |_, data, options| inline_image(data, options, &left)),
        },
        font_resolver: system_fonts(),
        ..Default::default()
    };
    usvg::Tree::from_str(text, &options).map_err(|why| format!("Can't display this image: {why}"))
}

/// A `data:` image inside an SVG, while there are pixels `left` for it.
fn inline_image(data: Arc<Vec<u8>>, options: &usvg::Options, left: &AtomicU64) -> Option<usvg::ImageKind> {
    let format = image_format("", &data);
    let (kind, reads): (fn(_) -> _, _) = match format {
        Some(ImageFormat::Png) => (usvg::ImageKind::PNG, image::ImageFormat::Png),
        Some(ImageFormat::Jpeg) => (usvg::ImageKind::JPEG, image::ImageFormat::Jpeg),
        Some(ImageFormat::Gif) => (usvg::ImageKind::GIF, image::ImageFormat::Gif),
        Some(ImageFormat::Webp) => (usvg::ImageKind::WEBP, image::ImageFormat::WebP),
        // an SVG in the SVG, under the same rules
        _ => {
            let text = std::str::from_utf8(&data).ok().filter(|t| !t.contains("<!ENTITY"))?;
            return usvg::Tree::from_data_nested(text.as_bytes(), options).ok().map(usvg::ImageKind::SVG);
        }
    };
    let (w, h) = ImageReader::with_format(Cursor::new(&data[..]), reads).into_dimensions().ok()?;
    let pixels = u64::from(w) * u64::from(h);
    left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(pixels)).ok()?;
    Some(kind(data))
}

/// The system's fonts, read when the first text needs one.
fn system_fonts() -> usvg::FontResolver<'static> {
    static FONTS: LazyLock<Arc<usvg::fontdb::Database>> = LazyLock::new(|| {
        let mut fonts = usvg::fontdb::Database::new();
        fonts.load_system_fonts();
        Arc::new(fonts)
    });
    let select = usvg::FontResolver::default_font_selector();
    usvg::FontResolver {
        select_font: Box::new(move |font, fonts| {
            if fonts.is_empty() {
                *fonts = FONTS.clone();
            }
            // "system-ui" and the like are no font's name
            select(font, fonts)
                .or_else(|| fonts.query(&usvg::fontdb::Query { families: &[usvg::fontdb::Family::SansSerif], ..Default::default() }))
                .or_else(|| fonts.faces().next().map(|face| face.id))
        }),
        select_fallback: usvg::FontResolver::default_fallback_selector(),
    }
}
