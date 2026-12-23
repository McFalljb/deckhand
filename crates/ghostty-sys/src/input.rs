//! Keys, the mouse, focus and pastes as the bytes a program expects in the terminal's modes.

use core::ptr::{self, NonNull};
use std::ops::{BitOr, BitOrAssign};

use crate::raw::*;
use crate::terminal::{Error, Terminal, check, create};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods(u16);

impl Mods {
    pub const NONE: Self = Self(0);
    pub const SHIFT: Self = Self(GHOSTTY_MODS_SHIFT as u16);
    pub const CTRL: Self = Self(GHOSTTY_MODS_CTRL as u16);
    pub const ALT: Self = Self(GHOSTTY_MODS_ALT as u16);
    pub const SUPER: Self = Self(GHOSTTY_MODS_SUPER as u16);

    pub fn has(self, m: Mods) -> bool {
        self.0 & m.0 == m.0
    }

    pub fn intersects(self, m: Mods) -> bool {
        self.0 & m.0 != 0
    }

    pub fn only(self, m: Mods) -> Mods {
        Mods(self.0 & m.0)
    }
}

impl BitOr for Mods {
    type Output = Self;
    fn bitor(self, o: Self) -> Self {
        Self(self.0 | o.0)
    }
}

impl BitOrAssign for Mods {
    fn bitor_assign(&mut self, o: Self) {
        self.0 |= o.0;
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum KeyAction {
    #[default]
    Press,
    Repeat,
    Release,
}

/// Which macOS Option keys are Alt, instead of typing their own characters.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OptionAsAlt {
    #[default]
    Never,
    Always,
    Left,
    Right,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct KeyInput<'a> {
    pub action: KeyAction,
    /// the physical key (`raw::GHOSTTY_KEY_*`)
    pub key: GhosttyKey,
    pub mods: Mods,
    /// modifiers that went into making `text`
    pub consumed: Mods,
    /// part of an IME composition
    pub composing: bool,
    /// what the key types
    pub text: &'a str,
    /// what it types without Shift
    pub unshifted: Option<char>,
}

/// Runs an encoder's encode call on a buffer that grows to fit, appending what it wrote to `out`.
fn append(out: &mut Vec<u8>, mut encode: impl FnMut(*mut core::ffi::c_char, usize, *mut usize) -> GhosttyResult) -> Result<(), Error> {
    let start = out.len();
    let mut room = 128;
    loop {
        out.resize(start + room, 0);
        let mut n = 0;
        let r = check(encode(out[start..].as_mut_ptr().cast(), room, &mut n));
        if r == Err(Error::OutOfSpace) && n > room {
            room = n;
            continue;
        }
        out.truncate(start + if r.is_ok() { n } else { 0 });
        return r;
    }
}

pub struct KeyEncoder {
    raw: NonNull<GhosttyKeyEncoderImpl>,
    event: NonNull<GhosttyKeyEventImpl>,
}

// SAFETY: two handles with no other owner and no thread-local state.
unsafe impl Send for KeyEncoder {}

impl Drop for KeyEncoder {
    fn drop(&mut self) {
        // SAFETY: made in new, freed once.
        unsafe {
            ghostty_key_event_free(self.event.as_ptr());
            ghostty_key_encoder_free(self.raw.as_ptr());
        }
    }
}

impl KeyEncoder {
    pub fn new() -> Result<Self, Error> {
        // SAFETY: null allocators are the default one.
        unsafe {
            let raw = create(|p| ghostty_key_encoder_new(ptr::null(), p))?;
            let event = create(|p| ghostty_key_event_new(ptr::null(), p)).inspect_err(|_| ghostty_key_encoder_free(raw.as_ptr()))?;
            Ok(Self { raw, event })
        }
    }

    /// Appends what `key` sends in the terminal's current modes (nothing, for many) to `out`.
    pub fn encode(&mut self, terminal: &Terminal, option_as_alt: OptionAsAlt, key: &KeyInput, out: &mut Vec<u8>) -> Result<(), Error> {
        let option = match option_as_alt {
            OptionAsAlt::Never => GHOSTTY_OPTION_AS_ALT_FALSE,
            OptionAsAlt::Always => GHOSTTY_OPTION_AS_ALT_TRUE,
            OptionAsAlt::Left => GHOSTTY_OPTION_AS_ALT_LEFT,
            OptionAsAlt::Right => GHOSTTY_OPTION_AS_ALT_RIGHT,
        };
        let action = match key.action {
            KeyAction::Press => GHOSTTY_KEY_ACTION_PRESS,
            KeyAction::Repeat => GHOSTTY_KEY_ACTION_REPEAT,
            KeyAction::Release => GHOSTTY_KEY_ACTION_RELEASE,
        };
        let (enc, ev) = (self.raw.as_ptr(), self.event.as_ptr());
        // SAFETY: live handles; the event borrows the text, which is taken back before returning.
        unsafe {
            ghostty_key_encoder_setopt_from_terminal(enc, terminal.as_raw());
            ghostty_key_encoder_setopt(enc, GHOSTTY_KEY_ENCODER_OPT_MACOS_OPTION_AS_ALT, (&raw const option).cast());
            ghostty_key_event_set_action(ev, action);
            ghostty_key_event_set_key(ev, key.key);
            ghostty_key_event_set_mods(ev, key.mods.0);
            ghostty_key_event_set_consumed_mods(ev, key.consumed.0);
            ghostty_key_event_set_composing(ev, key.composing);
            ghostty_key_event_set_unshifted_codepoint(ev, key.unshifted.map_or(0, u32::from));
            ghostty_key_event_set_utf8(ev, key.text.as_ptr().cast(), key.text.len());
            let r = append(out, |p, room, n| ghostty_key_encoder_encode(enc, ev, p, room, n));
            ghostty_key_event_set_utf8(ev, ptr::null(), 0);
            r
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseAction {
    Press,
    Release,
    Motion,
}

/// A button, with the wheel's four directions as programs know them (buttons 4 to 7).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    WheelUp,
    WheelDown,
    WheelLeft,
    WheelRight,
    Back,
    Forward,
}

/// The pane in pixels: the grid starts `padding` in from its top left, and what it leaves free at the
/// right and the bottom is padding too.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct MouseGeometry {
    pub width: u32,
    pub height: u32,
    pub cell_width: u32,
    pub cell_height: u32,
    pub padding: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct MouseInput {
    pub action: MouseAction,
    pub button: Option<MouseButton>,
    pub mods: Mods,
    /// pixels from the pane's top left
    pub x: f32,
    pub y: f32,
    /// a button is down (motion outside the pane is reported while one is)
    pub pressed: bool,
}

/// What an encoder's options were taken from: the terminal, which of its mouse modes are set, and the
/// padded geometry.
type MouseSetup = (usize, [bool; 8], [u32; 8]);

pub struct MouseEncoder {
    raw: NonNull<GhosttyMouseEncoderImpl>,
    event: NonNull<GhosttyMouseEventImpl>,
    setup: Option<MouseSetup>,
}

// SAFETY: as KeyEncoder.
unsafe impl Send for MouseEncoder {}

impl Drop for MouseEncoder {
    fn drop(&mut self) {
        // SAFETY: made in new, freed once.
        unsafe {
            ghostty_mouse_event_free(self.event.as_ptr());
            ghostty_mouse_encoder_free(self.raw.as_ptr());
        }
    }
}

impl MouseEncoder {
    pub fn new() -> Result<Self, Error> {
        // SAFETY: null allocators are the default one.
        unsafe {
            let raw = create(|p| ghostty_mouse_encoder_new(ptr::null(), p))?;
            let event = create(|p| ghostty_mouse_event_new(ptr::null(), p)).inspect_err(|_| ghostty_mouse_encoder_free(raw.as_ptr()))?;
            let yes = true;
            ghostty_mouse_encoder_setopt(raw.as_ptr(), GHOSTTY_MOUSE_ENCODER_OPT_TRACK_LAST_CELL, (&raw const yes).cast());
            Ok(Self { raw, event, setup: None })
        }
    }

    /// Forgets which cell was reported last: the next motion is reported wherever it is.
    pub fn reset(&mut self) {
        self.setup = None;
        // SAFETY: a live handle.
        unsafe { ghostty_mouse_encoder_reset(self.raw.as_ptr()) };
    }

    /// Appends the report for `m`, in the tracking mode and format the program chose, to `out`: nothing
    /// for motion in the cell reported last, unless the format is in pixels (DEC mode 1016).
    pub fn encode(&mut self, terminal: &Terminal, geometry: MouseGeometry, m: &MouseInput, out: &mut Vec<u8>) -> Result<(), Error> {
        let (cell_width, cell_height) = (geometry.cell_width.max(1), geometry.cell_height.max(1));
        let free = |size: u32, cells: u16, cell: u32| size.saturating_sub(geometry.padding).saturating_sub(u32::from(cells).saturating_mul(cell));
        let size = GhosttyMouseEncoderSize {
            size: size_of::<GhosttyMouseEncoderSize>(),
            screen_width: geometry.width,
            screen_height: geometry.height,
            cell_width,
            cell_height,
            padding_top: geometry.padding,
            padding_left: geometry.padding,
            padding_right: free(geometry.width, terminal.cols(), cell_width),
            padding_bottom: free(geometry.height, terminal.rows(), cell_height),
        };
        let action = match m.action {
            MouseAction::Press => GHOSTTY_MOUSE_ACTION_PRESS,
            MouseAction::Release => GHOSTTY_MOUSE_ACTION_RELEASE,
            MouseAction::Motion => GHOSTTY_MOUSE_ACTION_MOTION,
        };
        let button = m.button.map(|b| match b {
            MouseButton::Left => GHOSTTY_MOUSE_BUTTON_LEFT,
            MouseButton::Right => GHOSTTY_MOUSE_BUTTON_RIGHT,
            MouseButton::Middle => GHOSTTY_MOUSE_BUTTON_MIDDLE,
            MouseButton::WheelUp => GHOSTTY_MOUSE_BUTTON_FOUR,
            MouseButton::WheelDown => GHOSTTY_MOUSE_BUTTON_FIVE,
            MouseButton::WheelLeft => GHOSTTY_MOUSE_BUTTON_SIX,
            MouseButton::WheelRight => GHOSTTY_MOUSE_BUTTON_SEVEN,
            MouseButton::Back => GHOSTTY_MOUSE_BUTTON_EIGHT,
            MouseButton::Forward => GHOSTTY_MOUSE_BUTTON_NINE,
        });
        let modes = [9, 1000, 1002, 1003, 1005, 1006, 1015, 1016].map(|n| terminal.dec_mode(n) == Some(true));
        let sizes = [size.screen_width, size.screen_height, cell_width, cell_height, size.padding_top, size.padding_left, size.padding_right, size.padding_bottom];
        let setup = Some((terminal.as_raw() as usize, modes, sizes));
        let (enc, ev) = (self.raw.as_ptr(), self.event.as_ptr());
        // SAFETY: live handles; each option with its documented type.
        unsafe {
            // Setting either forgets the last cell, so for motion only if there is something new. (Of two
            // tracking modes the later one counts, which the modes do not tell: a click always asks.)
            if m.action != MouseAction::Motion || self.setup != setup {
                ghostty_mouse_encoder_setopt_from_terminal(enc, terminal.as_raw());
                ghostty_mouse_encoder_setopt(enc, GHOSTTY_MOUSE_ENCODER_OPT_SIZE, (&raw const size).cast());
                self.setup = setup;
            }
            ghostty_mouse_encoder_setopt(enc, GHOSTTY_MOUSE_ENCODER_OPT_ANY_BUTTON_PRESSED, (&raw const m.pressed).cast());
            ghostty_mouse_event_set_action(ev, action);
            match button {
                Some(b) => ghostty_mouse_event_set_button(ev, b),
                None => ghostty_mouse_event_clear_button(ev),
            }
            ghostty_mouse_event_set_mods(ev, m.mods.0);
            ghostty_mouse_event_set_position(ev, GhosttyMousePosition { x: m.x, y: m.y });
            append(out, |p, room, n| ghostty_mouse_encoder_encode(enc, ev, p, room, n))
        }
    }
}

/// The report for gaining or losing the keyboard (sent only while DEC mode 1004 is on).
pub fn encode_focus(focused: bool) -> Vec<u8> {
    let mut out = Vec::new();
    // SAFETY: the buffer and its length go together.
    let _ = append(&mut out, |p, room, n| unsafe { ghostty_focus_encode(if focused { GHOSTTY_FOCUS_GAINED } else { GHOSTTY_FOCUS_LOST }, p, room, n) });
    out
}

/// Whether text can be pasted without running anything: no newline, no end of a bracketed paste.
pub fn paste_is_safe(text: &str) -> bool {
    // SAFETY: a valid slice.
    unsafe { ghostty_paste_is_safe(text.as_ptr().cast(), text.len()) }
}

/// Text as a paste: control bytes that could act are blanked; bracketed if the program asked for it
/// (DEC mode 2004), otherwise with newlines as Enter.
pub fn encode_paste(text: &str, bracketed: bool) -> Vec<u8> {
    let mut data = text.as_bytes().to_vec(); // changed in place
    let mut out = vec![0u8; data.len() + 16];
    let mut n = 0;
    // SAFETY: both buffers with their lengths; the marks around a paste take 12 bytes.
    let r = unsafe { ghostty_paste_encode(data.as_mut_ptr().cast(), data.len(), bracketed, out.as_mut_ptr().cast(), out.len(), &mut n) };
    out.truncate(if r == GHOSTTY_SUCCESS { n } else { 0 });
    out
}
