//! Texts with a rule: bounded ones, paths, hashes and secrets. The rule is checked when one is made, so
//! whoever holds one needn't ask again.

use std::{fmt, str::FromStr};

use serde::{Deserialize, Deserializer, Serialize, Serializer, de::Error as _};

use crate::{
    id::{as_text, export_as, hex, no_ids},
    limits::{APP_LINE_BYTES_MAX, LINE_CHARS_MAX, PATH_BYTES_MAX, TEXT_BYTES_MAX, URL_BYTES_MAX},
    number::Count,
};

/// Why a text doesn't fit its rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BadText(pub &'static str);

impl fmt::Display for BadText {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.0)
    }
}
impl std::error::Error for BadText {}

macro_rules! texts {
    ($( $(#[$m:meta])* $name:ident $check:ident $typescript:literal $pattern:literal $(at most $max:ident)?; )*) => { $(
        $(#[$m])*
        #[derive(Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
        #[serde(transparent)]
        pub struct $name(String);
        impl $name {
            pub fn new(text: impl Into<String>) -> Result<Self, BadText> {
                let text = text.into();
                $check(&text).map(|()| Self(text))
            }
            pub fn as_str(&self) -> &str { &self.0 }
            pub fn into_string(self) -> String { self.0 }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { f.write_str(&self.0) }
        }
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result { fmt::Debug::fmt(&self.0, f) }
        }
        impl FromStr for $name {
            type Err = BadText;
            fn from_str(text: &str) -> Result<Self, BadText> { Self::new(text) }
        }
        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
                Self::new(String::deserialize(from)?).map_err(D::Error::custom)
            }
        }
        export_as!($name, stringify!($name), $typescript, { "type": "string", "pattern": $pattern $(, "maxLength": $max)? });
        no_ids!($name);
    )* };
}

texts! {
    /// A name, title or label: one line without control or invisible characters.
    Line line "string" "^[^\\x00-\\x1f\\x7f]*$" at most LINE_CHARS_MAX;
    /// What the user types or picks for a plugin: one line of up to 64 KiB.
    PromptLine prompt_line "string" "^[^\\x00-\\x1f\\x7f]*$" at most PROMPT_BYTES_MAX;
    /// The same, and it says something: a selector, an app's name. Nothing but spaces is refused.
    SomeLine some_line "string" "^[^\\x00-\\x1f\\x7f]*[^\\x00-\\x1f\\x7f\\s][^\\x00-\\x1f\\x7f]*$" at most LINE_CHARS_MAX;
    /// A heading in a document, by its id: `setup` or `#setup`.
    Heading heading "string" "^[^\\x00-\\x1f\\x7f]*[^\\x00-\\x1f\\x7f\\s#][^\\x00-\\x1f\\x7f]*$" at most LINE_CHARS_MAX;
    /// A web address as somebody typed it, `example.com` too, or a part of one. It can be longer than a line: at most
    /// `URL_BYTES_MAX`.
    WebAddress web_address "string" "^[^\\x00-\\x1f\\x7f]*[^\\x00-\\x1f\\x7f\\s][^\\x00-\\x1f\\x7f]*$";
    /// A prompt, a message, a file's text.
    Text text "string" "";
    /// The same, and it says something.
    SomeText some_text "string" "\\S";
    /// Where something is on the machine Deckhand runs on. Never what a sandbox calls it: that is a `GuestPath`, and neither
    /// becomes the other without a mount that says how. A browser and another machine aren't told it, so in what they are
    /// sent it is a field that can be left out.
    HostPath absolute "string" "^/[^\\x00]*$";
    /// Where something is inside a sandbox.
    GuestPath absolute "string" "^/[^\\x00]*$";
    /// A file or folder as a client names it: a whole path, one from the home folder (`~/notes`), one from
    /// the session's folder (`src/main.rs`), or the handle that a browser or another machine was given instead of
    /// the path (`@<32 digits>/src/main.rs`).
    /// `kind` tells them apart, so that a handle is never taken for a relative path.
    FileArg file_arg "string" "^[^\\x00]+$";
    /// One line of the protocol that an app's program speaks (`bridge`), byte for byte. Whoever it is for reads it.
    AppLine app_line "string" "^[^\\n]*$" at most APP_LINE_BYTES_MAX;
    /// An account of a harness, by the name the user gave it. Never its folder or e-mail address.
    AccountName line "string" "^[^\\x00-\\x1f\\x7f]*$" at most LINE_CHARS_MAX;
    /// Where a program listens: an address and a port, `127.0.0.1:7433` or `[::1]:7433`.
    SocketAddress socket_address "string" "^[^ ]+:[0-9]{1,5}$";
    /// Which harness: `pi`, `claude`, `codex`, `antigravity`, `copilot`, or another one that speaks ACP.
    HarnessId harness r#""pi" | "claude" | "codex" | "antigravity" | "copilot" | (string & {})"# "^[a-z][a-z0-9-]{0,31}$";
}

fn socket_address(text: &str) -> Result<(), BadText> {
    let fits = text.parse::<std::net::SocketAddr>().is_ok_and(|address| address.port() != 0);
    if fits { Ok(()) } else { Err(BadText("an address and a port, like 127.0.0.1:7433 or [::1]:7433")) }
}

fn harness(text: &str) -> Result<(), BadText> {
    let plain = text.len() <= 32 && text.starts_with(|c: char| c.is_ascii_lowercase());
    let plain = plain && text.bytes().all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-');
    if plain { Ok(()) } else { Err(BadText("a harness is a short lower-case word, like pi or claude")) }
}

/// The limit counts UTF-8 bytes, not keystrokes or characters.
pub const PROMPT_BYTES_MAX: usize = 64 << 10;

fn prompt_line(text: &str) -> Result<(), BadText> {
    if text.len() > PROMPT_BYTES_MAX || text.chars().any(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}')) {
        return Err(BadText("one line of at most 64 KiB, without control characters"));
    }
    Ok(())
}

fn line(text: &str) -> Result<(), BadText> {
    if text.chars().any(unseen) {
        return Err(BadText("one line, without control or invisible characters"));
    }
    if text.chars().count() > LINE_CHARS_MAX { Err(BadText("longer than a line may be (512 characters)")) } else { Ok(()) }
}

fn says_something(text: &str) -> Result<(), BadText> {
    if text.trim().is_empty() { Err(BadText("empty, or only spaces")) } else { Ok(()) }
}
fn some_line(text: &str) -> Result<(), BadText> {
    line(text).and_then(|()| says_something(text))
}
fn some_text(it: &str) -> Result<(), BadText> {
    text(it).and_then(|()| says_something(it))
}
fn heading(text: &str) -> Result<(), BadText> {
    line(text)?;
    if text.chars().all(|c| c == '#' || c.is_whitespace()) { Err(BadText("a heading's id, like setup")) } else { Ok(()) }
}
fn web_address(text: &str) -> Result<(), BadText> {
    if text.chars().any(unseen) {
        return Err(BadText("one line, without control or invisible characters"));
    }
    if text.len() > URL_BYTES_MAX { Err(BadText("longer than a web address may be (64 KiB)")) } else { says_something(text) }
}

/// How many bytes this takes in a message: as JSON has it, with its escape.
pub fn as_sent(c: char) -> usize {
    match c {
        '"' | '\\' | '\n' | '\r' | '\t' | '\u{8}' | '\u{c}' => 2,
        '\0'..='\u{1f}' => 6,
        _ => c.len_utf8(),
    }
}
fn text(text: &str) -> Result<(), BadText> {
    // (it takes six bytes for one at most)
    if text.len() > TEXT_BYTES_MAX / 6 && text.chars().map(as_sent).sum::<usize>() > TEXT_BYTES_MAX { Err(BadText("larger than one command may carry (8 MiB)")) } else { Ok(()) }
}

fn app_line(text: &str) -> Result<(), BadText> {
    if text.contains('\n') {
        return Err(BadText("one line, without a line end"));
    }
    if text.len() > APP_LINE_BYTES_MAX as usize { Err(BadText("longer than a line to or from an app may be")) } else { Ok(()) }
}

fn some_path(text: &str) -> Result<(), BadText> {
    if text.is_empty() || text.contains('\0') || text.len() > PATH_BYTES_MAX {
        return Err(BadText("not a path: empty, too long, or with a zero byte"));
    }
    Ok(())
}

fn absolute(text: &str) -> Result<(), BadText> {
    some_path(text)?;
    if text.starts_with('/') { Ok(()) } else { Err(BadText("a whole path, starting with /")) }
}

fn file_arg(text: &str) -> Result<(), BadText> {
    some_path(text)?;
    if text.starts_with('@') && handle(text).is_none() {
        return Err(BadText("not a handle: @, 32 digits 0-9 a-f, and a path inside it"));
    }
    Ok(())
}

/// Control characters, line ends, and those that change how others are read without being seen.
pub fn unseen(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{ad}' | '\u{61c}' | '\u{180e}' | '\u{200b}'..='\u{200f}' | '\u{2028}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}')
}

/// At most `max` bytes of a text. Where it was longer, it ends with an ellipsis.
pub(crate) fn cut(mut text: String, max: usize) -> String {
    if text.len() > max {
        text.truncate(text.floor_char_boundary(max - '…'.len_utf8()));
        text.push('…');
        text.shrink_to_fit();
    }
    text
}
impl Text {
    /// At most `max` bytes of it.
    pub(crate) fn cut(self, max: usize) -> Self {
        Self(cut(self.0, max))
    }
}

/// Unseen characters go, and white space and control characters are one space.
fn one_line(text: &str) -> String {
    let spaced: String = text.chars().map(|c| if c.is_whitespace() || c.is_control() { ' ' } else { c }).filter(|c| !unseen(*c)).collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

impl Line {
    /// At most `max` bytes of it.
    pub fn cut(self, max: usize) -> Self {
        Self(cut(self.0, max))
    }
    /// What somebody wrote, as one line. One that is a line already stays as it is, and nothing is cut: too long is refused.
    pub fn of(text: &str) -> Result<Self, BadText> {
        Self::new(if text.chars().any(unseen) { one_line(text) } else { text.into() })
    }
    /// The same of a text, and of a long one whole words: half a key doesn't look like one, and wouldn't be hidden. `None`: there are none.
    pub fn of_words(text: &str) -> Option<Self> {
        let (mut all, mut room) = (String::new(), LINE_CHARS_MAX + 1);
        for word in text.split(|c: char| c.is_whitespace() || c.is_control()).filter(|word| !word.is_empty()) {
            let Some(rest) = room.checked_sub(word.chars().count() + 1) else { break };
            room = rest;
            all += word;
            all.push(' ');
        }
        Self::of(all.trim_end()).ok().filter(|line| !line.as_str().is_empty())
    }
    /// What another program or machine calls something, made to fit: one line, and a long one is cut with an ellipsis.
    pub fn cleaned(text: &str) -> Self {
        let mut words = one_line(text);
        if let Some((cut, _)) = words.char_indices().nth(LINE_CHARS_MAX) {
            let (before, _) = words[..cut].char_indices().next_back().expect("the limit isn't 0");
            words.truncate(before);
            words.push('…');
        }
        Self(words)
    }
}

impl From<SomeText> for Text {
    fn from(text: SomeText) -> Self {
        Self(text.0)
    }
}

/// What a `FileArg` is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind<'a> {
    Whole(&'a str),
    /// From the home folder, without `~/`.
    Home(&'a str),
    /// From the caller's session's folder.
    Relative(&'a str),
    /// In a checkout the core showed that browser, and a path in it.
    Handle {
        checkout: [u8; 16],
        inside: &'a str,
    },
}

fn handle(text: &str) -> Option<FileKind<'_>> {
    let (checkout, inside) = match text.strip_prefix('@')?.split_once('/') {
        Some((_, "")) => return None,
        Some(parts) => parts,
        None => (&text[1..], ""),
    };
    Some(FileKind::Handle { checkout: hex(checkout)?, inside })
}

impl FileArg {
    pub fn kind(&self) -> FileKind<'_> {
        let text = self.as_str();
        match text.strip_prefix('~') {
            Some("") => FileKind::Home(""),
            Some(rest) if rest.starts_with('/') => FileKind::Home(&rest[1..]),
            _ if text.starts_with('/') => FileKind::Whole(text),
            _ => handle(text).unwrap_or(FileKind::Relative(text)),
        }
    }
}

impl From<HostPath> for FileArg {
    fn from(path: HostPath) -> Self {
        Self(path.0)
    }
}

/// A SHA-256, in lower-case digits.
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Sha256(pub [u8; 32]);

impl fmt::Display for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.iter().try_for_each(|byte| write!(f, "{byte:02x}"))
    }
}
impl fmt::Debug for Sha256 {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        fmt::Display::fmt(self, f)
    }
}
impl FromStr for Sha256 {
    type Err = BadText;
    fn from_str(text: &str) -> Result<Self, BadText> {
        hex(text).map(Self).ok_or(BadText("a SHA-256 is 64 digits 0-9 a-f"))
    }
}
as_text!(Sha256, "^[0-9a-f]{64}$");

/// A token or key. It travels, and is never printed.
#[derive(Clone, PartialEq, Eq, Serialize, Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(transparent)]
pub struct Secret(String);

impl Secret {
    pub fn new(secret: impl Into<String>) -> Self {
        Self(secret.into())
    }
    /// The secret itself: to compare in constant time, or to hash. Never to print.
    pub fn reveal(&self) -> &str {
        &self.0
    }
}
impl fmt::Debug for Secret {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("<secret>")
    }
}
no_ids!(Secret);

/// A moment, in milliseconds since 1970: within the 200,000 years that JavaScript counts exactly.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
#[serde(transparent)]
pub struct Wall(i64);

impl Wall {
    const MAX: i64 = Count::MAX.get() as i64;
    /// The nearest one there is.
    pub fn at(ms: i64) -> Self {
        Self(ms.clamp(-Self::MAX, Self::MAX))
    }
    pub fn ms(self) -> i64 {
        self.0
    }
}
impl<'de> Deserialize<'de> for Wall {
    fn deserialize<D: Deserializer<'de>>(from: D) -> Result<Self, D::Error> {
        let ms = i64::deserialize(from)?;
        if Self::at(ms).0 == ms { Ok(Self(ms)) } else { Err(D::Error::custom("a moment too far away")) }
    }
}
export_as!(Wall, "Wall", "number", { "type": "integer", "minimum": -Wall::MAX, "maximum": Wall::MAX });
no_ids!(Wall);

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    #[test]
    fn a_plugin_reply_is_one_line_of_at_most_64_kib() {
        let fits = |line: &str| {
            let answer = serde_json::json!({"accepted": true, "value": line});
            serde_json::from_value::<crate::command::automation::PluginPromptAnswer>(answer).is_ok()
        };
        let full = "ä".repeat(32768);
        assert!(fits(&full));
        assert!(!fits(&(full + "a")));
        for bad in ["a\nb", "a\rb", "a\tb", "a\u{2028}b"] {
            assert!(!fits(bad));
        }
    }

    #[test]
    fn a_line_is_one_line() {
        assert!(Line::new("a".repeat(LINE_CHARS_MAX)).is_ok() && Line::new("ä".repeat(LINE_CHARS_MAX)).is_ok());
        assert!(Line::new("a".repeat(LINE_CHARS_MAX + 1)).is_err());
        for bad in ["a\nb", "a\tb", "a\u{202e}b", "a\u{200b}", "\u{1b}[0m", "a\u{2028}b"] {
            assert!(Line::new(bad).is_err(), "{bad:?}");
        }
        assert_eq!(Line::cleaned("  Fix\n\tthe\u{202e}  build \u{1b}[0m").as_str(), "Fix the build [0m");
        assert_eq!(Line::cleaned("a\u{7}b\u{200b}c").as_str(), "a bc");
        // What was written for it is never cut, and stays as it is if it fits.
        assert_eq!((Line::of("one\n two\u{200b}").unwrap().as_str(), Line::of(" a  b ").unwrap().as_str()), ("one two", " a  b "));
        assert!(Line::of(&"a".repeat(LINE_CHARS_MAX)).is_ok() && Line::of(&"a\n".repeat(LINE_CHARS_MAX)).is_err());
    }

    #[test]
    fn a_text_ends_where_its_limit_is() {
        assert!(Text::new("a".repeat(TEXT_BYTES_MAX)).is_ok());
        assert!(Text::new("a".repeat(TEXT_BYTES_MAX + 1)).is_err());
        // as large as it is on its way, or no message would have room for it
        for piece in ["\n", "\"", "\\", "\u{8}\u{c}\r\t", "\u{1}", "\u{7f}ä𝄞\u{2028}"] {
            let size = serde_json::to_string(piece).unwrap().len() - 2;
            let fits = piece.repeat(TEXT_BYTES_MAX / size) + &"a".repeat(TEXT_BYTES_MAX % size);
            assert!(Text::new(fits.clone()).is_ok() && Text::new(fits + "a").is_err(), "{piece:?}");
        }
    }

    #[test]
    fn a_handle_is_never_a_relative_path() {
        let digits = "0123456789abcdef0123456789abcdef";
        let whole = format!("@{digits}/src/a b.rs");
        assert!(matches!(FileArg::new(&whole).unwrap().kind(), FileKind::Handle { inside: "src/a b.rs", .. }));
        assert!(matches!(FileArg::new(format!("@{digits}")).unwrap().kind(), FileKind::Handle { inside: "", .. }));
        for bad in ["@", "@x/y", "@0123/src", &format!("@{digits}/"), &format!("@{}/a", digits.to_uppercase()), "", "a\0b"] {
            assert!(FileArg::new(*Box::new(bad)).is_err(), "{bad:?}");
        }
        assert_eq!(FileArg::new("~/notes").unwrap().kind(), FileKind::Home("notes"));
        assert_eq!(FileArg::new("~").unwrap().kind(), FileKind::Home(""));
        assert_eq!(FileArg::new("~other/notes").unwrap().kind(), FileKind::Relative("~other/notes"));
        assert_eq!(FileArg::new("/etc").unwrap().kind(), FileKind::Whole("/etc"));
        assert_eq!(FileArg::new("src").unwrap().kind(), FileKind::Relative("src"));
        assert!(HostPath::new("src").is_err() && HostPath::new("/").is_ok());
    }

    #[test]
    fn a_secret_is_not_printed() {
        assert_eq!(format!("{:?}", Some(Secret::new("hunter2"))), "Some(<secret>)");
    }

    proptest! {
        #[test]
        fn a_cleaned_line_is_a_line(text in any::<String>(), long in 0usize..700) {
            let line = Line::cleaned(&format!("{text}{}", "x".repeat(long)));
            prop_assert!(Line::new(line.as_str()).is_ok());
            prop_assert_eq!(Line::cleaned(line.as_str()), line);
        }
    }
}
