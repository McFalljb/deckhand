//! GPUI's keys as an app reads them: sokol's `Keycode` names in lower case (src/app_tab.odin's
//! app_key_name). GPUI does not say which Shift, Ctrl or Alt went down: the left one.

use gpui_kit::{Keystroke, Modifiers};

/// A key by the character GPUI names it with: sokol's name, and whether that is with Shift down (a
/// US keyboard; GPUI names a shifted symbol by itself and drops the Shift).
fn printable(c: char) -> Option<(&'static str, bool)> {
    const PLAIN: [(&str, char, char); 21] = [
        ("0", '0', ')'),
        ("1", '1', '!'),
        ("2", '2', '@'),
        ("3", '3', '#'),
        ("4", '4', '$'),
        ("5", '5', '%'),
        ("6", '6', '^'),
        ("7", '7', '&'),
        ("8", '8', '*'),
        ("9", '9', '('),
        ("minus", '-', '_'),
        ("equal", '=', '+'),
        ("left_bracket", '[', '{'),
        ("right_bracket", ']', '}'),
        ("backslash", '\\', '|'),
        ("semicolon", ';', ':'),
        ("apostrophe", '\'', '"'),
        ("comma", ',', '<'),
        ("period", '.', '>'),
        ("slash", '/', '?'),
        ("grave_accent", '`', '~'),
    ];
    const LETTERS: [&str; 26] = ["a", "b", "c", "d", "e", "f", "g", "h", "i", "j", "k", "l", "m", "n", "o", "p", "q", "r", "s", "t", "u", "v", "w", "x", "y", "z"];
    if c.is_ascii_alphabetic() {
        return Some((LETTERS[usize::from(c.to_ascii_lowercase() as u8 - b'a')], c.is_ascii_uppercase()));
    }
    PLAIN.iter().find(|(_, plain, shifted)| c == *plain || c == *shifted).map(|(name, plain, _)| (*name, c != *plain))
}

fn named(key: &str) -> Option<&'static str> {
    const FUNCTION: [&str; 25] = ["f1", "f2", "f3", "f4", "f5", "f6", "f7", "f8", "f9", "f10", "f11", "f12", "f13", "f14", "f15", "f16", "f17", "f18", "f19", "f20", "f21", "f22", "f23", "f24", "f25"];
    Some(match key {
        "space" => "space",
        "escape" => "escape",
        "enter" => "enter",
        "tab" => "tab",
        "backspace" => "backspace",
        "insert" => "insert",
        "delete" => "delete",
        "right" => "right",
        "left" => "left",
        "down" => "down",
        "up" => "up",
        "pageup" => "page_up",
        "pagedown" => "page_down",
        "home" => "home",
        "end" => "end",
        _ => return FUNCTION.iter().find(|f| **f == key).copied(),
    })
}

/// A key's name and the modifiers down with it. None: sokol has no such key, so nothing is sent
/// (never another key).
pub fn key(k: &Keystroke) -> Option<(&'static str, Modifiers)> {
    if let Some(name) = named(&k.key) {
        return Some((name, k.modifiers));
    }
    let mut chars = k.key.chars();
    let (Some(c), None) = (chars.next(), chars.next()) else { return None };
    let (name, shifted) = printable(c)?;
    Some((name, Modifiers { shift: k.modifiers.shift || shifted, ..k.modifiers }))
}

/// What a key press types, if it does.
pub fn text(k: &Keystroke) -> Option<&str> {
    if k.modifiers.control || k.modifiers.platform {
        return None;
    }
    k.key_char.as_deref().filter(|t| !t.is_empty() && !t.contains(char::is_control))
}

/// The modifier keys that went down (true) or up between two states. ⌘ is Deckhand's.
pub fn modifier_keys(before: Modifiers, now: Modifiers) -> impl Iterator<Item = (&'static str, bool)> {
    [("left_shift", before.shift, now.shift), ("left_control", before.control, now.control), ("left_alt", before.alt, now.alt)]
        .into_iter()
        .filter(|(_, was, is)| was != is)
        .map(|(name, _, is)| (name, is))
}

/// The `mods` list.
pub fn mods(m: Modifiers) -> Vec<&'static str> {
    [("shift", m.shift), ("ctrl", m.control), ("alt", m.alt), ("cmd", m.platform)].into_iter().filter(|(_, on)| *on).map(|(name, _)| name).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_have_sokols_names() {
        let named = |s: &'static str| key(&Keystroke::parse(s).unwrap()).map(|(name, m)| (name, mods(m)));
        for (stroke, want) in [("a", "a"), ("7", "7"), ("space", "space"), ("pageup", "page_up"), ("f25", "f25"), ("-", "minus"), ("`", "grave_accent"), ("'", "apostrophe"), ("[", "left_bracket")] {
            assert_eq!(named(stroke), Some((want, vec![])), "{stroke}");
        }
        assert_eq!(named("shift-a"), Some(("a", vec!["shift"])));
        assert_eq!(named("ctrl-alt-up"), Some(("up", vec!["ctrl", "alt"])));
        // a shifted symbol is its key with Shift, so its release finds the press whatever Shift did
        assert_eq!((named("!"), named("?")), (Some(("1", vec!["shift"])), Some(("slash", vec!["shift"]))));
        assert_eq!((named("ö"), named("f26")), (None, None));
    }

    #[test]
    fn only_typed_text_is_text() {
        let typed = |s: &'static str, c: &str| text(&Keystroke { key_char: Some(c.into()), ..Keystroke::parse(s).unwrap() }).map(str::to_string);
        assert_eq!((typed("a", "a"), typed("alt-e", "é"), typed("space", " ")), (Some("a".into()), Some("é".into()), Some(" ".into())));
        assert_eq!((typed("enter", "\n"), typed("tab", "\t"), typed("ctrl-c", "c"), typed("cmd-v", "v")), (None, None, None, None));
    }
}
