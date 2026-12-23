//! Text in a project's files, by ripgrep's own crates.

use std::{
    cell::{Cell, OnceCell},
    collections::{BTreeMap, HashMap},
    io::Read as _,
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use grep_matcher::{Captures, Match, Matcher as _};
use grep_regex::{RegexCaptures, RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use serde::{Deserialize, Serialize};

use crate::{
    Stop,
    files::{FILES_MAX, list, threads},
    guard::Guard,
    replace::{self, Digest, Edit, UNDO_MAX},
};

/// How many matches one search finds: it says so when there are more.
pub const HITS_MAX: usize = 10_000;
/// The editor's own limit (`open_file`, docs/PROTOCOL.md).
pub(crate) const FILE_MAX: u64 = 20 << 20;
/// How many files a thread takes at a time.
const CHUNK: usize = 32;
/// How much of a line is shown: before the match, and in all.
const BEFORE: usize = 32;
/// The same with what replaces the match beside it.
const BEFORE_TWO: usize = 16;
const LINE_MAX: usize = 240;
/// What was found is told this often, and at once when it is the first.
const TELL_EVERY: Duration = Duration::from_millis(60);

#[derive(Clone, Default, Deserialize, Debug)]
#[serde(default)]
pub struct Query {
    pub root: PathBuf,
    pub text: String,
    /// Else it is as smart as ripgrep's: a capital in the words makes case matter.
    pub case: bool,
    pub word: bool,
    pub regex: bool,
    /// `src/**, *.{rs,toml}`: a glob without a slash is of a file's or a folder's name, wherever it is.
    pub include: String,
    pub exclude: String,
    /// Files git ignores too.
    pub ignored: bool,
    /// What is to be there instead: every hit has its [`Edit`]. With `regex`, `$1`, `${name}` and `$0` are
    /// what the groups matched.
    pub replace: Option<String>,
    /// The text of the files that are open with unsaved changes, by their real paths: it is looked in, not
    /// what the disk has.
    #[serde(skip)]
    pub unsaved: HashMap<PathBuf, String>,
}

/// One match.
#[derive(Clone, PartialEq, Serialize, Debug)]
pub struct Hit {
    /// From 1.
    pub line: u64,
    /// From 1, in characters, as the editor has it.
    pub column: usize,
    /// The line around the match, without what it is indented by.
    pub text: String,
    /// Where the match is in `text`, in bytes.
    pub at: [usize; 2],
    /// What would be there instead, as far as it is shown. `None`: it is as it would be, or stays as it is.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub with: Option<String>,
    /// The same in the file, whole.
    #[serde(skip)]
    pub edit: Option<Edit>,
}

/// The matches of one file, in their order.
#[derive(Clone, PartialEq, Serialize, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub rel: String,
    pub hits: Vec<Hit>,
    /// Why nothing in it can be replaced.
    pub stays: Option<&'static str>,
    /// Of the text that was looked in, for a replace.
    #[serde(skip)]
    pub digest: Digest,
}

impl Found {
    fn stay(&mut self, why: &'static str) {
        self.stays = Some(why);
        for hit in &mut self.hits {
            (hit.with, hit.edit) = (None, None);
        }
    }

    /// How much an undo of it would keep.
    fn weight(&self) -> usize {
        self.hits.iter().filter_map(|hit| hit.edit.as_ref()).map(|edit| size_of::<Edit>() + edit.old.len() + edit.new.len()).sum()
    }

    /// How much it holds until it is told.
    fn size(&self) -> usize {
        self.weight() + self.hits.capacity() * size_of::<Hit>() + self.hits.iter().map(|hit| hit.text.len() + hit.with.as_ref().map_or(0, String::len)).sum::<usize>()
    }
}

const TOO_MUCH: &str = "too much for one Undo";

/// Adds up what one Undo is to keep. Once a file is too much for it, those after that are too.
#[derive(Default)]
struct Kept {
    size: usize,
    full: bool,
}

impl Kept {
    fn take(&mut self, file: &mut Found) {
        let weight = file.weight();
        self.full |= self.size + weight > UNDO_MAX || file.stays == Some(TOO_MUCH);
        if weight == 0 || self.full {
            if weight > 0 {
                file.stay(TOO_MUCH);
            }
            return;
        }
        self.size += weight;
    }
}

/// How much the threads have found that is not told yet. One that is ahead of its turn waits while that is
/// more than an Undo keeps: most of it would not be replaced, or not even be shown.
#[derive(Default)]
struct Ahead {
    /// whose turn it is, and how much is held
    now: Mutex<(usize, usize)>,
    changed: Condvar,
}

impl Ahead {
    fn wait(&self, chunk: usize, over: &(dyn Fn() -> bool + Sync)) {
        let mut now = self.now.lock().expect("no holder panics");
        while now.0 != chunk && now.1 > UNDO_MAX && !over() {
            now = self.changed.wait_timeout(now, Duration::from_millis(20)).expect("no holder panics").0;
        }
    }

    fn holds(&self, more: usize) {
        self.now.lock().expect("no holder panics").1 += more;
    }

    fn told(&self, held: usize) {
        let mut now = self.now.lock().expect("no holder panics");
        *now = (now.0 + 1, now.1 - held);
        self.changed.notify_all();
    }
}

/// How a search ended.
#[derive(Clone, Default, PartialEq, Serialize, Debug)]
pub struct Done {
    /// It stopped at [`HITS_MAX`].
    pub more: bool,
    /// What the user may not have meant with the pattern or what replaces it, in one line.
    pub note: String,
}

/// See [`Done::note`]: a pattern that matches nothing at all everywhere, and a group it has not.
fn note(query: &Query, matcher: &RegexMatcher) -> String {
    let Some(with) = query.replace.as_ref().filter(|_| query.regex) else { return String::new() };
    if matcher.is_match(b"").unwrap_or(false) {
        return "The pattern can match nothing at all. Such places stay as they are.".into();
    }
    let groups = Groups { count: matcher.capture_count(), missing: OnceCell::new() };
    let named = |name: &str| {
        let group = matcher.capture_index(name);
        if group.is_none() {
            groups.missing.get_or_init(|| name.into());
        }
        group
    };
    groups.interpolate(named, b"", with.as_bytes(), &mut Vec::new());
    let Some(group) = groups.missing.get() else { return String::new() };
    let number = group.trim_end_matches(|c: char| !c.is_ascii_digit());
    // (`$1_x` is the group `1_x`)
    let meant = if number.is_empty() || number == group { String::new() } else { format!(" For group {number} write ${{{number}}}.") };
    format!("The pattern has no group “{group}”: nothing is put in for it.{meant}")
}

/// The groups a pattern has, to hear of one it has not.
struct Groups {
    count: usize,
    missing: OnceCell<String>,
}

impl Captures for Groups {
    fn len(&self) -> usize {
        self.count
    }

    fn get(&self, group: usize) -> Option<Match> {
        if group >= self.count {
            self.missing.get_or_init(|| group.to_string());
        }
        None
    }
}

/// The groups of a match, to hear how long what is made of them would be, before it is made.
struct Lengths<'a> {
    groups: &'a RegexCaptures,
    sum: Cell<usize>,
}

impl Captures for Lengths<'_> {
    fn len(&self) -> usize {
        self.groups.len()
    }

    fn get(&self, group: usize) -> Option<Match> {
        self.sum.set(self.sum.get() + self.groups.get(group).map_or(0, |one| one.len()));
        None
    }
}

/// What the words are looked for by. An error is one line to show.
pub fn matcher(query: &Query) -> Result<RegexMatcher, String> {
    let mut build = RegexMatcherBuilder::new();
    build.case_smart(!query.case).word(query.word).fixed_strings(!query.regex);
    // `^` and `$` are a line's, and the `\r` before its `\n` is no part of it
    build.multi_line(true).crlf(true).line_terminator(Some(b'\n'));
    // (the regex crate draws where the mistake is over several lines, and says what it is in the last)
    build.build(&query.text).map_err(|error| error.to_string().trim().lines().last().unwrap_or_default().trim_start_matches("error: ").to_owned())
}

/// `None` for no globs at all.
fn globs(text: &str) -> Result<Option<GlobSet>, String> {
    let mut parts = vec![String::new()];
    let mut depth = 0;
    for c in text.chars() {
        depth += i32::from(c == '{') - i32::from(c == '}');
        if c == ',' && depth <= 0 { parts.push(String::new()) } else { parts.last_mut().expect("it has one").push(c) }
    }
    let mut set = GlobSetBuilder::new();
    let mut any = false;
    for part in &parts {
        let part = part.trim().trim_start_matches("./").trim_end_matches('/');
        let (from, name) = if let Some(rest) = part.strip_prefix('/') {
            ("", rest)
        } else if part.contains('/') {
            ("", part)
        } else {
            ("**/", part)
        };
        if name.is_empty() {
            continue;
        }
        any = true;
        for glob in [format!("{from}{name}"), format!("{from}{name}/**")] {
            set.add(GlobBuilder::new(&glob).literal_separator(true).build().map_err(|error| format!("{part}: {}", error.kind()))?);
        }
    }
    if any { set.build().map(Some).map_err(|error| error.to_string()) } else { Ok(None) }
}

/// Looks for the words in the project's files, and tells what it finds file by file in the order of their
/// paths until `stop` or [`HITS_MAX`]. An error is of the words, the globs or the folder, in one line.
pub fn search(query: &Query, guard: &Guard, stop: &Stop, tell: &mut dyn FnMut(Vec<Found>)) -> Result<Done, String> {
    if cfg!(not(unix)) {
        return Err("Files are not searched on this system yet".into()); // (the guard hides every one)
    }
    if query.text.is_empty() {
        return Ok(Done::default());
    }
    let matcher = matcher(query)?;
    let (include, exclude) = (globs(&query.include)?, globs(&query.exclude)?);
    let root = query.root.canonicalize().ok().filter(|root| root.is_dir() && !guard.refuses_root(root)).ok_or("This folder cannot be searched.")?;
    let mut files = list(&root, guard, query.ignored, stop);
    let left_out = files.len() == FILES_MAX;
    files.retain(|rel| include.as_ref().is_none_or(|set| set.is_match(rel)) && !exclude.as_ref().is_some_and(|set| set.is_match(rel)));

    let note = note(query, &matcher);
    let next = AtomicUsize::new(0);
    let enough = AtomicBool::new(false);
    let ahead = &Ahead::default();
    let (files, over) = (&files, || stop() || enough.load(Ordering::Relaxed));
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::channel::<(usize, Vec<Found>, usize)>();
        for _ in 0..threads().min(files.len().div_ceil(CHUNK)) {
            let (send, matcher, next, over, root) = (send.clone(), matcher.clone(), &next, &over, &root);
            scope.spawn(move || {
                let mut look = InFile::new(query, &matcher);
                while !over() {
                    let from = next.fetch_add(CHUNK, Ordering::Relaxed);
                    let Some(chunk) = files.get(from..files.len().min(from + CHUNK)).filter(|chunk| !chunk.is_empty()) else { return };
                    let (mut found, mut kept, mut held) = (Vec::new(), Kept::default(), 0);
                    for rel in chunk.iter().take_while(|_| !over()) {
                        ahead.wait(from / CHUNK, over);
                        if let Some(mut file) = look.file(guard, root, rel) {
                            kept.take(&mut file);
                            held += file.size();
                            ahead.holds(file.size());
                            found.push(file);
                        }
                    }
                    if send.send((from / CHUNK, found, held)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(send);

        // the threads are done in any order: what is ahead of its turn waits
        let mut waiting = BTreeMap::new();
        let (mut turn, mut count, mut more, mut kept) = (0, 0, false, Kept::default());
        let mut ready: Vec<Found> = Vec::new();
        let mut told: Option<Instant> = None;
        for (chunk, found, held) in receive {
            waiting.insert(chunk, (found, held));
            while let Some((found, held)) = waiting.remove(&turn) {
                turn += 1;
                ahead.told(held);
                for mut file in found {
                    if count + file.hits.len() > HITS_MAX {
                        more = true;
                        file.hits.truncate(HITS_MAX - count);
                    }
                    count += file.hits.len();
                    kept.take(&mut file);
                    if !file.hits.is_empty() {
                        ready.push(file);
                    }
                }
            }
            if more {
                enough.store(true, Ordering::Relaxed);
                break;
            }
            if !ready.is_empty() && !stop() && told.is_none_or(|told| told.elapsed() >= TELL_EVERY) {
                tell(std::mem::take(&mut ready));
                told = Some(Instant::now());
            }
        }
        if !ready.is_empty() && !stop() {
            tell(ready);
        }
        Ok(Done { more: more || left_out, note })
    })
}

/// Looks in one file after another.
struct InFile<'a> {
    query: &'a Query,
    with: Option<Arc<str>>,
    matcher: &'a RegexMatcher,
    /// As it comes from the disk, whatever it is written in.
    searcher: Searcher,
    /// Byte for byte: where a match is, is where it is in the file.
    exact: Searcher,
}

const BOM: &[u8] = "\u{feff}".as_bytes();

impl<'a> InFile<'a> {
    fn new(query: &'a Query, matcher: &'a RegexMatcher) -> Self {
        let mut build = SearcherBuilder::new();
        build.binary_detection(BinaryDetection::quit(0)).line_number(true);
        Self { query, with: query.replace.as_deref().map(Into::into), matcher, searcher: build.build(), exact: build.bom_sniffing(false).build() }
    }

    fn file(&mut self, guard: &Guard, root: &Path, rel: &str) -> Option<Found> {
        let path = root.join(rel);
        let mut file = guard.open(root, &path, FILE_MAX)?;
        let unsaved = self.query.unsaved.get(&path);
        let mut lines = Lines { matcher: self.matcher, query: self.query, with: self.with.as_ref(), from: 0, hits: Vec::new(), binary: false, made: 0 };
        if self.query.replace.is_none() && unsaved.is_none() {
            self.searcher.search_file(self.matcher, &file, &mut lines).ok()?;
            return lines.found(path, rel);
        }
        let bytes = match unsaved {
            Some(text) => text.as_bytes().to_vec(),
            None => {
                let mut bytes = Vec::new();
                file.read_to_end(&mut bytes).ok()?;
                bytes
            }
        };
        if std::str::from_utf8(&bytes).is_ok() {
            let text = bytes.strip_prefix(BOM).unwrap_or(&bytes);
            lines.from = bytes.len() - text.len();
            self.exact.search_slice(self.matcher, text, &mut lines).ok()?;
            lines.binary |= !lines.hits.is_empty() && bytes.contains(&0);
        } else {
            self.searcher.search_reader(self.matcher, &*bytes, &mut lines).ok()?;
        }
        let made = lines.made;
        let mut found = lines.found(path, rel)?;
        if self.query.replace.is_some() {
            if std::str::from_utf8(&bytes).is_err() {
                found.stay("not UTF-8");
            }
            if let Err(why) = replace::gate(root, guard, &found.path) {
                found.stay(why);
            }
            let more: isize = found.hits.iter().filter_map(|hit| hit.edit.as_ref()).map(Edit::grows).sum();
            if made > FILE_MAX as usize || bytes.len().saturating_add_signed(more) as u64 > FILE_MAX {
                found.stay(replace::TOO_LARGE);
            }
            found.digest = replace::digest(&bytes);
        }
        Some(found)
    }
}

struct Lines<'a> {
    matcher: &'a RegexMatcher,
    query: &'a Query,
    with: Option<&'a Arc<str>>,
    /// Where in the file it begins to look.
    from: usize,
    hits: Vec<Hit>,
    binary: bool,
    /// How much there is to put in, of all the hits. The file would be no smaller: over [`FILE_MAX`] no more
    /// of it is made.
    made: usize,
}

impl Lines<'_> {
    fn found(self, path: PathBuf, rel: &str) -> Option<Found> {
        (!self.binary && !self.hits.is_empty()).then(|| Found { path, rel: rel.into(), hits: self.hits, stays: None, digest: Digest::default() })
    }

    /// What is to be there instead of the match `one` of a line that is at `at` in the file. `None`: the
    /// same, or what is no text.
    fn edit(&mut self, line: &[u8], one: Match, at: usize) -> Option<Edit> {
        let with = self.with?;
        let old = std::str::from_utf8(&line[one]).ok()?;
        let mut fits = |size: usize| {
            self.made = self.made.saturating_add(size);
            self.made <= FILE_MAX as usize
        };
        let new = if self.query.regex && with.contains('$') {
            let mut groups = self.matcher.new_captures().ok()?;
            if !self.matcher.captures_at(line, one.start(), &mut groups).ok()? || groups.as_match() != one {
                return None;
            }
            let (group, lengths, mut new) = (|name: &str| self.matcher.capture_index(name), Lengths { groups: &groups, sum: Cell::new(0) }, Vec::new());
            lengths.interpolate(group, line, with.as_bytes(), &mut new);
            let size = new.len() + lengths.sum.get();
            if !fits(size) {
                return None;
            }
            new.clear();
            new.reserve_exact(size);
            groups.interpolate(group, line, with.as_bytes(), &mut new);
            debug_assert_eq!(new.len(), size, "it is as long as was reckoned");
            std::str::from_utf8(&new).ok()?.into()
        } else {
            if !fits(with.len()) {
                return None;
            }
            with.clone()
        };
        (*new != *old).then(|| Edit { at: at + one.start(), old: old.into(), new })
    }
}

impl Sink for Lines<'_> {
    type Error = std::io::Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        let bytes = found.bytes();
        let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        let line = found.line_number().unwrap_or(1);
        let at = self.from + found.absolute_byte_offset() as usize;
        self.matcher
            .find_iter(bytes, |one| {
                if !one.is_empty() {
                    let (text, span) = excerpt(bytes, one.start(), one.end(), if self.query.replace.is_some() { BEFORE_TWO } else { BEFORE });
                    let edit = self.edit(bytes, one, at);
                    let with = edit.as_ref().map(|edit| shown(&edit.new));
                    self.hits.push(Hit { line, column: String::from_utf8_lossy(&bytes[..one.start()]).chars().count() + 1, text, at: span, with, edit });
                }
                self.hits.len() <= HITS_MAX
            })
            .map_err(std::io::Error::other)?;
        Ok(self.hits.len() <= HITS_MAX)
    }

    fn binary_data(&mut self, _: &Searcher, _: u64) -> Result<bool, Self::Error> {
        self.binary = true;
        Ok(false)
    }
}

/// As much of a text as a row has room for. A tab, or what else has no width of its own, is a space in a list.
fn shown(text: &str) -> String {
    let end = text.floor_char_boundary(LINE_MAX);
    let mut shown = text[..end].replace(|c: char| c.is_ascii_control(), " ");
    if end < text.len() {
        shown.push('…');
    }
    shown
}

/// A line as a narrow list shows it: not indented, and from a little before the match, which is otherwise
/// out of sight.
fn excerpt(line: &[u8], start: usize, end: usize, before: usize) -> (String, [usize; 2]) {
    let indent = line.iter().take(start).take_while(|byte| byte.is_ascii_whitespace()).count();
    let is_start = |at: usize| line.get(at).is_none_or(|byte| byte & 0xc0 != 0x80);
    let near = |mut at: usize| {
        while !is_start(at) {
            at += 1;
        }
        at
    };
    let from = if start - indent > before { near(start - before / 2) } else { indent };
    let to = near((from + LINE_MAX).min(line.len()));
    let mut text = if from > indent { "…".to_string() } else { String::new() };
    text.push_str(&String::from_utf8_lossy(&line[from..start.max(from)]));
    let at = text.len();
    text.push_str(&String::from_utf8_lossy(&line[start..end.min(to)]));
    let after = text.len();
    if end < to {
        text.push_str(&String::from_utf8_lossy(&line[end..to]));
    }
    // a tab, or what else has no width of its own, is a space in a list
    let text = text.replace(|c: char| c.is_ascii_control(), " ");
    (text, [at, after])
}

#[cfg(test)]
mod tests {
    use super::*;
    #[cfg(unix)] // (as all that reads files here: elsewhere the guard hides every one)
    use crate::files::tests::project;

    #[cfg(unix)]
    type Hits = Vec<(String, u64, usize, String)>;

    #[cfg(unix)]
    fn found(root: &Path, guard: &Guard, query: Query) -> Result<(Hits, bool), String> {
        let mut all = Vec::new();
        let done = search(&Query { root: root.into(), ..query }, guard, &|| false, &mut |found| {
            all.extend(found.into_iter().flat_map(|file| file.hits.into_iter().map(move |hit| (file.rel.clone(), hit.line, hit.column, hit.text[hit.at[0]..hit.at[1]].to_string()))));
        })?;
        Ok((all, done.more))
    }

    #[cfg(unix)]
    fn places(root: &Path, guard: &Guard, query: Query) -> Vec<(String, u64, usize)> {
        found(root, guard, query).unwrap().0.into_iter().map(|(rel, line, column, _)| (rel, line, column)).collect()
    }

    #[cfg(unix)]
    const FILES: [(&str, &str); 7] = [
        ("src/a.rs", "let needle = 1;\r\n\tété Needle needles\n"),
        ("docs/b.md", "a needle\n"),
        (".gitignore", "*.log"),
        (".git/HEAD", "needle"),
        ("out.log", "needle\n"),
        (".env", "needle"),
        ("bin", "needle\0\n"),
    ];

    #[cfg(unix)]
    #[test]
    fn finds_by_case_word_and_regex_at_its_line_and_column() {
        let (_dir, root, guard) = project(&FILES);
        let at = |rel: &str, line, column| (rel.to_string(), line, column);
        let query = |text: &str| Query { text: text.into(), ..Default::default() };
        let (b, a1, a2, a3) = (at("docs/b.md", 1, 3), at("src/a.rs", 1, 5), at("src/a.rs", 2, 6), at("src/a.rs", 2, 13));
        assert_eq!(places(&root, &guard, query("needle")), [b.clone(), a1.clone(), a2.clone(), a3.clone()], "small letters are any");
        assert_eq!(places(&root, &guard, query("Needle")), std::slice::from_ref(&a2), "a capital is that one");
        assert_eq!(places(&root, &guard, Query { case: true, ..query("needle") }), [b.clone(), a1.clone(), a3.clone()]);
        assert_eq!(places(&root, &guard, Query { word: true, ..query("needle") }), [b.clone(), a1.clone(), a2.clone()]);
        assert_eq!(places(&root, &guard, Query { regex: true, ..query(r"needles?\b.*$") }), [b.clone(), a1.clone(), a2.clone()], "to the end of its line");
        assert_eq!(places(&root, &guard, Query { regex: true, ..query("1;$") }), [at("src/a.rs", 1, 14)], "whatever ends the line");
        assert_eq!(places(&root, &guard, query("needle.")), [], "a point is a point");
        assert_eq!(places(&root, &guard, Query { regex: true, ..query("x*") }), [], "a match of nothing is none");
        assert_eq!(places(&root, &guard, Query { ignored: true, ..query("needle") }), [b, at("out.log", 1, 1), a1, a2, a3], "never .git, a secret or a binary");
        assert_eq!(places(&root, &guard, query("")), []);
        let said = found(&root, &guard, Query { regex: true, ..query("a(") }).unwrap_err();
        assert!(!said.contains('\n') && said.contains("unclosed"), "{said}");
        assert!(found(&root, &guard, Query { include: "{a".into(), ..query("needle") }).is_err());
        assert!(found(Path::new("/"), &guard, query("needle")).is_err());
    }

    #[test]
    fn globs_choose_the_files() {
        let paths = ["a.rs", "src/a.rs", "src/x/b.rs", "src/b.md", "xrs"];
        let by = |text: &str| -> Vec<&str> { paths.into_iter().filter(|path| globs(text).unwrap().is_none_or(|set| set.is_match(path))).collect() };
        for (glob, chosen) in [
            ("", &paths[..]),
            (" , ", &paths),
            ("*.rs", &["a.rs", "src/a.rs", "src/x/b.rs"]),
            ("src/*.rs", &["src/a.rs"]),
            ("src/**/*.rs, *.md", &["src/a.rs", "src/x/b.rs", "src/b.md"]),
            ("src", &paths[1..4]),
            ("x/", &["src/x/b.rs"]),
            ("/a.rs", &["a.rs"]),
            ("*.{md,rs}", &paths[..4]),
            ("./src/x", &["src/x/b.rs"]),
        ] {
            assert_eq!(by(glob), chosen, "{glob:?}");
        }
    }

    #[test]
    fn a_line_is_cut_around_its_match() {
        let cut = |line: &str, word: &str| {
            let start = line.find(word).unwrap();
            let (text, at) = excerpt(line.as_bytes(), start, start + word.len(), BEFORE);
            assert_eq!(&text[at[0]..at[1]], word);
            text
        };
        assert_eq!(cut("\t\tlet a\t= 1;", "a"), "let a = 1;");
        assert_eq!(cut(&format!("{}needle{}", "é".repeat(100), "ü".repeat(400)), "needle").chars().next(), Some('…'));
        assert!(cut(&format!("{}needle{}", "é".repeat(100), "ü".repeat(400)), "needle").len() < LINE_MAX + 8);
        let long = "n".repeat(1000);
        let (text, at) = excerpt(long.as_bytes(), 0, 1000, BEFORE);
        assert_eq!((text.len(), at), (LINE_MAX, [0, LINE_MAX]));
    }

    /// The order of the paths, whichever thread was first; and where it stops, it says so.
    #[cfg(unix)]
    #[test]
    fn it_tells_in_order_and_stops() {
        let names: Vec<String> = (0..300).map(|i| format!("d{:02}/f{i:03}.txt", i % 7)).collect();
        let text = "needle\n".repeat(50);
        let (_dir, root, guard) = project(&names.iter().map(|name| (name.as_str(), text.as_str())).collect::<Vec<_>>());
        let query = Query { text: "needle".into(), ..Default::default() };
        let (all, more) = found(&root, &guard, query.clone()).unwrap();
        assert_eq!((all.len(), more), (HITS_MAX, true), "of 15000");
        assert!(all.is_sorted(), "by path, then by line");
        let (few, more) = found(&root, &guard, Query { include: "d01".into(), ..query.clone() }).unwrap();
        assert_eq!((few.len(), more), (43 * 50, false));
        let mut told = 0;
        search(&Query { root, ..query }, &guard, &|| true, &mut |_| told += 1).unwrap();
        assert_eq!(told, 0, "it was stopped before it began");
    }
}
