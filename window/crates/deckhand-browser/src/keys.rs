//! Keys, both ways: the user's from GPUI as CEF's host input takes them (src/browser.odin's
//! mac_key), and an agent's chords as CDP's Input domain does (src/browser_act.odin's
//! act_keys_parse). All pure.

use gpui_kit::{Keystroke, Modifiers};
use serde_json::{Value, json};

// cef_event_flags_t
pub const SHIFT: i32 = 1 << 1;
pub const CONTROL: i32 = 1 << 2;
pub const ALT: i32 = 1 << 3;
pub const COMMAND: i32 = 1 << 7;
// cef_key_event_type_t
pub const RAW_DOWN: i32 = 0;
pub const UP: i32 = 2;
pub const CHAR: i32 = 3;

/// CEF's flag of a mouse button (0 left, 1 middle, 2 right).
pub fn button_flag(button: i32) -> i32 {
    1 << (4 + button)
}

pub fn flags(m: Modifiers) -> i32 {
    [(m.shift, SHIFT), (m.control, CONTROL), (m.alt, ALT), (m.platform, COMMAND)].iter().filter(|(on, _)| *on).map(|(_, f)| f).sum()
}

/// A key's macOS code and the character AppKit gives it. None: a key this table does not have; it
/// is never sent as another (code 0 is A).
pub fn mac_key(k: &Keystroke) -> Option<(i32, u16)> {
    const LETTERS: [i32; 26] = [0, 11, 8, 2, 14, 3, 5, 4, 34, 38, 40, 37, 46, 45, 31, 35, 12, 15, 1, 17, 32, 9, 13, 7, 16, 6];
    const DIGITS: [i32; 10] = [29, 18, 19, 20, 21, 23, 22, 26, 28, 25];
    const F_KEYS: [i32; 12] = [122, 120, 99, 118, 96, 97, 98, 100, 101, 109, 103, 111];
    const SYMBOLS: [(char, char, i32); 21] = [
        ('.', '>', 47),
        (',', '<', 43),
        ('/', '?', 44),
        ('-', '_', 27),
        (';', ':', 41),
        ('\'', '"', 39),
        ('[', '{', 33),
        (']', '}', 30),
        ('\\', '|', 42),
        ('=', '+', 24),
        ('`', '~', 50),
        ('1', '!', 18),
        ('2', '@', 19),
        ('3', '#', 20),
        ('4', '$', 21),
        ('5', '%', 23),
        ('6', '^', 22),
        ('7', '&', 26),
        ('8', '*', 28),
        ('9', '(', 25),
        ('0', ')', 29),
    ];
    let named = match k.key.as_str() {
        "enter" => (36, 13),
        "tab" => (48, 9),
        "space" => (49, 32),
        "backspace" => (51, 0x7f),
        "escape" => (53, 0x1b),
        "delete" => (117, 0xF728),
        "left" => (123, 0xF702),
        "right" => (124, 0xF703),
        "down" => (125, 0xF701),
        "up" => (126, 0xF700),
        "home" => (115, 0xF729),
        "end" => (119, 0xF72B),
        "pageup" => (116, 0xF72C),
        "pagedown" => (121, 0xF72D),
        key => {
            if let Some(n) = key.strip_prefix('f').and_then(|n| n.parse::<usize>().ok()).filter(|n| (1..=12).contains(n)) {
                return Some((F_KEYS[n - 1], 0xF703 + n as u16));
            }
            let mut chars = key.chars();
            let (Some(c), None) = (chars.next(), chars.next()) else { return None };
            if c.is_ascii_alphabetic() {
                let upper = c.is_ascii_uppercase() || k.modifiers.shift;
                let shown = if upper { c.to_ascii_uppercase() } else { c };
                return Some((LETTERS[usize::from(c.to_ascii_lowercase() as u8 - b'a')], shown as u16));
            }
            if c.is_ascii_digit() {
                return Some((DIGITS[usize::from(c as u8 - b'0')], c as u16));
            }
            let (plain, _, code) = SYMBOLS.iter().find(|(plain, shifted, _)| c == *plain || c == *shifted)?;
            (*code, *plain as u16)
        }
    };
    Some(named)
}

/// The modifier keys that went down (true) or up between two states: their codes and flags. ⌘ is
/// Deckhand's.
pub fn modifier_keys(before: Modifiers, now: Modifiers) -> impl Iterator<Item = (i32, i32, bool)> {
    [(56, SHIFT, before.shift, now.shift), (59, CONTROL, before.control, now.control), (58, ALT, before.alt, now.alt)]
        .into_iter()
        .filter(|(.., was, is)| was != is)
        .map(|(code, flag, _, is)| (code, flag, is))
}

// ---- an agent's ----

pub const MOD_ALT: u32 = 1;
pub const MOD_CONTROL: u32 = 2;
pub const MOD_META: u32 = 4;
pub const MOD_SHIFT: u32 = 8;
const CHORDS_MAX: usize = 50;

#[derive(Clone, Debug, PartialEq)]
pub struct Chord {
    /// DOM key and code
    pub key: String,
    pub code: String,
    /// what it types ("": nothing)
    pub text: String,
    /// an editing command macOS's key path needs
    command: &'static str,
    vk: u32,
    pub mods: u32,
}

/// What a chord may go to.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChordKind {
    /// anywhere
    Navigation,
    /// a plain text field only
    Text,
    /// anywhere but a sensitive field, a frame, or what cannot be checked
    Other,
}

impl Chord {
    pub fn named(name: &str, mods: u32) -> Option<Self> {
        let typing = mods & (MOD_CONTROL | MOD_ALT | MOD_META) == 0;
        let chord = |key: &str, code: &str, vk: u32, text: &str, command: &'static str| {
            Some(Self { key: key.into(), code: code.into(), text: if typing { text.into() } else { String::new() }, command, vk, mods })
        };
        match name {
            "Enter" | "Return" => return chord("Enter", "Enter", 13, "\r", ""),
            "Escape" | "Esc" => return chord("Escape", "Escape", 27, "", ""),
            "Backspace" => return chord(name, name, 8, "", "deleteBackward"),
            "Delete" => return chord(name, name, 46, "", "deleteForward"),
            "Space" => return chord(" ", name, 32, " ", ""),
            _ => {}
        }
        const PLAIN: [(&str, u32); 10] =
            [("Tab", 9), ("ArrowUp", 38), ("ArrowDown", 40), ("ArrowLeft", 37), ("ArrowRight", 39), ("Home", 36), ("End", 35), ("PageUp", 33), ("PageDown", 34), ("Insert", 45)];
        if let Some((_, vk)) = PLAIN.iter().find(|(n, _)| *n == name) {
            return chord(name, name, *vk, "", "");
        }
        if let Some(n) = name.strip_prefix('F').filter(|n| (1..=2).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit())).and_then(|n| n.parse::<u32>().ok()) {
            return (1..=12).contains(&n).then(|| chord(name, name, 111 + n, "", "")).flatten();
        }
        let &[c] = name.as_bytes() else { return None };
        if c.is_ascii_alphabetic() {
            let up = c.to_ascii_uppercase();
            let shown = if mods & MOD_SHIFT != 0 { up } else { c } as char;
            return chord(&shown.to_string(), &format!("Key{}", up as char), u32::from(up), &shown.to_string(), "");
        }
        if c.is_ascii_digit() {
            return chord(name, &format!("Digit{name}"), u32::from(c), name, "");
        }
        const PUNCTUATION: [(u8, &str, u32); 11] = [
            (b'-', "Minus", 189),
            (b'=', "Equal", 187),
            (b',', "Comma", 188),
            (b'.', "Period", 190),
            (b'/', "Slash", 191),
            (b';', "Semicolon", 186),
            (b'\'', "Quote", 222),
            (b'[', "BracketLeft", 219),
            (b']', "BracketRight", 221),
            (b'\\', "Backslash", 220),
            (b'`', "Backquote", 192),
        ];
        let (_, code, vk) = PUNCTUATION.iter().find(|(p, ..)| *p == c)?;
        chord(name, code, *vk, name, "")
    }

    pub fn kind(&self) -> ChordKind {
        match self.key.as_str() {
            "Tab" | "ArrowUp" | "ArrowDown" | "ArrowLeft" | "ArrowRight" | "Enter" | "Escape" | "PageUp" | "PageDown" | "Home" | "End" => ChordKind::Navigation,
            _ if !self.text.is_empty() => ChordKind::Text,
            _ => ChordKind::Other,
        }
    }

    /// Input.dispatchKeyEvent's params: down, then up.
    pub fn events(&self) -> [Value; 2] {
        let up = json!({"type": "keyUp", "modifiers": self.mods, "key": self.key, "code": self.code, "windowsVirtualKeyCode": self.vk});
        let mut down = up.clone();
        down["type"] = json!(if self.text.is_empty() { "rawKeyDown" } else { "keyDown" });
        if !self.text.is_empty() {
            down["text"] = json!(self.text);
            down["unmodifiedText"] = json!(self.text);
        }
        if !self.command.is_empty() {
            down["commands"] = json!([self.command]);
        }
        [down, up]
    }
}

/// Chords, space separated: "Tab", "Shift+Tab", "ArrowDown ArrowDown Enter". ⌘C, ⌘V and ⌘X are
/// refused: the clipboard is the user's.
pub fn chords(keys: &str) -> Result<Vec<Chord>, String> {
    let mut out = Vec::new();
    for chord in keys.split_whitespace() {
        if out.len() >= CHORDS_MAX {
            return Err(format!("at most {CHORDS_MAX} keys a call"));
        }
        let mut parts: Vec<&str> = chord.split('+').collect();
        if parts.contains(&"") {
            return Err(format!("{chord:?}: an empty key name"));
        }
        let name = parts.pop().unwrap_or_default();
        let mut mods = 0;
        for part in parts {
            mods |= match part.to_ascii_lowercase().as_str() {
                "shift" => MOD_SHIFT,
                "control" | "ctrl" => MOD_CONTROL,
                "alt" | "option" => MOD_ALT,
                "meta" | "cmd" | "command" => MOD_META,
                _ => return Err(format!("{chord:?}: {part:?} is not a modifier (Shift, Control, Alt, Meta)")),
            };
        }
        let Some(mut k) = Chord::named(name, mods) else {
            return Err(format!(
                "{chord:?}: {name:?} is not a key Deckhand knows (named keys: Enter, Tab, Escape, Backspace, Delete, Space, ArrowUp/Down/Left/Right, Home, End, PageUp, PageDown, F1-F12; or one letter, digit or punctuation mark)"
            ));
        };
        if mods & MOD_META != 0 {
            match k.code.as_str() {
                "KeyC" | "KeyV" | "KeyX" => return Err(format!("{chord:?}: copy, cut and paste are refused (the clipboard is the user's)")),
                "KeyA" => k.command = "selectAll",
                _ => {}
            }
        }
        out.push(k);
    }
    if out.is_empty() { Err(r#"keys is empty (e.g. "Enter", "Shift+Tab")"#.into()) } else { Ok(out) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn user_keys_have_their_macos_codes() {
        let key = |s: &'static str| mac_key(&Keystroke::parse(s).unwrap());
        assert_eq!(key("a"), Some((0, 'a' as u16)));
        assert_eq!(key("shift-z"), Some((6, 'Z' as u16)));
        assert_eq!((key("0"), key("7"), key("!")), (Some((29, 48)), Some((26, 55)), Some((18, 49))));
        assert_eq!((key("enter"), key("f1"), key("f12"), key("up")), (Some((36, 13)), Some((122, 0xF704)), Some((111, 0xF70F)), Some((126, 0xF700))));
        assert_eq!((key("ö"), key("f13")), (None, None));
        assert_eq!((button_flag(0), button_flag(1), button_flag(2)), (16, 32, 64));
    }

    #[test]
    fn chords_are_read() {
        let list = chords("Shift+Tab a Shift+a Meta+A Control+b F5 /").unwrap();
        let got: Vec<_> = list.iter().map(|c| (c.key.as_str(), c.code.as_str(), c.text.as_str(), c.mods, c.kind())).collect();
        assert_eq!(
            got,
            [
                ("Tab", "Tab", "", MOD_SHIFT, ChordKind::Navigation),
                ("a", "KeyA", "a", 0, ChordKind::Text),
                ("A", "KeyA", "A", MOD_SHIFT, ChordKind::Text),
                ("A", "KeyA", "", MOD_META, ChordKind::Other),
                ("b", "KeyB", "", MOD_CONTROL, ChordKind::Other),
                ("F5", "F5", "", 0, ChordKind::Other),
                ("/", "Slash", "/", 0, ChordKind::Text),
            ]
        );
        assert_eq!(list[3].events()[0]["commands"], json!(["selectAll"]));
        assert_eq!(chords("Enter").unwrap()[0].events()[0]["type"], "keyDown");
        assert_eq!(chords("Backspace").unwrap()[0].events()[0]["commands"], json!(["deleteBackward"]));
        for bad in ["", "  ", "Meta+C", "cmd+v", "Command+x", "Hyper+a", "Shift+", "++", "F13", "F0", "enter", "ab", "é", "!"] {
            assert!(chords(bad).is_err(), "{bad}");
        }
        assert!(chords(&"a ".repeat(CHORDS_MAX)).is_ok() && chords(&"a ".repeat(CHORDS_MAX + 1)).is_err());
    }
}
