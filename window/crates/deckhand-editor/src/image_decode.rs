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
/// All the images inside one SVG, each as often as it is shown: their pixels, and their files' bytes.
const SVG_PIXELS_MAX: u64 = 16_000_000;
const SVG_IMAGES_MAX: u64 = 32 << 20;
/// An SVG as it is written out for GPUI.
const SVG_TEXT_MAX: usize = 64 << 20;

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
    let parsed = svg.parse_svg(svg_text(&tree)?.as_bytes()).map_err(fails)?;
    // drawn larger than its own size, to be sharp; GPUI draws no side over 8192
    let scale = SMOOTH_SVG_SCALE_FACTOR.min(caps.width as f32 / w);
    if scale < SMOOTH_SVG_SCALE_FACTOR {
        svg.render_parsed(&parsed, SvgSize::Size(size(DevicePixels(caps.width as i32), DevicePixels((h * scale).ceil() as i32)))).map_err(fails)
    } else {
        svg.render_parsed(&parsed, 1.).map_err(fails)
    }
}

/// The SVG written out, unless what it repeats makes it too large.
fn svg_text(tree: &usvg::Tree) -> Result<String, String> {
    let text = tree.to_string(&usvg::WriteOptions::default());
    if text.len() > SVG_TEXT_MAX { Err("This image is too large to show.".into()) } else { Ok(text) }
}

/// An SVG with nothing in it from outside its own text. No entities: they only make a small file
/// a large one. Gzip is not opened either (it is not UTF-8), for the same reason.
fn svg_tree(bytes: &[u8]) -> Result<usvg::Tree, String> {
    let text = std::str::from_utf8(bytes).map_err(|_| "Can't display this image: it is not UTF-8 text.")?;
    if text.contains("<!ENTITY") {
        return Err("Can't display this image: it defines entities.".into());
    }
    let (pixels, bytes) = (AtomicU64::new(SVG_PIXELS_MAX), AtomicU64::new(SVG_IMAGES_MAX));
    let options = usvg::Options {
        image_href_resolver: usvg::ImageHrefResolver {
            // a path or an address: never opened
            resolve_string: Box::new(|_, _| None),
            resolve_data: Box::new(move |_, data, _| inline_image(data, &pixels, &bytes)),
        },
        font_resolver: system_fonts(),
        ..Default::default()
    };
    usvg::Tree::from_str(text, &options).map_err(|why| format!("Can't display this image: {why}"))
}

/// A `data:` image inside an SVG, while there are `pixels` and `bytes` left for it. By its bytes a
/// picture, whatever type it is said to be: never another SVG, which could show others in turn, each
/// many times over.
fn inline_image(data: Arc<Vec<u8>>, pixels: &AtomicU64, bytes: &AtomicU64) -> Option<usvg::ImageKind> {
    let take = |left: &AtomicU64, n: u64| left.fetch_update(Ordering::Relaxed, Ordering::Relaxed, |left| left.checked_sub(n)).ok();
    let (kind, reads): (fn(_) -> _, _) = match image_format("", &data) {
        Some(ImageFormat::Png) => (usvg::ImageKind::PNG, image::ImageFormat::Png),
        Some(ImageFormat::Jpeg) => (usvg::ImageKind::JPEG, image::ImageFormat::Jpeg),
        Some(ImageFormat::Gif) => (usvg::ImageKind::GIF, image::ImageFormat::Gif),
        Some(ImageFormat::Webp) => (usvg::ImageKind::WEBP, image::ImageFormat::WebP),
        _ => return None,
    };
    let (w, h) = ImageReader::with_format(Cursor::new(&data[..]), reads).into_dimensions().ok()?;
    take(pixels, u64::from(w) * u64::from(h))?;
    take(bytes, data.len() as u64)?;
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::*;

    const HEAD: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="9" height="9">"#;

    /// Each SVG shows the one in it eight times over: a few kilobytes that would be 8^7 shapes.
    #[test]
    fn an_svg_in_an_svg_is_not_opened() {
        for mime in ["image/svg+xml", "IMAGE/SVG+XML", "image/svg%2Bxml", "image/svg+xml;charset=utf-8", "text/plain", "image/png", ""] {
            let mut svg = format!(r##"{HEAD}<rect width="9" height="9" fill="#f00"/></svg>"##);
            for _ in 0..7 {
                let inside: String = svg.chars().map(|c| if "%<>#\"".contains(c) { format!("%{:02x}", c as u32) } else { c.into() }).collect();
                let again = r##"<use href="#a"/>"##.repeat(7);
                svg = format!(r##"{HEAD}<image id="a" href="data:{mime},{inside}" width="9" height="9"/>{again}</svg>"##);
            }
            let start = Instant::now();
            let written = svg_text(&svg_tree(svg.as_bytes()).unwrap()).unwrap();
            assert!(written.len() < 1000 && !written.contains("image"), "{mime}: {} bytes from {}", written.len(), svg.len());
            assert!(start.elapsed() < Duration::from_secs(2), "{mime}: {:?}", start.elapsed());
        }
    }

    /// What `<use>` repeats is written out each time.
    #[test]
    fn an_svg_that_grows_too_large_is_refused() {
        // one pixel, and a megabyte after it that no decoder looks at
        let mut png = Vec::new();
        image::GrayImage::new(1, 1).write_to(&mut Cursor::new(&mut png), image::ImageFormat::Png).unwrap();
        let mut data: String = png.iter().map(|b| format!("%{b:02x}")).collect();
        data.push_str(&"x".repeat(1 << 20));
        let image = format!(r##"{HEAD}<image id="a" href="data:image/png,{data}"/>{}</svg>"##, r##"<use href="#a"/>"##.repeat(100));
        let written = svg_text(&svg_tree(image.as_bytes()).unwrap()).unwrap();
        assert!((1 << 20..SVG_TEXT_MAX).contains(&written.len()), "{}", written.len());

        let path = format!(r##"{HEAD}<path id="a" d="M0 0{}"/>{}</svg>"##, "h1v1".repeat(40_000), r##"<use href="#a"/>"##.repeat(100));
        assert!(svg_text(&svg_tree(path.as_bytes()).unwrap()).unwrap_err().contains("too large"));
    }
}
