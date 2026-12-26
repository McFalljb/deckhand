//! v1's notes: `USER.md` and `recall/*.md`, one line each, those it took away in `ARCHIVE.md`, and what may never come back in
//! `FORGOTTEN.md`. Other files in that folder aren't notes: they stay, and can be searched where they are.
//!
//! Whether a note comes in isn't decided here. [`V1::is_forgotten`](super::V1::is_forgotten) says what v1 would.

use std::path::{Path, PathBuf};

use deckhand_files::read::Links;

use super::fields::At;
use super::{Entry, Found, Lost, MIB, Not, Unread, bytes, each, folder_names, here, own, unchanged};

#[derive(Clone, Debug, PartialEq)]
pub struct Notes {
    pub folder: PathBuf,
    /// `USER.md`: those that every agent got at its start.
    pub user: Found<Vec<Note>>,
    pub recall: Found<Vec<Entry<Vec<Note>>>>,
    /// Those that were replaced, archived or forgotten. **It has the text of forgotten ones, too.**
    pub archive: Found<Vec<Note>>,
    pub forgotten: Found<Vec<Forgotten>>,
}

/// One, with what v1 wrote about it as it stands there.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    /// Counted from 1.
    pub line: usize,
    pub id: String,
    /// With its `[scope: …]`, if it has one.
    pub text: String,
    pub kind: String,
    pub version: i64,
    pub source: String,
    pub is_locked: bool,
    /// What v1 left of the project's name: only letters, digits and `-_.`, and of those the first 48. Two projects can have the same.
    pub project: String,
    /// `kind=text`: the error that it answers.
    pub trigger: String,
    pub refs: Vec<String>,
    /// What is behind its id: in the archive when it got there, and why.
    pub end: String,
}

/// What may not be saved again.
#[derive(Clone, Debug, PartialEq)]
pub struct Forgotten {
    /// As [`folded`] leaves it.
    pub text: String,
    /// Of the note that it was. Without one the user wrote this line.
    pub id: Option<String>,
}

/// `folder`: `memory` in the main folder. One that can't be listed isn't one without notes, nor is a link: v1 takes none here.
pub fn read(folder: &Path) -> Found<Notes> {
    let file = |name: &str| here(|at| notes(&folder.join(name), at));
    let read = |_: &[String]| Notes {
        user: file("USER.md"),
        recall: recall(&folder.join("recall")),
        archive: here(|at| {
            let archive = notes(&folder.join("ARCHIVE.md"), at)?;
            for note in archive.iter().filter(|note| !note.end.ends_with(')')) {
                at.within(format_args!("line {}", note.line), |at| at.lose("it isn't whole: v1 writes behind each why it is there"));
            }
            Ok(archive)
        }),
        forgotten: here(|at| forgotten(&folder.join("FORGOTTEN.md"), at)),
        folder: folder.into(),
    };
    here(|at| own(folder).and_then(|()| unchanged(folder, |name| name.ends_with(".md"), at, read)))
}

/// Every name in it is of notes, whatever its letters, or is in `left`.
fn recall(folder: &Path) -> Found<Vec<Entry<Vec<Note>>>> {
    own(folder)?;
    let is_notes = |name: &str| name.to_ascii_lowercase().ends_with(".md") && !folder.join(name).is_dir();
    let mut found = each(folder, is_notes, notes)?;
    found.left = folder_names(folder, &mut At::default())?.into_iter().filter(|name| !is_notes(name)).collect();
    Ok(found)
}

/// What `one` makes of each line that isn't empty. A line has its end, unless it is the last one and has none.
fn lines<T>(file: &Path, at: &mut At, mut one: impl FnMut(usize, &str, &mut At) -> Option<T>) -> Result<Vec<T>, Not> {
    let file = bytes(file, Links::Refuse, 2 * MIB)?;
    let lines = file.split_inclusive(|byte| *byte == b'\n').enumerate().filter(|(_, line)| !line.trim_ascii().is_empty());
    let read = |(before, line)| {
        at.within(format_args!("line {}", before + 1), |at| match std::str::from_utf8(line) {
            Ok(line) => one(before + 1, line, at),
            Err(_) => {
                at.lose("it isn't text");
                None
            }
        })
    };
    Ok(lines.filter_map(read).collect())
}

fn notes(file: &Path, at: &mut At) -> Result<Vec<Note>, Not> {
    lines(file, at, |number, line, at| {
        let note = note(line, at);
        if note.is_none() {
            at.lose("it isn't a note as v1 writes one");
        }
        note.map(|note| Note { line: number, ..note })
    })
}

/// `- [kind:fact v:2 src:user locked project:x trigger:y refs:a,b] The text. <!-- ^mem_0a1b2c3d --> (archived 2026-12-26)`
fn note(line: &str, at: &mut At) -> Option<Note> {
    let (about, rest) = line.trim().strip_prefix("- [")?.split_once(']')?;
    let (text, id) = rest.rsplit_once("<!-- ^")?;
    let (id, end) = id.split_once("-->")?;
    if text.contains("<!-- ^") {
        return None; // (there are two on this line)
    }
    if text.split_once(']').is_some_and(|(before, _)| !before.contains('[')) {
        at.lose("its text has a `]` alone, so what stands before that may have been said of the note");
    }
    let mut note = Note { id: id_of(id.trim())?.into(), text: text.trim().into(), end: end.trim().into(), kind: "fact".into(), version: 1, source: "agent".into(), ..Note::default() };
    if about.trim().is_empty() || note.text.is_empty() {
        at.lose("there is nothing in it, or nothing that says what it is");
    }
    // (what stands there is taken as it is, but what v1 doesn't write is told: two words can have grown together)
    for word in about.split_whitespace() {
        let (key, value) = word.split_once(':').unwrap_or((word, ""));
        let is_right = match key {
            "refs" => value.split(',').all(|one| one.strip_prefix("sess_").is_some_and(|one| one.bytes().all(|byte| byte.is_ascii_hexdigit() || b"#@-".contains(&byte)))),
            "kind" => ["fact", "preference", "lesson", "project"].contains(&value),
            "src" => ["user", "user_approved", "agent", "atlas_auto", "tool_output", "web", "job", "pasted"].contains(&value),
            "trigger" => value.split_once('=').is_some_and(|(of, what)| ["err_sig", "op_class", "path_glob"].contains(&of) && !what.is_empty() && !what.contains("refs:")),
            _ => value.bytes().all(|byte| byte.is_ascii_alphanumeric() || b"-_.".contains(&byte)),
        };
        if !is_right {
            at.lose("a word before its text isn't one that v1 writes");
        }
        match (key, value) {
            ("locked", "") => note.is_locked = true,
            ("kind", kind) => note.kind = kind.into(),
            ("src", source) => note.source = source.into(),
            ("project", project) => note.project = project.into(),
            ("trigger", trigger) => note.trigger = trigger.into(),
            ("refs", refs) => note.refs.extend(refs.split(',').filter(|one| !one.is_empty()).map(Into::into)),
            ("v", version) if version.parse().is_ok_and(|version: i64| version > 0) => note.version = version.parse().expect("it is one"),
            _ => at.lose("there is a word before its text that says nothing to v1"),
        }
    }
    Some(note)
}

fn id_of(id: &str) -> Option<&str> {
    let number = id.strip_prefix("mem_")?;
    ((6..=32).contains(&number.len()) && number.bytes().all(|byte| matches!(byte, b'0'..=b'9' | b'a'..=b'f'))).then_some(id)
}

/// Each line that isn't surely what somebody meant to have forgotten is in `lost`, and what can be told of it counts all the same.
fn forgotten(file: &Path, at: &mut At) -> Result<Vec<Forgotten>, Not> {
    let read = lines(file, at, |_, line, at| {
        let (text, id) = without_date(line);
        let is_remark = line.trim_start().starts_with('#');
        // v1 ends each with a date, an id and a new line. The user can have written one without the first two. A text may name another
        // note, but if such an end is in the middle, two lines have grown together
        let is_two = text.split_inclusive(')').any(|part| without_date(&format!("-{part}")).1.is_some());
        let is_whole = if line.contains("^mem_") || text != line.trim() { id.is_some() && !is_two && !is_remark } else { line.ends_with('\n') };
        if !is_whole {
            at.lose("it isn't whole, so nobody knows what was to be forgotten");
        }
        (!is_remark).then(|| Forgotten { text: folded(text), id: id.map(Into::into) })
    })?;
    if read.is_empty() && at.lost.is_empty() {
        return Err(Not::Readable("there is nothing in it, and v1 only ever adds to it".into()));
    }
    Ok(read)
}

/// A line of `FORGOTTEN.md` without the `(2026-12-26, ^mem_0a1b2c3d)` that v1 puts behind it.
fn without_date(line: &str) -> (&str, Option<&str>) {
    let line = line.trim();
    let end = line.strip_suffix(')').and_then(|line| line.rsplit_once('('));
    let Some((text, end)) = end.filter(|(text, end)| !text.is_empty() && end.len() >= 10 && end.as_bytes()[4] == b'-' && end.as_bytes()[7] == b'-') else {
        return (line, None);
    };
    (text, end.rsplit_once(", ^").and_then(|(_, id)| id_of(id)))
}

/// As v1 compares texts: on one line, with single spaces, without the bullet and in small letters.
pub fn folded(text: &str) -> String {
    // (the ones that v1 knows; others stay as they are)
    let is_space = |letter: char| matches!(letter, ' ' | '\t' | '\n' | '\r' | '\u{a0}' | '\u{2000}'..='\u{200a}' | '\u{2028}' | '\u{2029}' | '\u{202f}' | '\u{205f}' | '\u{3000}');
    let line = text.split(is_space).filter(|word| !word.is_empty()).collect::<Vec<_>>().join(" ");
    line.strip_prefix("- ").unwrap_or(&line).trim().chars().filter_map(|letter| letter.to_lowercase().next()).collect()
}

impl Notes {
    pub(super) fn is_forgotten(&self, text: &str, id: Option<&str>) -> Result<bool, Not> {
        let all = match &self.forgotten {
            Err(Not::Missing) => return Ok(false),
            all => all.as_ref().map_err(Clone::clone)?,
        };
        let text = folded(text);
        // (v1 takes no notice of one shorter than three bytes, and finds one inside a longer text from eight on)
        let is_it = |one: &Forgotten| id.is_some() && one.id.as_deref() == id || one.text.len() >= 3 && one.text == text || one.text.len() >= 8 && text.contains(&one.text);
        match all.lost.first() {
            _ if all.it.iter().any(is_it) => Ok(true),
            Some(lost) => Err(Not::Readable(format!("{} of FORGOTTEN.md: {}", lost.what, lost.why))),
            None => Ok(false),
        }
    }
}

impl Unread for Vec<Note> {}
impl Unread for Vec<Forgotten> {}
impl Unread for Notes {
    fn unread(&self, _: &str, to: &mut Vec<Lost>) {
        let name = |file: &str| self.folder.join(file).to_string_lossy().into_owned();
        self.user.unread(&name("USER.md"), to);
        self.recall.unread(&name("recall"), to);
        self.archive.unread(&name("ARCHIVE.md"), to);
        self.forgotten.unread(&name("FORGOTTEN.md"), to);
    }
}
