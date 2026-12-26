//! One note is one line of a list, with its id in a comment at the end:
//!
//! `- [v:2 src:agent at:2026-12-26T10:25:00Z by:agt_3 in:codex refs:conv_0199ab pinned] The text. <!-- ^note_1f2e3d4c -->`
//!
//! **What stands there that isn't known here stays, byte for byte,** also when the note is changed: other words in the head, how many
//! spaces, whatever comes after the id. A line that isn't a note is nobody's business here. The text is never read for anything: one that
//! names another note (`^note_…`) is a text.
//!
//! | Word | Says |
//! |---|---|
//! | `v` | Which version this is, from 1 |
//! | `src` | Who wrote the text: `user`, `agent`, `atlas`, or `job`, and that stays so whoever writes it anew |
//! | `by`, `in` | Of an agent: which one, and its harness |
//! | `at` | When the text was written |
//! | `refs` | The chats that it came from, the newest last, with commas between them |
//! | `error` | The error that it answers |
//! | `pinned`, `locked` | That it is |

use std::ops::Range;

use deckhand_protocol::{
    id::{ConversationId, NoteId},
    memory::{NoteRef, NoteRev},
};
use sha2::Digest;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    raw: String,
    /// What stands between the first brackets.
    head: Range<usize>,
    text: Range<usize>,
    pub id: NoteId,
}
/// What a word of the head becomes: `v:2`, or `pinned` without anything after it. `None`: it goes.
pub type Word<'a> = (&'a str, Option<String>);

impl Line {
    /// `None`: it isn't a note, or nobody can say which one.
    pub fn read(raw: &[u8]) -> Option<Self> {
        let raw = std::str::from_utf8(raw).ok()?;
        let head = raw.len() - raw.trim_start().strip_prefix("- [")?.len();
        let head = head..head + raw[head..].find(']')?;
        let rest = head.end + 1;
        let mark = rest + raw[rest..].rfind(MARK)?;
        let (id, _) = raw[mark + MARK.len()..].split_once("-->")?;
        let id = NoteId::named(id.trim().strip_prefix("note_")?).ok()?;
        let text = raw[rest..mark].trim();
        let from = rest + raw[rest..mark].find(text)?;
        let text = from..from + text.len();
        (!text.is_empty() && !raw[text.clone()].contains(MARK)).then(|| Self { raw: raw.into(), head, text, id })
    }
    /// A new one. `text`: one line, and `scan` has let it in.
    pub fn new(id: &NoteId, words: &[Word<'_>], text: &str) -> Self {
        Self::read(format!("- [v:1] {text} {MARK}{id} -->").as_bytes()).expect("a text on one line, without a mark").with(words, None)
    }
    /// The same note with other words, and with another text if there is one.
    pub fn with(&self, words: &[Word<'_>], text: Option<&str>) -> Self {
        let mut head = self.raw[self.head.clone()].to_string();
        for (key, value) in words {
            let mut new = value.as_ref().map(|value| if value.is_empty() { key.to_string() } else { format!("{key}:{}", written(value)) });
            // (the last one first, so that the places of the others stay)
            let all: Vec<_> = words_in(&head).filter(|(_, word)| is_word(word, key)).map(|(at, word)| at..at + word.len()).collect();
            for (n, at) in all.into_iter().enumerate().rev() {
                match new.take_if(|_| n == 0) {
                    Some(new) => head.replace_range(at, &new),
                    None => head.replace_range(at.start - usize::from(head[..at.start].ends_with(' '))..at.end, ""),
                }
            }
            if let Some(new) = new {
                head = format!("{head}{}{new}", if head.is_empty() || head.ends_with(' ') { "" } else { " " });
            }
        }
        let (raw, own) = (&self.raw, &self.raw[self.text.clone()]);
        let raw = [&raw[..self.head.start], &head, &raw[self.head.end..self.text.start], text.unwrap_or(own), &raw[self.text.end..]].concat();
        Self::read(raw.as_bytes()).expect("only what is between the marks was changed")
    }

    pub fn raw(&self) -> &[u8] {
        self.raw.as_bytes()
    }
    pub fn text(&self) -> &str {
        &self.raw[self.text.clone()]
    }
    /// Its name with this very line: whoever changes it says that they have seen this.
    pub fn name(&self) -> NoteRef {
        let hash = sha2::Sha256::digest(self.raw());
        NoteRef { note: self.id.clone(), rev: NoteRev([hash[0], hash[1], hash[2], hash[3]]) }
    }
    /// What a word of the head says. An empty one: it is there, and says nothing more.
    pub fn word(&self, key: &str) -> Option<String> {
        words_in(&self.raw[self.head.clone()]).find(|(_, word)| is_word(word, key)).map(|(_, word)| read(word[key.len()..].trim_start_matches(':')))
    }
    pub fn is(&self, word: &str) -> bool {
        self.word(word).is_some()
    }
    /// It stays that, whoever writes it anew.
    pub fn is_a_jobs(&self) -> bool {
        self.word("src").as_deref() == Some("job")
    }
    /// The chats that it came from.
    pub fn chats(&self) -> Vec<ConversationId> {
        self.word("refs").iter().flat_map(|refs| refs.split(',')).filter_map(|one| one.parse().ok()).collect()
    }
}
const MARK: &str = "<!-- ^";

fn words_in(head: &str) -> impl Iterator<Item = (usize, &str)> {
    head.split_whitespace().map(|word| (word.as_ptr() as usize - head.as_ptr() as usize, word))
}
fn is_word(word: &str, key: &str) -> bool {
    word.strip_prefix(key).is_some_and(|rest| rest.is_empty() || rest.starts_with(':'))
}
/// Only what can't end the word or the head by itself: all else as `%20`.
fn written(value: &str) -> String {
    let is_plain = |byte: u8| byte.is_ascii_alphanumeric() || b"-_.:/#@,+=~*?".contains(&byte);
    value.bytes().map(|byte| if is_plain(byte) { char::from(byte).to_string() } else { format!("%{byte:02X}") }).collect()
}
fn read(value: &str) -> String {
    let mut parts = value.split('%');
    let mut bytes = parts.next().unwrap_or_default().as_bytes().to_vec();
    for part in parts {
        let byte = part.get(..2).filter(|digits| digits.bytes().all(|byte| byte.is_ascii_hexdigit())).and_then(|digits| u8::from_str_radix(digits, 16).ok());
        bytes.push(byte.unwrap_or(b'%'));
        bytes.extend(part[if byte.is_some() { 2 } else { 0 }..].bytes());
    }
    String::from_utf8_lossy(&bytes).into_owned()
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const ONE: &str = "- [odd:word v:2 src:agent locked refs:conv_a1,other_b2] Tabs, see ^note_00aa11 [x]. <!-- ^note_a1b2c3d4 -->";
    fn line(raw: &str) -> Line {
        Line::read(raw.as_bytes()).unwrap_or_else(|| panic!("no note: {raw}"))
    }

    #[test]
    fn a_line_is_read_and_what_isnt_a_note_is_left_alone() {
        let note = line(ONE);
        assert_eq!((note.id.to_string(), note.text(), note.word("v")), ("note_a1b2c3d4".into(), "Tabs, see ^note_00aa11 [x].", Some("2".into())));
        assert_eq!(note.word("refs").as_deref(), Some("conv_a1,other_b2"));
        assert_eq!(note.chats(), ["conv_a1".parse().unwrap()]);
        assert!(note.is("locked") && !note.is("pinned") && !note.is("lock"));
        for none in [
            "",
            "- a list",
            "# notes",
            "- [v:1] <!-- ^note_a1b2c3d4 -->",
            "- [v:1] Two. <!-- ^note_a1b2c3 --> <!-- ^note_d4e5f6 -->",
            "- [v:1] No end. <!-- ^note_a1b2c3",
            "- [v:1] Other. <!-- ^x -->",
        ] {
            assert_eq!(Line::read(none.as_bytes()), None, "{none}");
        }
        assert_eq!(Line::read(b"- [v:1] \xff <!-- ^note_a1b2c3 -->"), None);
    }

    #[test]
    fn what_is_said_of_it_is_read_again() {
        let words = [
            ("src", Some("atlas".into())),
            ("by", Some("agt_3".into())),
            ("at", Some("2026-12-26T10:25:00Z".into())),
            ("refs", Some("conv_0199-ab:c/d.e,other_01".into())),
            ("error", Some("a ] b\n100% <!-- %41 ü".into())),
            ("pinned", Some(String::new())),
        ];
        let note = Line::new(&NoteId::named("1f2e3d4c").unwrap(), &words, "One [fact].");
        assert_eq!(note.chats(), ["conv_0199-ab:c/d.e".parse().unwrap()]);
        assert_eq!(note.word("error").as_deref(), Some("a ] b\n100% <!-- %41 ü"));
        assert!(note.is("pinned") && note.text() == "One [fact]." && !note.raw().contains(&b'\n'));
        assert_eq!(line(std::str::from_utf8(note.raw()).unwrap()), note);
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(2000))]
        /// Whatever stands in the line: what isn't changed stays as it was, and what was changed and set back is the same line.
        #[test]
        fn every_byte_that_isnt_changed_stays(
            before in "[ \t]{0,2}", odd in "[a-z]{2,5}(:[^ \t\\]\r\n]{0,4})?", gap in "[ \t]{1,3}", after in "[ \t\r]{0,2}|  \\(archived\\)", text in "[a-z\\]\\[^é]{1,9}", new in "[a-z]{1,9}",
        ) {
            prop_assume!(!is_word(&odd, "pinned") && !is_word(&odd, "locked"));
            let whole = |head: &str, text: &str| format!("{before}- [{odd}{gap}v:3{head}]{gap}{text}{gap}<!-- ^note_a1b2c3 -->{after}");
            let note = line(&whole("", &text));
            let pinned = note.with(&[("pinned", Some(String::new()))], None);
            let bytes = |line: &Line| String::from_utf8(line.raw().into()).unwrap();
            prop_assert_eq!(bytes(&pinned), whole(" pinned", &text));
            prop_assert_eq!(&pinned.with(&[("pinned", None)], None), &note);
            prop_assert_eq!(bytes(&note.with(&[], Some(&new))), whole("", &new));
            let four = note.with(&[("v", Some("4".into()))], None);
            prop_assert_eq!(bytes(&four), whole("", &text).replacen("v:3", "v:4", 1));
            prop_assert_ne!(four.name().rev, note.name().rev);
        }
    }
}
