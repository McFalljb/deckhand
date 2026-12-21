//! Kitty graphics: which image goes where (from the render state), and its pixels (from the terminal).

use core::ffi::c_void;
use core::ptr;
use std::sync::OnceLock;

use crate::raw::*;
use crate::terminal::{Error, Terminal, check};

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum ImageLayer {
    BelowBackground,
    BelowText,
    AboveText,
}

/// One rectangle of one image. It may start above or left of the viewport: clip it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ImagePlacement {
    pub image_id: u32,
    /// never reused: with `image_id`, a key for a decoded image
    pub generation: u64,
    pub layer: ImageLayer,
    pub z: i32,
    /// the top left cell, from the viewport's
    pub col: i32,
    pub row: i32,
    /// pixels into that cell
    pub offset: (u32, u32),
    /// pixels it covers
    pub size: (u32, u32),
    /// x, y, width and height in the image's own pixels
    pub source: [u32; 4],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PixelFormat {
    Rgb,
    Rgba,
    Gray,
    GrayAlpha,
}

impl PixelFormat {
    pub fn bytes(self) -> usize {
        match self {
            PixelFormat::Gray => 1,
            PixelFormat::GrayAlpha => 2,
            PixelFormat::Rgb => 3,
            PixelFormat::Rgba => 4,
        }
    }
}

/// An image's pixels, borrowed until the terminal changes.
#[derive(Clone, Copy, Debug)]
pub struct KittyImage<'t> {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub pixels: &'t [u8],
}

impl Terminal {
    fn kitty_graphics(&self) -> Option<GhosttyKittyGraphics> {
        let mut g: GhosttyKittyGraphics = ptr::null_mut();
        // SAFETY: the documented type; borrowed from the terminal.
        let r = unsafe { ghostty_terminal_get(self.as_raw(), GHOSTTY_TERMINAL_DATA_KITTY_GRAPHICS, (&raw mut g).cast()) };
        (r == GHOSTTY_SUCCESS && !g.is_null()).then_some(g)
    }

    /// The image a placement names (None: gone, or its pixels are still to come).
    pub fn kitty_image(&self, id: u32) -> Option<KittyImage<'_>> {
        let graphics = self.kitty_graphics()?;
        // SAFETY: the image and its pixels stay while the terminal is borrowed; documented types.
        unsafe {
            let image = ghostty_kitty_graphics_image(graphics, id);
            if image.is_null() {
                return None;
            }
            let (mut width, mut height, mut format) = (0u32, 0u32, GHOSTTY_KITTY_IMAGE_FORMAT_RGBA);
            let (mut data, mut len) = (ptr::null::<u8>(), 0usize);
            let get = |key, out: *mut c_void| check(ghostty_kitty_graphics_image_get(image, key, out)).ok();
            get(GHOSTTY_KITTY_IMAGE_DATA_WIDTH, (&raw mut width).cast())?;
            get(GHOSTTY_KITTY_IMAGE_DATA_HEIGHT, (&raw mut height).cast())?;
            get(GHOSTTY_KITTY_IMAGE_DATA_FORMAT, (&raw mut format).cast())?;
            get(GHOSTTY_KITTY_IMAGE_DATA_DATA_PTR, (&raw mut data).cast())?;
            get(GHOSTTY_KITTY_IMAGE_DATA_DATA_LEN, (&raw mut len).cast())?;
            let format = match format {
                GHOSTTY_KITTY_IMAGE_FORMAT_RGB => PixelFormat::Rgb,
                GHOSTTY_KITTY_IMAGE_FORMAT_RGBA => PixelFormat::Rgba,
                GHOSTTY_KITTY_IMAGE_FORMAT_GRAY => PixelFormat::Gray,
                GHOSTTY_KITTY_IMAGE_FORMAT_GRAY_ALPHA => PixelFormat::GrayAlpha,
                _ => return None,
            };
            if data.is_null() || len != width as usize * height as usize * format.bytes() {
                return None;
            }
            Some(KittyImage { width, height, format, pixels: std::slice::from_raw_parts(data, len) })
        }
    }

    /// Moves playing animations to the frame due at `now_ms`; the time the next one is due (None: none).
    pub fn kitty_animation_tick(&mut self, now_ms: u64) -> Option<u64> {
        let mut next = 0u64;
        // SAFETY: borrowed exclusively.
        check(unsafe { ghostty_kitty_graphics_animation_tick(self.kitty_graphics()?, now_ms, &mut next) }).ok().map(|()| next)
    }

    /// Images only from the byte stream: a program can't name a file or shared memory for this
    /// process to read (the program may be on another machine).
    pub fn refuse_kitty_files(&mut self) {
        let no = false;
        // SAFETY: documented types; a null string turns the temporary file medium off.
        unsafe {
            ghostty_terminal_set(self.as_raw(), GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_FILE, (&raw const no).cast());
            ghostty_terminal_set(self.as_raw(), GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_SHARED_MEM, (&raw const no).cast());
            ghostty_terminal_set(self.as_raw(), GHOSTTY_TERMINAL_OPT_KITTY_IMAGE_MEDIUM_TEMP_FILE, ptr::null());
        }
    }
}

/// A decoded PNG: 4 bytes a pixel, rows top down, not premultiplied.
pub struct DecodedPng {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

type PngDecoder = fn(&[u8]) -> Option<DecodedPng>;

/// Decided once for the process, by [`set_png_decoder`] or by the first terminal, whichever is first:
/// the library reads its own copy without a lock (sys.h: "configured at startup"). None: no PNGs.
static PNG_DECODER: OnceLock<Option<PngDecoder>> = OnceLock::new();

/// A terminal is about to be made: the decoder stays what it is. Waits for one being set right now.
pub(crate) fn seal_png_decoder() {
    PNG_DECODER.get_or_init(|| None);
}

unsafe extern "C" fn decode_png(_: *mut c_void, allocator: *const GhosttyAllocator, data: *const u8, len: usize, out: *mut GhosttySysImage) -> bool {
    let Some(Some(decode)) = PNG_DECODER.get() else { return false };
    if data.is_null() {
        return false;
    }
    // SAFETY: valid for the callback.
    let png = unsafe { std::slice::from_raw_parts(data, len) };
    // a panic must not unwind into C
    let Ok(Some(image)) = std::panic::catch_unwind(|| decode(png)) else { return false };
    if image.rgba.is_empty() || image.rgba.len() != image.width as usize * image.height as usize * 4 {
        return false;
    }
    // SAFETY: the library frees the pixels with the allocator they come from; `out` is its struct.
    unsafe {
        let p = ghostty_alloc(allocator, image.rgba.len());
        if p.is_null() {
            return false;
        }
        ptr::copy_nonoverlapping(image.rgba.as_ptr(), p, image.rgba.len());
        *out = GhosttySysImage { width: image.width, height: image.height, data: p, data_len: image.rgba.len() };
    }
    true
}

/// Lets programs send images as PNG, for every terminal of the process. Only at startup: once there has
/// been a [`Terminal`], or a decoder, it is refused with [`Error::InvalidValue`] and changes nothing.
///
/// Copies of one terminal must agree on it: an image moves the cursor, so a copy that shows one its
/// original refused is another screen from then on. (Deckhand's core has none, so its window sets none.)
pub fn set_png_decoder(decode: PngDecoder) -> Result<(), Error> {
    let mut result = Err(Error::InvalidValue);
    PNG_DECODER.get_or_init(|| {
        let f: GhosttySysDecodePngFn = Some(decode_png);
        // SAFETY: function options take the function pointer itself as the value; no terminal of this
        // layer reads it yet, and none is made before this returns.
        result = check(unsafe { ghostty_sys_set(GHOSTTY_SYS_OPT_DECODE_PNG, f.map_or(ptr::null(), |f| f as *const c_void)) });
        result.is_ok().then_some(decode)
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// (tests/png_decoder.rs has the decoder that comes in time.)
    #[test]
    fn a_decoder_after_a_terminal_is_refused() {
        let mut t = Terminal::new(20, 6).unwrap();
        assert_eq!(set_png_decoder(|_| Some(DecodedPng { width: 1, height: 1, rgba: vec![9; 4] })), Err(Error::InvalidValue));
        t.set_kitty_image_limit(1 << 20);
        t.resize(20, 6, 10, 20).unwrap();
        t.write(b"\x1b_Ga=T,f=100,i=8,q=2;cG5n\x1b\\");
        assert!(t.kitty_image(8).is_none(), "and it is not asked");
    }
}
