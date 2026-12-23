//! The check of a script's command before it reaches the host.

use serde::Deserialize;
use serde_json::Value;

/// How deep a command's JSON may nest.
const MAX_DEPTH: usize = 64;

/// One command object, `{"type": …, …}`, on one line: what a host may put into a wire frame as it is.
#[derive(Debug, PartialEq, Eq)]
pub struct Command {
    pub text: String,
    /// It asks the user, whose time to answer isn't the script's. Read from the command itself, so a script can't
    /// claim it for another one.
    pub waits: bool,
}

/// Twice in one object is an error, so nobody can read another type than the one checked here.
#[derive(Deserialize)]
struct Head {
    #[serde(rename = "type")]
    kind: String,
    #[serde(default, rename = "kind")]
    prompt: Value,
}

impl Command {
    /// `None`: anything else than exactly one command.
    pub fn read(text: &[u8]) -> Option<Command> {
        let text = mend_halves(str::from_utf8(text).ok()?);
        // serde would take a list for the object, and skips what it doesn't know however deep it is
        if text.bytes().any(|byte| byte < b' ') || !text.trim_start().starts_with('{') || depth(&text) > MAX_DEPTH {
            return None;
        }
        let head: Head = serde_json::from_str(&text).ok()?;
        let waits = head.kind == "mod_ui_prompt" && (head.prompt == "input" || head.prompt == "pick");
        Some(Command { text, waits })
    }
}

/// Writes `\ufffd` for each half of a character that lost its other half. A script gets one by cutting an emoji in
/// two; `JSON.stringify` writes it as `\ud83d`, and no Rust program would accept the command.
fn mend_halves(text: &str) -> String {
    let mut text = text.as_bytes().to_vec();
    let mut at = 0;
    while let Some(found) = text.get(at..).and_then(|rest| rest.iter().position(|byte| *byte == b'\\')) {
        at += found;
        at += match (utf16_unit(&text[at..]), text.get(at + 6..).and_then(utf16_unit)) {
            (Some(0xD800..=0xDBFF), Some(0xDC00..=0xDFFF)) => 12,
            (Some(0xD800..=0xDFFF), _) => {
                text[at..at + 6].copy_from_slice(br"\ufffd");
                6
            }
            _ => 2, // the backslash and what it escapes
        };
    }
    String::from_utf8(text).expect("ASCII took the place of ASCII")
}

/// The unit that `text` starts with as `\uXXXX`.
fn utf16_unit(text: &[u8]) -> Option<u32> {
    let digits = text.strip_prefix(br"\u")?.get(..4)?;
    u32::from_str_radix(str::from_utf8(digits).ok()?, 16).ok()
}

/// How deep the JSON nests.
fn depth(text: &str) -> usize {
    let (mut depth, mut deepest, mut quoted, mut escaped) = (0_usize, 0, false, false);
    for byte in text.bytes() {
        match byte {
            _ if escaped => escaped = false,
            b'\\' => escaped = true,
            b'"' => quoted = !quoted,
            b'{' | b'[' if !quoted => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            b'}' | b']' if !quoted => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest
}
