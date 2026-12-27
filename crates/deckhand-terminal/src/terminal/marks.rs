//! What a terminal's program says of itself (OSC 7501), whether its shell shows a prompt (OSC 133), and which folder it
//! names (OSC 7). It is a stranger's word: short, one line, and never more than so much of it.
#![cfg_attr(not(test), expect(dead_code, reason = "`child` and `shell` read them"))]

use std::path::{Component, Path};

use deckhand_protocol::{
    agent::WaitsFor,
    text::{HostPath, Line, Wall},
    view::ReportedState,
};
use serde::{Deserialize, Serialize};

/// As many as the protocol lets a terminal keep. One more takes the place of the one that was said longest ago.
pub const RECORDS_MAX: usize = 256;
const ID_BYTES_MAX: usize = 128;
const APP_BYTES_MAX: usize = 64;
const TITLE_BYTES_MAX: usize = 128;
const MESSAGE_BYTES_MAX: usize = 256;

/// One thing that a program is at. What it didn't say is empty.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Record {
    /// `build/test` is a part of `build`, and every one is a part of the empty one, which is the program itself.
    pub id: Line,
    pub app: Line,
    pub title: Line,
    pub message: Line,
    pub state: ReportedState,
    pub waits_for: Option<WaitsFor>,
    pub per_cent: Option<u8>,
    pub at: Wall,
    /// Counts what was said, so the largest is the latest.
    said: u64,
}

/// What a shell last said of its prompt.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub enum Prompt {
    Shown,
    /// A command was sent off. A shell that says only when it shows a prompt never says this one: whoever wants to know
    /// that nothing runs has to look at who is in front, too.
    Left,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Marks {
    records: Vec<Record>,
    said: u64,
    /// Whoever said it has gone.
    left: bool,
    prompt: Option<Prompt>,
}

impl Marks {
    /// The most urgent of what it is at, and of several the latest. Its `app` may be that of the next one above it.
    pub fn loudest(&self) -> Option<Record> {
        let mut it = self.records.iter().max_by_key(|it| (urgency(it.state), it.said))?.clone();
        let mut above = it.id.as_str();
        while it.app.as_str().is_empty() && !above.is_empty() {
            above = above.rsplit_once('/').map_or("", |(above, _)| above);
            if let Some(its) = self.records.iter().find(|other| other.id.as_str() == above) {
                it.app = its.app.clone();
            }
        }
        Some(it)
    }
    /// Whether anything that it is at is like this, also behind something louder.
    pub fn says(&self, state: ReportedState) -> bool {
        self.records.iter().any(|it| it.state == state)
    }
    /// How many things it is at. A tab's status says so beside the loudest of them.
    pub fn count(&self) -> usize {
        self.records.len()
    }
    /// `None`: it never said a thing about one.
    pub fn prompt(&self) -> Option<Prompt> {
        self.prompt
    }
    /// Its program has ended, or isn't in front any more. That it is done, or has failed, stays until somebody has `seen` it.
    pub fn ended(&mut self) -> bool {
        self.left = true;
        self.forget(|it| !matches!(it.state, ReportedState::Done | ReportedState::Error))
    }
    /// The user has looked at the terminal. To be called after `ended`, too, if they are looking at it then.
    pub fn seen(&mut self) -> bool {
        self.left && self.forget(|it| matches!(it.state, ReportedState::Done | ReportedState::Error))
    }
    /// Whether anything was forgotten.
    fn forget(&mut self, which: impl Fn(&Record) -> bool) -> bool {
        let before = self.records.len();
        self.records.retain(|it| !which(it));
        self.records.len() < before
    }

    // ---- what the emulator hears

    pub(super) fn say(&mut self, state: ReportedState, waits_for: Option<WaitsFor>, per_cent: Option<u8>, [id, app, title, message]: [&[u8]; 4], at: Wall) {
        self.left = false;
        self.said += 1;
        let it = Record {
            id: short(id, ID_BYTES_MAX),
            app: short(app, APP_BYTES_MAX),
            title: short(title, TITLE_BYTES_MAX),
            message: short(message, MESSAGE_BYTES_MAX),
            state,
            waits_for: waits_for.filter(|_| state == ReportedState::Waiting),
            per_cent: per_cent.filter(|it| *it <= 100),
            at,
            said: self.said,
        };
        let oldest = || (self.records.len() == RECORDS_MAX).then(|| (0..RECORDS_MAX).min_by_key(|at| self.records[*at].said).expect("there are so many"));
        match self.records.iter().position(|other| other.id == it.id).or_else(oldest) {
            Some(place) => self.records[place] = it,
            None => self.records.push(it),
        }
    }
    /// It and all its parts go. Whether there were any.
    pub(super) fn clear(&mut self, id: &[u8]) -> bool {
        let id = short(id, ID_BYTES_MAX);
        let whole = id.as_str();
        self.forget(|it| whole.is_empty() || it.id.as_str().strip_prefix(whole).is_some_and(|rest| rest.is_empty() || rest.starts_with('/')))
    }
    /// Whether that is news.
    pub(super) fn prompts(&mut self, now: Prompt) -> bool {
        self.prompt.replace(now) != Some(now)
    }

    /// What is so of all marks that were ever made here. Those that come from the drive are asked this.
    pub(super) fn holds(&self) -> bool {
        let is_one = |(at, it): (usize, &Record)| {
            let bytes = [&it.id, &it.app, &it.title, &it.message].map(|text| text.as_str().len());
            it.said <= self.said
                && self.records[..at].iter().all(|other| other.id != it.id && other.said != it.said)
                && bytes.iter().zip([ID_BYTES_MAX, APP_BYTES_MAX, TITLE_BYTES_MAX, MESSAGE_BYTES_MAX]).all(|(bytes, most)| *bytes <= most)
                && (it.waits_for.is_none() || it.state == ReportedState::Waiting)
                && it.per_cent.is_none_or(|it| it <= 100)
        };
        self.records.len() <= RECORDS_MAX && self.records.iter().enumerate().all(is_one)
    }
    #[cfg(test)]
    pub(super) fn check(&self) {
        assert!(self.holds(), "{self:?}");
    }
}

fn urgency(state: ReportedState) -> u8 {
    match state {
        ReportedState::Waiting => 4,
        ReportedState::Error => 3,
        ReportedState::Working => 2,
        ReportedState::Done => 1,
        ReportedState::Idle => 0,
    }
}

/// The beginning of a text as one line of at most so many bytes. (It is cut before it is cleaned, too: however long it is,
/// it costs little.)
fn short(text: &[u8], most: usize) -> Line {
    let head = |text: &str, most: usize| Line::cleaned(&text[..text.floor_char_boundary(most)]);
    let text = String::from_utf8_lossy(&text[..text.len().min(4 * most)]);
    head(head(&text, 4 * most).as_str(), most)
}

/// The folder of this machine that a program says it is in, as a `file:` address or a bare path. Relative links start from
/// there, and nothing else does: it is no proof of where the program is. `host`: what this machine is called. `None`, too,
/// if only looking at it could hang (another machine's disk) or do something (a device).
pub(super) fn folder(said: &str, host: &str) -> Option<HostPath> {
    let path = match said.split_at_checked("file://".len()) {
        Some((scheme, rest)) if scheme.eq_ignore_ascii_case("file://") => {
            let (whose, path) = rest.split_at(rest.find('/')?);
            let plain = |name: &str| {
                let name = name.to_ascii_lowercase();
                name.strip_suffix(".local").map(str::to_owned).unwrap_or(name)
            };
            if !whose.is_empty() && !whose.eq_ignore_ascii_case("localhost") && (host.is_empty() || plain(whose) != plain(host)) {
                return None;
            }
            unescaped(path.split(['?', '#']).next()?)?
        }
        _ => said.to_owned(),
    };
    let parts = Path::new(&path);
    let slow = ["/net", "/Volumes", "/System/Volumes/Data/net", "/dev"].iter().any(|slow| parts.starts_with(slow));
    if slow || path.chars().any(char::is_control) || parts.components().any(|part| part == Component::ParentDir) {
        return None;
    }
    HostPath::new(path).ok()
}

/// `%20` is a space.
fn unescaped(text: &str) -> Option<String> {
    let mut bytes = text.bytes();
    let mut all = Vec::with_capacity(text.len());
    while let Some(byte) = bytes.next() {
        let mut digit = || char::from(bytes.next()?).to_digit(16);
        all.push(if byte == b'%' { (digit()? << 4 | digit()?) as u8 } else { byte });
    }
    String::from_utf8(all).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use ReportedState::{Done, Error, Idle, Waiting, Working};

    const NOW: fn() -> Wall = || Wall::at(7);

    fn say(marks: &mut Marks, state: ReportedState, id: &str) {
        tell(marks, state, id, "", "");
    }
    fn tell(marks: &mut Marks, state: ReportedState, id: &str, app: &str, message: &str) {
        marks.say(state, Some(WaitsFor::Permission), None, [id, app, "", message].map(str::as_bytes), NOW());
        marks.check();
    }
    fn ids(marks: &Marks) -> Vec<&str> {
        marks.records.iter().map(|it| it.id.as_str()).collect()
    }

    #[test]
    fn a_record_replaces_its_own_and_goes_with_its_parent() {
        let mut marks = Marks::default();
        assert_eq!(marks.loudest(), None);
        tell(&mut marks, Working, "", "deploy", "rolling out");
        say(&mut marks, Working, "us-east");
        tell(&mut marks, Waiting, "us-east/db", "", "Migrate?");
        let it = marks.loudest().unwrap();
        // (its app is that of the nearest one above it that has one)
        assert_eq!((it.id.as_str(), it.app.as_str(), it.message.as_str(), it.at), ("us-east/db", "deploy", "Migrate?", NOW()));
        assert_eq!((it.state, it.waits_for), (Waiting, Some(WaitsFor::Permission)));
        // all of it is replaced: what isn't said again is gone. Of several as urgent the latest counts
        say(&mut marks, Working, "us-east/db");
        let it = marks.loudest().unwrap();
        assert_eq!((it.id.as_str(), it.message.as_str(), it.waits_for), ("us-east/db", "", None));
        say(&mut marks, Working, "");
        assert_eq!(marks.loudest().unwrap().id.as_str(), "");
        assert_eq!(marks.loudest().unwrap().app.as_str(), "");
        // the nearest one above that has an app
        let mut nested = Marks::default();
        for (state, id, app) in [(Working, "", "root"), (Working, "a", "middle"), (Working, "a/b", ""), (Waiting, "a/b/c", "")] {
            tell(&mut nested, state, id, app, "");
        }
        assert_eq!(nested.loudest().unwrap().app.as_str(), "middle");
        // a parent takes its parts along, and nobody who is only called alike
        say(&mut marks, Done, "us-eastern");
        assert!(marks.clear(b"us-east") && !marks.clear(b"us-east"));
        assert_eq!((ids(&marks), marks.count()), (vec!["", "us-eastern"], 2));
        assert!(marks.clear(b""));
        assert_eq!(marks.loudest(), None);
    }
    #[test]
    fn the_most_urgent_is_shown() {
        let mut marks = Marks::default();
        for state in [Waiting, Error, Working, Done, Idle] {
            say(&mut marks, state, &format!("{state:?}"));
        }
        let mut order = Vec::new();
        while let Some(it) = marks.loudest() {
            order.push(it.state);
            marks.clear(it.id.as_str().as_bytes());
        }
        assert_eq!(order, [Waiting, Error, Working, Done, Idle]);
    }
    #[test]
    fn what_is_kept_has_a_bound() {
        let mut marks = Marks::default();
        (0..RECORDS_MAX).for_each(|n| say(&mut marks, Working, &format!("job/{n}")));
        // one that was said again isn't the oldest any more
        say(&mut marks, Done, "job/0");
        say(&mut marks, Working, "new");
        let ids = ids(&marks);
        assert_eq!(ids.len(), RECORDS_MAX);
        assert!(ids.contains(&"job/0") && ids.contains(&"job/2") && ids.contains(&"new") && !ids.contains(&"job/1"));
        // `check` looks at the lengths
        let long = "é".repeat(100_000);
        marks.say(Waiting, None, Some(101), [long.as_bytes(); 4], NOW());
        marks.check();
        let it = marks.loudest().unwrap();
        assert_eq!((it.message.as_str().len(), it.app.as_str().len(), it.per_cent), (MESSAGE_BYTES_MAX, APP_BYTES_MAX, None));
        // one line, without what can't be seen or turns the others around, and never half a character
        tell(&mut marks, Waiting, "x", "", "ok\u{202e}gnp.exe\u{200b}\nnext");
        assert_eq!(marks.loudest().unwrap().message.as_str(), "okgnp.exe next");
        marks.say(Waiting, None, Some(100), [b"y", b"", b"", b"a\xff\xe6\x97"], NOW());
        assert_eq!(marks.loudest().unwrap().message.as_str(), "a\u{fffd}\u{fffd}");
        assert_eq!(marks.loudest().unwrap().per_cent, Some(100));
    }
    #[test]
    fn what_ended_well_or_badly_stays_until_it_is_seen() {
        let mut marks = Marks::default();
        for state in [Working, Waiting, Idle, Done, Error] {
            say(&mut marks, state, &format!("{state:?}"));
        }
        assert!(!marks.seen(), "it still runs, and may say it again");
        assert_eq!(marks.records.len(), 5);
        assert!(marks.ended());
        assert_eq!(ids(&marks), ["Done", "Error"]);
        assert!(!marks.ended() && marks.seen() && !marks.seen());
        assert_eq!(marks.loudest(), None);
        // the next program's is its own
        say(&mut marks, Done, "");
        assert!(!marks.seen());
    }
    #[test]
    fn a_folder_is_one_of_this_machine_that_can_be_looked_at() {
        let is = |said: &str| folder(said, "Boat.local").map(HostPath::into_string);
        for here in ["file:///srv/a%20b", "FILE://localhost/srv/a%20b", "file://boat/srv/a%20b", "file://BOAT.local/srv/a%20b?x#L3", "/srv/a b"] {
            assert_eq!(is(here).as_deref(), Some("/srv/a b"), "{here}");
        }
        assert_eq!(is("file:///%E6%97%A5").as_deref(), Some("/日"));
        assert_eq!(is("/networks").as_deref(), Some("/networks"));
        assert_eq!(is("file:///").as_deref(), Some("/"), "a shell can be there");
        assert_eq!(folder("file://boat/srv", "boat").map(HostPath::into_string).as_deref(), Some("/srv"));
        let elsewhere = ["file://boat.local.local/srv", "file://ship/srv", "file://boat@ship/srv", "file://boat:80/srv", "https://boat/srv"];
        let no_path = ["", "srv", "file://", "file://boat", "file:///a%2", "file:///a%zz", "file:///%ff", "file:///a%00", "file:///a%0Ab", "/a\nb"];
        let slow = ["/net/x", "//net/x", "file:///Volumes/disk", "/dev", "file:///dev/fd/3", "/System/Volumes/Data/net/x", "/srv/../net/x"];
        for said in elsewhere.iter().chain(&no_path).chain(&slow) {
            assert_eq!(is(said), None, "{said}");
        }
        assert_eq!(folder("file://.local/srv", ""), None, "nobody knows what this machine is called");
    }
}
