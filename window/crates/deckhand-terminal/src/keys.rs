//! A GPUI keystroke as the key event a terminal program's encoding starts from (src/term_view.odin
//! map_key, mac_key_text).

use ghostty_sys::raw::*;
use ghostty_sys::{Key, KeyAction, KeyEncoder, KeyInput, Mods, OptionAsAlt, Terminal};
use gpui_kit::{Keystroke, Modifiers};

/// Option is Alt, as the core encodes the keys it is asked to send (OPTION_AS_ALT).
pub const OPTION_AS_ALT: OptionAsAlt = if cfg!(target_os = "macos") { OptionAsAlt::Always } else { OptionAsAlt::Never };

pub fn mods(m: &Modifiers) -> Mods {
    let mut out = Mods::NONE;
    for (on, bit) in [(m.shift, Mods::SHIFT), (m.control, Mods::CTRL), (m.alt, Mods::ALT), (m.platform, Mods::SUPER)] {
        if on {
            out |= bit;
        }
    }
    out
}

/// The modifier for the window's own clicks: ⌘, elsewhere Ctrl.
pub fn command(m: &Modifiers) -> bool {
    if cfg!(target_os = "macos") { m.platform } else { m.control }
}

/// What Shift makes of a US key: GPUI names a shifted symbol by itself, without the Shift.
const SHIFTED: [(char, char); 21] = [
    ('!', '1'),
    ('@', '2'),
    ('#', '3'),
    ('$', '4'),
    ('%', '5'),
    ('^', '6'),
    ('&', '7'),
    ('*', '8'),
    ('(', '9'),
    (')', '0'),
    ('_', '-'),
    ('+', '='),
    ('{', '['),
    ('}', ']'),
    ('|', '\\'),
    (':', ';'),
    ('"', '\''),
    ('<', ','),
    ('>', '.'),
    ('?', '/'),
    ('~', '`'),
];

/// The key that types `c` unshifted on a US keyboard.
fn printable(c: char) -> Option<Key> {
    Some(match c {
        'a'..='z' => GHOSTTY_KEY_A + (c as u8 - b'a') as Key,
        '0'..='9' => GHOSTTY_KEY_DIGIT_0 + (c as u8 - b'0') as Key,
        ' ' => GHOSTTY_KEY_SPACE,
        '\'' => GHOSTTY_KEY_QUOTE,
        ',' => GHOSTTY_KEY_COMMA,
        '-' => GHOSTTY_KEY_MINUS,
        '.' => GHOSTTY_KEY_PERIOD,
        '/' => GHOSTTY_KEY_SLASH,
        ';' => GHOSTTY_KEY_SEMICOLON,
        '=' => GHOSTTY_KEY_EQUAL,
        '[' => GHOSTTY_KEY_BRACKET_LEFT,
        '\\' => GHOSTTY_KEY_BACKSLASH,
        ']' => GHOSTTY_KEY_BRACKET_RIGHT,
        '`' => GHOSTTY_KEY_BACKQUOTE,
        _ => return None,
    })
}

/// A key that types nothing, by GPUI's name.
fn named(name: &str) -> Option<Key> {
    Some(match name {
        "escape" => GHOSTTY_KEY_ESCAPE,
        "enter" => GHOSTTY_KEY_ENTER,
        "tab" => GHOSTTY_KEY_TAB,
        "backspace" => GHOSTTY_KEY_BACKSPACE,
        "insert" => GHOSTTY_KEY_INSERT,
        "delete" => GHOSTTY_KEY_DELETE,
        "left" => GHOSTTY_KEY_ARROW_LEFT,
        "right" => GHOSTTY_KEY_ARROW_RIGHT,
        "up" => GHOSTTY_KEY_ARROW_UP,
        "down" => GHOSTTY_KEY_ARROW_DOWN,
        "pageup" => GHOSTTY_KEY_PAGE_UP,
        "pagedown" => GHOSTTY_KEY_PAGE_DOWN,
        "home" => GHOSTTY_KEY_HOME,
        "end" => GHOSTTY_KEY_END,
        _ => {
            let n: Key = name.strip_prefix('f')?.parse().ok()?;
            return (1..=25).contains(&n).then_some(GHOSTTY_KEY_F1 + n - 1);
        }
    })
}

/// A keystroke in the encoder's terms.
#[derive(Clone, Debug, PartialEq)]
pub struct TermKey {
    pub key: Key,
    pub mods: Mods,
    pub text: String,
    pub unshifted: Option<char>,
}

impl TermKey {
    /// None: not a key for the program (⌘ with a letter is the app's, or nobody's).
    pub fn of(k: &Keystroke) -> Option<Self> {
        let mut mods = mods(&k.modifiers);
        if let Some(key) = named(&k.key) {
            return Some(Self { key, mods, text: String::new(), unshifted: None });
        }
        if k.modifiers.platform && cfg!(target_os = "macos") {
            return None;
        }
        let mut chars = if k.key == "space" { " " } else { &k.key }.chars();
        let (Some(typed), None) = (chars.next(), chars.next()) else {
            // a key that types several characters at once, or one without a name
            let text = k.key_char.clone().filter(|t| !t.is_empty() && !t.contains(char::is_control))?;
            return Some(Self { key: GHOSTTY_KEY_UNIDENTIFIED, mods, text, unshifted: None });
        };
        let unshifted = match SHIFTED.iter().find(|(s, _)| *s == typed) {
            Some((_, plain)) => {
                mods |= Mods::SHIFT;
                *plain
            }
            None => typed.to_lowercase().next().unwrap_or(typed),
        };
        let option = k.modifiers.alt && OPTION_AS_ALT == OptionAsAlt::Always;
        let text = if option || k.modifiers.control || k.key_char.is_none() {
            // what the key types without Option or Ctrl
            if mods.has(Mods::SHIFT) { typed.to_uppercase().to_string() } else { typed.to_string() }
        } else {
            k.key_char.clone().unwrap_or_default()
        };
        Some(Self { key: printable(unshifted).unwrap_or(GHOSTTY_KEY_UNIDENTIFIED), mods, text, unshifted: Some(unshifted) })
    }

    pub fn encode(&self, encoder: &mut KeyEncoder, t: &Terminal, action: KeyAction, out: &mut Vec<u8>) {
        let consumed = if self.text.is_empty() { Mods::NONE } else { self.mods.only(Mods::SHIFT) };
        let text = if action == KeyAction::Release { "" } else { &self.text };
        let start = out.len();
        let _ = encoder.encode(t, OPTION_AS_ALT, &KeyInput { action, key: self.key, mods: self.mods, consumed, composing: false, text, unshifted: self.unshifted }, out);
        // Ghostty tells some of these from Tab, Enter, Escape by a form few programs know unless they
        // asked for a protocol: without one they are what terminals always sent (⌃[ leaves vim's insert
        // mode)
        let control = match self.text.as_bytes() {
            [c @ (b'@' | b'[' | b'\\' | b']' | b'^' | b'_')] => Some(c & 0x1f),
            [c @ (b'i' | b'm')] if self.mods == Mods::CTRL => Some(c & 0x1f),
            _ => None,
        };
        if let Some(byte) = control
            && self.mods.only(Mods::CTRL | Mods::ALT | Mods::SUPER) == Mods::CTRL
            && t.kitty_keyboard_flags() == 0
            && out[start..].starts_with(b"\x1b[")
            && out.ends_with(b"u")
        {
            out.truncate(start);
            out.push(byte);
        }
    }
}

/// macOS text editing keys, as Ghostty's defaults: fixed bytes in any keyboard mode, so shells and
/// pi's editor get the form they bind. ⌥⌦ only without the Kitty protocol: with it, pi reads the
/// encoder's form.
pub fn mac_editing(k: &Keystroke, kitty: bool) -> Option<&'static [u8]> {
    if !cfg!(target_os = "macos") {
        return None;
    }
    let m = mods(&k.modifiers);
    Some(match (m, k.key.as_str()) {
        (Mods::SUPER, "backspace") => b"\x15",
        (Mods::SUPER, "left") => b"\x01",
        (Mods::SUPER, "right") => b"\x05",
        (Mods::ALT, "left") => b"\x1bb",
        (Mods::ALT, "right") => b"\x1bf",
        (Mods::ALT, "delete") if !kitty => b"\x1bd",
        _ => return None,
    })
}

/// The modifier keys that went down or up between two states, for programs that ask for them.
pub fn modifier_keys(before: &Modifiers, now: &Modifiers) -> impl Iterator<Item = (KeyAction, TermKey)> {
    let mods = mods(now);
    [
        (before.shift, now.shift, GHOSTTY_KEY_SHIFT_LEFT),
        (before.control, now.control, GHOSTTY_KEY_CONTROL_LEFT),
        (before.alt, now.alt, GHOSTTY_KEY_ALT_LEFT),
        (before.platform, now.platform, GHOSTTY_KEY_META_LEFT),
    ]
    .into_iter()
    .filter(|(was, is, _)| was != is)
    .map(move |(_, is, key)| (if is { KeyAction::Press } else { KeyAction::Release }, TermKey { key, mods, text: String::new(), unshifted: None }))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `keys`: GPUI's notation, with `>` before what the key types.
    fn typed(t: &Terminal, action: KeyAction, keys: &str) -> String {
        let (name, char) = keys.split_once('>').map_or((keys, None), |(n, c)| (n, Some(c.to_string())));
        let mut k = Keystroke::parse(Box::leak(name.into())).unwrap();
        k.key_char = char;
        let mut out = Vec::new();
        if let Some(fixed) = mac_editing(&k, t.kitty_keyboard_flags() != 0) {
            out.extend(fixed);
        } else if let Some(key) = TermKey::of(&k) {
            key.encode(&mut KeyEncoder::new().unwrap(), t, action, &mut out);
        }
        String::from_utf8(out).unwrap()
    }

    #[test]
    fn legacy_keys() {
        let t = Terminal::new(80, 24).unwrap();
        for (keys, want) in [
            ("a>a", "a"),
            ("shift-a>A", "A"),
            ("!>!", "!"),
            ("ö>ö", "ö"),
            ("space>\u{20}", " "),
            ("enter>\n", "\r"),
            ("shift-tab", "\x1b[Z"),
            ("tab>\t", "\t"),
            ("escape", "\x1b"),
            ("backspace", "\x7f"),
            ("ctrl-c", "\x03"),
            ("ctrl-space> ", "\0"),
            ("ctrl-[", "\x1b"),
            ("ctrl-i", "\t"),
            ("ctrl-m", "\r"),
            ("ctrl-@", "\0"),
            ("ctrl-_", "\x1f"),
            ("ctrl-backspace", "\x08"),
            ("up", "\x1b[A"),
            ("shift-up", "\x1b[1;2A"),
            ("ctrl-right", "\x1b[1;5C"),
            ("home", "\x1b[H"),
            ("pageup", "\x1b[5~"),
            ("f1", "\x1bOP"),
            ("f5", "\x1b[15~"),
            ("shift-f5", "\x1b[15;2~"),
        ] {
            assert_eq!(typed(&t, KeyAction::Press, keys), want, "{keys}");
            assert_eq!(typed(&t, KeyAction::Release, keys), "", "{keys} up");
        }
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn mac_keys() {
        let mut t = Terminal::new(80, 24).unwrap();
        for (keys, want) in [
            // Option is Alt, whatever it would type
            ("alt-a>å", "\x1ba"),
            ("alt-shift-a>Å", "\x1bA"),
            ("alt-e>´", "\x1be"),
            ("alt-.>≥", "\x1b."),
            ("alt-backspace", "\x1b\x7f"),
            ("cmd-backspace", "\x15"),
            ("cmd-left", "\x01"),
            ("cmd-right", "\x05"),
            ("alt-left", "\x1bb"),
            ("alt-right", "\x1bf"),
            ("alt-delete", "\x1bd"),
            ("cmd-c", ""),
            ("cmd-shift-a", ""),
        ] {
            assert_eq!(typed(&t, KeyAction::Press, keys), want, "{keys}");
        }
        t.write(b"\x1b[>1u");
        for (keys, want) in [("cmd-backspace", "\x15"), ("alt-left", "\x1bb"), ("alt-backspace", "\x1b[127;3u"), ("alt-delete", "\x1b[3;3~"), ("alt-a>å", "\x1b[97;3u")] {
            assert_eq!(typed(&t, KeyAction::Press, keys), want, "{keys}");
        }
    }

    #[test]
    fn modes_and_the_kitty_protocol() {
        let mut t = Terminal::new(80, 24).unwrap();
        t.write(b"\x1b[?1h");
        assert_eq!(typed(&t, KeyAction::Press, "up"), "\x1bOA");
        t.write(b"\x1b[>1u"); // disambiguate
        assert_eq!(typed(&t, KeyAction::Press, "ctrl-c"), "\x1b[99;5u");
        assert_eq!(typed(&t, KeyAction::Press, "ctrl-!"), "\x1b[49;6u");
        assert_eq!(typed(&t, KeyAction::Press, "ctrl-i"), "\x1b[105;5u");
        assert_eq!(typed(&t, KeyAction::Press, "escape"), "\x1b[27u");
        assert_eq!(typed(&t, KeyAction::Press, "a>a"), "a");
        t.write(b"\x1b[>31u"); // everything
        assert_eq!(typed(&t, KeyAction::Press, "a>a"), "\x1b[97;;97u");
        assert_eq!(typed(&t, KeyAction::Repeat, "shift-a>A"), "\x1b[97:65;2:2;65u");
        assert_eq!(typed(&t, KeyAction::Release, "a>a"), "\x1b[97;1:3u");
        assert_eq!(typed(&t, KeyAction::Press, "!>!"), "\x1b[49:33;2;33u");
        let (none, shift) = (Modifiers::default(), Modifiers::shift());
        let mut out = Vec::new();
        for (action, key) in modifier_keys(&none, &shift).chain(modifier_keys(&shift, &none)) {
            key.encode(&mut KeyEncoder::new().unwrap(), &t, action, &mut out);
        }
        assert_eq!(String::from_utf8(out).unwrap(), "\x1b[57441;2u\x1b[57441;1:3u");
    }
}
