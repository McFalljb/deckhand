//! Image bytes nobody vouches for, made into one still picture: the first frame of a GIF or a
//! WebP, and an SVG that reaches no file. GPUI's own loaders keep every frame, and their SVG
//! parser opens the paths an `<image>` names.

use std::collections::HashMap;
use std::fmt::{self, Write as _};
use std::io::Cursor;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock};

use gpui_kit::{DevicePixels, ImageFormat, RenderImage, SMOOTH_SVG_SCALE_FACTOR, SvgRenderer, SvgSize, size};
use image::codecs::webp::WebPDecoder;
use image::{DynamicImage, Frame, ImageDecoder, ImageReader, Limits, Rgba, imageops};
use usvg::roxmltree;

/// What a decoder may take, its output and its own buffers.
const DECODE_BYTES_MAX: u64 = 512 << 20;
/// All the images inside one SVG, each as often as it is shown: their pixels, and their files' bytes.
const SVG_PIXELS_MAX: u64 = 16_000_000;
const SVG_IMAGES_MAX: u64 = 32 << 20;
/// An SVG as it is written out for GPUI, and the paths and text its `<use>`s copy before that.
const SVG_TEXT_MAX: usize = 64 << 20;
const SVG_TOO_LARGE: &str = "This image is too large to show.";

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

/// The SVG written out, unless what it repeats makes it too large: found out before it is written,
/// as a small tree can be gigabytes of text.
fn svg_text(tree: &usvg::Tree) -> Result<String, String> {
    Room::default().tree(tree).map_err(|_| SVG_TOO_LARGE)?;
    // no indent: in deep groups that alone is most of the text
    let text = tree.to_string(&usvg::WriteOptions { indent: usvg::Indent::None, ..Default::default() });
    if text.len() > SVG_TEXT_MAX { Err(SVG_TOO_LARGE.into()) } else { Ok(text) }
}

/// The bytes there is still room for, while a tree is gone over as usvg's writer does it, with
/// nothing written. An error: no room. What the tree holds once and the writer repeats (path data,
/// images, ids) is counted to the byte, the attributes of a fixed size at about the least they take.
struct Room {
    left: usize,
    /// What each path takes: many nodes can have one.
    paths: HashMap<*const usvg::tiny_skia_path::Path, usize>,
}

impl Default for Room {
    fn default() -> Self {
        Self { left: SVG_TEXT_MAX, paths: HashMap::new() }
    }
}

impl fmt::Write for Room {
    fn write_str(&mut self, s: &str) -> fmt::Result {
        self.take(s.len())
    }
}

impl Room {
    fn take(&mut self, n: usize) -> fmt::Result {
        self.left = self.left.checked_sub(n).ok_or(fmt::Error)?;
        Ok(())
    }

    fn tree(&mut self, tree: &usvg::Tree) -> fmt::Result {
        self.group(tree.root())?;
        self.text_paths(tree.root())?;
        // each of these is written once, whatever number of nodes name it
        for g in tree.linear_gradients() {
            self.take(g.id().len() + g.stops().len() * 40)?;
        }
        for g in tree.radial_gradients() {
            self.take(g.id().len() + g.stops().len() * 40)?;
        }
        for pattern in tree.patterns() {
            self.write_str(pattern.id())?;
            self.group(pattern.root())?;
        }
        for clip in tree.clip_paths() {
            self.write_str(clip.id())?;
            self.group(clip.root())?;
        }
        for mask in tree.masks() {
            self.write_str(mask.id())?;
            self.group(mask.root())?;
        }
        for filter in tree.filters() {
            self.write_str(filter.id())?;
            for primitive in filter.primitives() {
                self.take(40 + primitive.result().len())?;
                if let usvg::filter::Kind::Image(image) = primitive.kind() {
                    self.group(image.root())?;
                }
            }
        }
        Ok(())
    }

    fn group(&mut self, group: &usvg::Group) -> fmt::Result {
        self.take(group.id().len())?;
        self.take(group.clip_path().map_or(0, |c| c.id().len()) + group.mask().map_or(0, |m| m.id().len()))?;
        for filter in group.filters() {
            self.take("url(#) ".len() + filter.id().len())?;
        }
        for node in group.children() {
            self.take(40)?;
            match node {
                usvg::Node::Group(group) => self.group(group)?,
                usvg::Node::Path(path) => self.path(path)?,
                usvg::Node::Text(text) => self.group(text.flattened())?,
                usvg::Node::Image(image) => {
                    self.write_str(image.id())?;
                    match image.kind() {
                        usvg::ImageKind::PNG(data) | usvg::ImageKind::JPEG(data) | usvg::ImageKind::GIF(data) | usvg::ImageKind::WEBP(data) => {
                            self.take(data.len().div_ceil(3) * 4)?; // base64
                        }
                        usvg::ImageKind::SVG(tree) => self.tree(tree)?,
                    }
                }
            }
        }
        Ok(())
    }

    fn path(&mut self, path: &usvg::Path) -> fmt::Result {
        self.write_str(path.id())?;
        for paint in [path.fill().map(|f| f.paint()), path.stroke().map(|s| s.paint())].into_iter().flatten() {
            self.write_str(match paint {
                usvg::Paint::Color(_) => "",
                usvg::Paint::LinearGradient(g) => g.id(),
                usvg::Paint::RadialGradient(g) => g.id(),
                usvg::Paint::Pattern(p) => p.id(),
            })?;
        }
        for n in path.stroke().and_then(|s| s.dasharray()).unwrap_or_default() {
            write!(self, "{n} ")?;
        }
        self.path_data(path.data())
    }

    fn path_data(&mut self, data: &usvg::tiny_skia_path::Path) -> fmt::Result {
        if let Some(n) = self.paths.get(&std::ptr::from_ref(data)) {
            return self.take(*n);
        }
        let before = self.left;
        self.take(data.verbs().len() * 2)?; // a letter and a space
        for n in data.points().iter().flat_map(|p| [p.x, p.y]) {
            // as the writer has them: eight decimals at most
            if n.fract() == 0. { write!(self, "{} ", n as i32)? } else { write!(self, "{} ", (n * 1e8).round() / 1e8)? }
        }
        self.paths.insert(data, before - self.left);
        Ok(())
    }

    /// The paths that text runs along: the writer goes into a pattern, a mask … again each time one
    /// is named, and writes them again.
    fn text_paths(&mut self, group: &usvg::Group) -> fmt::Result {
        for node in group.children() {
            self.take(1)?; // no text, but a step
            match node {
                usvg::Node::Group(group) => self.text_paths(group)?,
                usvg::Node::Text(text) => {
                    for chunk in text.chunks() {
                        if let usvg::TextFlow::Path(along) = chunk.text_flow() {
                            self.write_str(along.id())?;
                            self.path_data(along.path())?;
                        }
                    }
                }
                _ => {}
            }
            let mut fits = Ok(());
            node.subroots(|root| {
                if fits.is_ok() {
                    fits = self.text_paths(root);
                }
            });
            fits?;
        }
        Ok(())
    }
}

/// Extracts the byte length of any `stroke-dasharray` value on `node` (attribute or inline `style`).
fn node_dash_bytes(node: roxmltree::Node<'_, '_>) -> usize {
    let mut best = 0;
    for a in node.attributes() {
        if a.name() == "stroke-dasharray" {
            best = best.max(a.value().len());
        } else if a.name() == "style" {
            best = best.max(css_dash_bytes(a.value()));
        }
    }
    best
}

/// Largest `stroke-dasharray` declaration byte length inside a CSS block or inline `style` string.
fn css_dash_bytes(css: &str) -> usize {
    let lower = css.to_ascii_lowercase();
    let mut best = 0;
    let mut rest = lower.as_str();
    while let Some((_, after)) = rest.split_once("stroke-dasharray") {
        let Some((_, val)) = after.split_once(':') else { break };
        let end = val.find([';', '}']).unwrap_or(val.len());
        best = best.max(val[..end].trim().len());
        rest = &val[end..];
    }
    best
}

/// True for SVG elements that `usvg` may stroke with an inherited `stroke-dasharray`.
fn is_strokable(tag: &str) -> bool {
    matches!(tag, "path" | "rect" | "circle" | "ellipse" | "line" | "polyline" | "polygon" | "text" | "tspan" | "textPath")
}

/// Strict upper bound on vertex count of a path/polyline/polygon/line for marker amplification.
/// Every SVG path command or coordinate pair takes at least 2 bytes (e.g. `h1` or `0,0`).
fn node_max_vertices(node: roxmltree::Node<'_, '_>) -> usize {
    let mut verts = 2usize; // line / start+end
    for a in node.attributes() {
        if matches!(a.name(), "d" | "points") {
            verts = verts.saturating_add(a.value().len() / 2 + 2);
        }
    }
    verts
}

/// Calls `f` with each `#id` referenced via `url(#id)` inside `val`.
fn for_each_url_ref(val: &str, mut f: impl FnMut(&str)) {
    let mut rest = val;
    while let Some((_, after)) = rest.split_once("url(") {
        let Some((raw, tail)) = after.split_once(')') else { break };
        if let Some(id) = raw.trim().trim_matches(|c| c == '\'' || c == '"').trim().strip_prefix('#') {
            f(id);
        }
        rest = tail;
    }
}

/// The bytes of attributes and text under `node`, plus `(strokable_shapes, max_vertices, elements)`
/// once every `href="#..."` (`<use>`, `<feImage>`, `<textPath>`) and `url(#...)` reference (including
/// per-vertex `<marker>` amplification, whether on the path or inherited from an ancestor `<g>`) has
/// its copy. Returns `None` if expanded bytes exceed [`SVG_TEXT_MAX`] or nesting exceeds 1024.
/// `known` memoizes completed nodes (and stores zeros for in-progress nodes so cycles terminate cleanly).
fn copied<'a>(
    node: roxmltree::Node<'a, 'a>,
    ids: &HashMap<&str, roxmltree::Node<'a, 'a>>,
    depth: u32,
    known: &mut HashMap<roxmltree::NodeId, (usize, usize, usize, usize)>,
) -> Option<(usize, usize, usize, usize)> {
    if let Some(done) = known.get(&node.id()) {
        return Some(*done);
    }
    if depth > 1024 {
        return None;
    }
    known.insert(node.id(), (0, 0, 0, 0));
    let mut sum = if node.is_text() { node.text().map_or(0, str::len) } else { 0 };
    let is_elem = node.is_element();
    let strokable = is_elem && is_strokable(node.tag_name().name());
    let mut shapes = usize::from(strokable);
    let mut verts = if strokable { node_max_vertices(node) } else { 0 };
    let mut elems = usize::from(is_elem);
    let is_image = is_elem && node.tag_name().name() == "image";
    for child in node.children() {
        let (b, s, v, e) = copied(child, ids, depth + 1, known)?;
        sum = sum.checked_add(b)?;
        shapes = shapes.checked_add(s)?;
        verts = verts.checked_add(v)?;
        elems = elems.checked_add(e)?;
    }
    for a in node.attributes() {
        if !is_image && a.name() == "href" {
            if let Some(used) = a.value().trim().strip_prefix('#').and_then(|id| ids.get(id)) {
                let (b, s, v, e) = copied(*used, ids, depth + 1, known)?;
                sum = sum.checked_add(b)?;
                shapes = shapes.checked_add(s)?;
                verts = verts.checked_add(v)?;
                elems = elems.checked_add(e)?;
            }
        } else if !(is_image && a.name() == "href" && a.value().trim_start().starts_with("data:")) {
            // Count every attribute (d, points, stroke-dasharray, style, etc.); <image href="data:...">
            // is bounded separately by SVG_IMAGES_MAX inside inline_image().
            sum = sum.checked_add(a.value().len())?;
        }
    }
    // Process `url(#...)` after children & `href` so inherited `marker-*` on `<g>` sees all descendant vertices.
    let marker_mult = verts.max(2);
    for a in node.attributes() {
        let mut ok = Some(());
        for_each_url_ref(a.value(), |id| {
            if ok.is_none() {
                return;
            }
            if let Some(target) = ids.get(id) {
                let Some((b, s, v, e)) = copied(*target, ids, depth + 1, known) else {
                    ok = None;
                    return;
                };
                // `<marker>` is instantiated once per vertex on every referencing/descendant path/shape.
                let mult = if target.tag_name().name() == "marker" { marker_mult } else { 1 };
                let Some(mb) = b.checked_mul(mult).and_then(|x| sum.checked_add(x)) else {
                    ok = None;
                    return;
                };
                let Some(ms) = s.checked_mul(mult).and_then(|x| shapes.checked_add(x)) else {
                    ok = None;
                    return;
                };
                let Some(mv) = v.checked_mul(mult).and_then(|x| verts.checked_add(x)) else {
                    ok = None;
                    return;
                };
                let Some(me) = e.checked_mul(mult).and_then(|x| elems.checked_add(x)) else {
                    ok = None;
                    return;
                };
                sum = mb;
                shapes = ms;
                verts = mv;
                elems = me;
            }
        });
        ok?;
    }
    // Account for an ancestor's `stroke-dasharray` (or inline style) inherited by every descendant shape.
    let dash = node_dash_bytes(node);
    if dash > 0 && shapes > 0 {
        sum = sum.checked_add(dash.checked_mul(shapes)?)?;
    }
    known.insert(node.id(), (sum, shapes, verts, elems));
    (sum <= SVG_TEXT_MAX).then_some((sum, shapes, verts, elems))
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
    let fails = |why: usvg::Error| format!("Can't display this image: {why}");
    let doc = roxmltree::Document::parse_with_options(text, roxmltree::ParsingOptions { allow_dtd: true, ..Default::default() }).map_err(|why| fails(why.into()))?;
    let mut ids = HashMap::new();
    let mut style_dash = 0usize;
    let mut style_refs: Vec<String> = Vec::new();
    let mut doc_elements = 0usize;
    let mut doc_vertices = 0usize;
    for node in doc.descendants() {
        if let Some(id) = node.attribute("id") {
            ids.entry(id).or_insert(node);
        }
        if node.is_element() {
            doc_elements = doc_elements.saturating_add(1);
            if is_strokable(node.tag_name().name()) {
                doc_vertices = doc_vertices.saturating_add(node_max_vertices(node));
            }
            if node.tag_name().name() == "style" {
                for child in node.children().filter(|c| c.is_text()) {
                    if let Some(css) = child.text() {
                        style_dash = style_dash.max(css_dash_bytes(css));
                        for_each_url_ref(css, |id| style_refs.push(id.to_owned()));
                    }
                }
            }
        }
    }
    let mut known = HashMap::new();
    let (mut total_bytes, mut total_shapes, total_verts, total_elems) = copied(doc.root(), &ids, 0, &mut known).ok_or(SVG_TOO_LARGE)?;
    // Deduplicate `<style>` `url(#...)` targets, compute worst-case multiplicative amplification
    // across distinct nested markers/paint/clip/mask/filter rules (order-independent), then sum
    // expanded bytes and shapes at the amplified counts.
    style_refs.sort();
    style_refs.dedup();
    let mut amp_verts = total_verts.max(doc_vertices);
    let mut amp_elems = total_elems.max(doc_elements);
    let mut resolved_style: Vec<(bool, usize, usize)> = Vec::with_capacity(style_refs.len());
    for id in &style_refs {
        if let Some(target) = ids.get(id.as_str()) {
            let (b, s, v, e) = copied(*target, &ids, 0, &mut known).ok_or(SVG_TOO_LARGE)?;
            let tag = target.tag_name().name();
            let is_marker = tag == "marker";
            // Only container resources whose children can recursively reference other CSS rules
            // (markers, patterns, clipPaths, masks, filters — never leaf paint servers like gradients)
            // amplify element/vertex counts in Pass 1.
            let can_nest = matches!(tag, "marker" | "pattern" | "clipPath" | "mask" | "filter") && (s > 0 || v > 0);
            if is_marker && can_nest {
                let prev_v = amp_verts;
                amp_verts = prev_v.checked_mul(v.checked_add(1).ok_or(SVG_TOO_LARGE)?).ok_or(SVG_TOO_LARGE)?;
                amp_elems = prev_v.checked_mul(e).and_then(|x| amp_elems.checked_add(x)).ok_or(SVG_TOO_LARGE)?;
            } else if can_nest {
                let prev_e = amp_elems;
                amp_elems = prev_e.checked_mul(e.checked_add(1).ok_or(SVG_TOO_LARGE)?).ok_or(SVG_TOO_LARGE)?;
                amp_verts = prev_e.checked_mul(v).and_then(|x| amp_verts.checked_add(x)).ok_or(SVG_TOO_LARGE)?;
            }
            if amp_verts > SVG_TEXT_MAX || amp_elems > SVG_TEXT_MAX {
                return Err(SVG_TOO_LARGE.into());
            }
            resolved_style.push((is_marker, b, s));
        }
    }
    for (is_marker, b, s) in resolved_style {
        let mult = if is_marker { amp_verts } else { amp_elems };
        total_bytes = b.checked_mul(mult).and_then(|x| total_bytes.checked_add(x)).ok_or(SVG_TOO_LARGE)?;
        total_shapes = s.checked_mul(mult).and_then(|x| total_shapes.checked_add(x)).ok_or(SVG_TOO_LARGE)?;
        if total_bytes > SVG_TEXT_MAX {
            return Err(SVG_TOO_LARGE.into());
        }
    }
    if style_dash > 0 && total_bytes.checked_add(style_dash.checked_mul(total_shapes).ok_or(SVG_TOO_LARGE)?).is_none_or(|n| n > SVG_TEXT_MAX) {
        return Err(SVG_TOO_LARGE.into());
    }
    usvg::Tree::from_xmltree(&doc, &options).map_err(fails)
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
    use std::time::Duration;

    use super::*;
    use crate::time_budget;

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
            let start = time_budget::ran();
            let written = svg_text(&svg_tree(svg.as_bytes()).unwrap()).unwrap();
            assert!(written.len() < 1000 && !written.contains("image"), "{mime}: {} bytes from {}", written.len(), svg.len());
            time_budget::expect(&format!("an SVG in an SVG as {mime:?}"), time_budget::ran() - start, Duration::from_millis(200), time_budget::REST);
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

    /// Small files, small trees too when what repeats is shared, and gigabytes as text: refused
    /// before any of that is made.
    #[test]
    fn an_svg_that_would_be_gigabytes_is_refused_at_once() {
        let long = format!(r#"d="M0 0{}""#, "h1v1".repeat(20_000)); // 40,000 segments, over 400 KB written
        let refused = |what: &str, body: String| {
            let svg = format!("{HEAD}{body}</svg>");
            assert!(svg.len() < 1 << 20, "{what}: {} bytes", svg.len());
            let start = time_budget::ran();
            let why = svg_tree(svg.as_bytes()).and_then(|tree| svg_text(&tree)).map(|text| text.len()).unwrap_err();
            assert!(why.contains("too large"), "{what}: {why}");
            time_budget::expect(&format!("an SVG refused for {what}"), time_budget::ran() - start, Duration::from_millis(100), time_budget::REST);
        };
        // each <use> is a path of its own to usvg: flat, and as ten times ten times ten …
        refused("use", format!(r##"<path id="a" {long}/>{}"##, r##"<use href="#a"/>"##.repeat(3000)));
        let dashes = "1 2 ".repeat(25_000); // 100 KB stroke-dasharray repeated 3000x via <use>
        refused("use stroke-dasharray", format!(r##"<path id="a" d="M0 0h9" stroke="red" stroke-dasharray="{dashes}"/>{}"##, r##"<use href="#a"/>"##.repeat(3000)));
        refused("inherited stroke-dasharray", format!(r##"<g stroke="red" stroke-dasharray="{dashes}">{}</g>"##, r##"<path d="M0 0h9"/>"##.repeat(3000)));
        refused("css stroke-dasharray", format!(r##"<style>path{{stroke:red;stroke-dasharray:{dashes}}}</style>{}"##, r##"<path d="M0 0h9"/>"##.repeat(3000)));
        let many_verts = format!(r#"d="M0 0{}""#, "h1".repeat(5_000));
        refused(
            "marker-mid stroke-dasharray",
            format!(r##"<defs><marker id="m"><path d="M0 0h1" stroke="red" stroke-dasharray="{dashes}"/></marker></defs><path {many_verts} marker-mid="url(#m)"/>"##),
        );
        refused(
            "marker-mid inherited dash",
            format!(r##"<defs><marker id="m"><path d="M0 0h1"/></marker></defs><g stroke="red" stroke-dasharray="{dashes}"><path {many_verts} marker-mid="url(#m)"/></g>"##),
        );
        refused("marker-mid geometry", format!(r##"<defs><marker id="m"><path {long}/></marker></defs><path {many_verts} marker-mid="url(#m)"/>"##));
        refused("inherited marker-mid", format!(r##"<defs><marker id="m"><path {long}/></marker></defs><g marker-mid="url(#m)"><path {many_verts}/></g>"##));
        refused("css marker-mid", format!(r##"<style>path{{marker-mid:url(#m)}}</style><defs><marker id="m"><path {long}/></marker></defs><path {many_verts}/>"##));
        let hundred_verts = format!(r#"d="M0 0{}""#, "h1".repeat(100));
        refused(
            "nested css markers",
            format!(
                r##"<style>.a{{marker-mid:url(#m1)}} .b{{marker-mid:url(#m2)}} .c{{marker-mid:url(#m3)}}</style><defs><marker id="m1"><path class="b" {hundred_verts}/></marker><marker id="m2"><path class="c" {hundred_verts}/></marker><marker id="m3"><path d="M0 0h1" stroke="red" stroke-dasharray="1 2 3 4"/></marker></defs><path class="a" {hundred_verts}/>"##
            ),
        );
        refused(
            "nested css markers reversed",
            format!(
                r##"<style>.c{{marker-mid:url(#m3)}} .b{{marker-mid:url(#m2)}} .a{{marker-mid:url(#m1)}}</style><defs><marker id="m3"><path d="M0 0h1" stroke="red" stroke-dasharray="1 2 3 4"/></marker><marker id="m2"><path class="c" {hundred_verts}/></marker><marker id="m1"><path class="b" {hundred_verts}/></marker></defs><path class="a" {hundred_verts}/>"##
            ),
        );
        refused(
            "clipPath objectBoundingBox",
            format!(r##"<clipPath id="c" clipPathUnits="objectBoundingBox"><path {long}/></clipPath>{}"##, r##"<rect width="9" height="9" clip-path="url(#c)"/>"##.repeat(1000)),
        );
        let nested: String = (1..=8).map(|i| format!(r##"<g id="g{i}">{}</g>"##, format!(r##"<use xlink:href="#g{}"/>"##, i - 1).repeat(10))).collect();
        refused("nested use", format!(r##"<g id="g0" xmlns:xlink="http://www.w3.org/1999/xlink"><path {long}/></g><g xmlns:xlink="http://www.w3.org/1999/xlink">{nested}</g>"##));
        // a pattern in the units of each box is a pattern for each, all with the one path
        let boxes = |n: usize| r##"<rect width="9" height="9" fill="url(#p)"/>"##.repeat(n);
        refused("pattern", format!(r##"<pattern id="p" width="1" height="1"><path {long}/></pattern>{}"##, boxes(3000)));
        // the same with the path in what the pattern's own parts name
        let within = |defs: &str, by: &str| format!(r##"{defs}<pattern id="p" width="1" height="1"><rect width="5" height="5" {by}/></pattern>{}"##, boxes(3000));
        let id = "i".repeat(300_000);
        refused("clip path's id", within(&format!(r##"<clipPath id="{id}"><rect width="5" height="5"/></clipPath>"##), &format!(r##"clip-path="url(#{id})""##)));
        refused(
            "gradient's id",
            within(&format!(r##"<linearGradient id="{id}" gradientUnits="userSpaceOnUse"><stop/><stop offset="1" stop-color="red"/></linearGradient>"##), &format!(r##"fill="url(#{id})""##)),
        );
    }

    /// The tree is counted as it is written: all of it where it is one path, and never as more
    /// than it is, wherever a path may be.
    #[test]
    fn the_room_an_svg_takes_is_known_before_it_is_written() {
        let path = r#"<path d="M0 0.12345678L-1e7 3.5Q1 2 3 4C1 2 3 4 5.25 -6Z M1 1h1v1z" stroke="red" stroke-dasharray="1 2.5"/>"#;
        let parts = [
            path.to_string(),
            format!(r##"<pattern id="p" width="1" height="1">{path}</pattern><rect width="9" height="9" fill="url(#p)"/><rect width="8" height="8" stroke="url(#p)"/>"##),
            format!(r##"<clipPath id="c">{path}</clipPath><rect width="9" height="9" clip-path="url(#c)"/>"##),
            format!(r##"<mask id="m">{path}</mask><rect width="9" height="9" mask="url(#m)"/>"##),
            format!(r##"<filter id="f"><feImage href="#a"/></filter><g id="a">{path}</g><rect width="9" height="9" filter="url(#f)"/>"##),
            r##"<defs><path id="t" d="M0 5h9M1 1h1v1z"/></defs><text font-size="5"><textPath href="#t">along</textPath></text>"##.to_string(),
        ];
        for body in parts {
            // long enough that what is counted roughly is little of it
            let body = body.replace("M1 1h1v1z", &format!("M1 1{}", "h1v1.5".repeat(5000)));
            let tree = svg_tree(format!("{HEAD}{body}</svg>").as_bytes()).unwrap();
            let mut room = Room::default();
            room.tree(&tree).unwrap();
            let (counted, written) = (SVG_TEXT_MAX - room.left, svg_text(&tree).unwrap().len());
            assert!(counted <= written + 100 && counted * 10 + 10_000 >= written * 9, "{counted} counted, {written} written: {}", &body[..60]);
        }
    }

    #[test]
    fn many_css_gradients_are_not_refused() {
        let style: String = (0..16).map(|i| format!(".r{i}{{fill:url(#g{i})}}")).collect();
        let defs: String = (0..16).map(|i| format!(r#"<linearGradient id="g{i}"><stop offset="0" stop-color="red"/><stop offset="1" stop-color="blue"/></linearGradient>"#)).collect();
        let rects: String = (0..16).map(|i| format!(r#"<rect class="r{i}" width="9" height="9"/>"#)).collect();
        let svg = format!("{HEAD}<style>{style}</style><defs>{defs}</defs>{rects}</svg>");
        let written = svg_text(&svg_tree(svg.as_bytes()).unwrap()).unwrap();
        assert!(!written.is_empty());
    }

    #[test]
    fn deep_groups_are_not_written_as_spaces() {
        let (open, close) = (r#"<g opacity="0.5">"#.repeat(200), "</g>".repeat(200));
        let svg = format!("{HEAD}{open}{}{close}</svg>", r#"<path d="M0 0h1v1"/>"#.repeat(20_000));
        assert!(svg_text(&svg_tree(svg.as_bytes()).unwrap()).unwrap().len() < 4 << 20);
    }
}
