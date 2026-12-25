//! A script's command, as it reaches the host: read as the core would read it.

use deckhand_protocol::{command::Command, error::Refusal, message::read_command};

/// What a script wrote, or why it is no command.
pub fn read(text: &[u8]) -> Result<Command, Refusal> {
    match str::from_utf8(text) {
        Ok(text) => read_command(mend_halves(text).as_bytes()),
        Err(_) => read_command(text),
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
