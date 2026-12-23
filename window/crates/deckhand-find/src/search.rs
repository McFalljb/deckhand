//! Text in a project's files, by ripgrep's own crates.

use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
    sync::{
        atomic::{AtomicBool, AtomicUsize, Ordering},
        mpsc,
    },
    time::{Duration, Instant},
};

use globset::{GlobBuilder, GlobSet, GlobSetBuilder};
use grep_matcher::Matcher as _;
use grep_regex::{RegexMatcher, RegexMatcherBuilder};
use grep_searcher::{BinaryDetection, Searcher, SearcherBuilder, Sink, SinkMatch};
use serde::{Deserialize, Serialize};

use crate::{
    Stop,
    files::{FILES_MAX, list, threads},
    guard::Guard,
};

/// How many matches one search finds: it says so when there are more.
pub const HITS_MAX: usize = 10_000;
/// The editor's own limit (`open_file`, docs/PROTOCOL.md).
const FILE_MAX: u64 = 20 << 20;
/// How many files a thread takes at a time.
const CHUNK: usize = 32;
/// How much of a line is shown: before the match, and in all.
const BEFORE: usize = 32;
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
}

/// The matches of one file, in their order.
#[derive(Clone, PartialEq, Serialize, Debug)]
pub struct Found {
    pub path: PathBuf,
    pub rel: String,
    pub hits: Vec<Hit>,
}

/// How a search ended.
#[derive(Clone, Copy, Default, PartialEq, Serialize, Debug)]
pub struct Done {
    /// It stopped at [`HITS_MAX`].
    pub more: bool,
}

/// What the words are looked for by. An error is one line to show.
pub fn matcher(query: &Query) -> Result<RegexMatcher, String> {
    let mut build = RegexMatcherBuilder::new();
    build.case_smart(!query.case).word(query.word).fixed_strings(!query.regex).line_terminator(Some(b'\n'));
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
    if query.text.is_empty() {
        return Ok(Done::default());
    }
    let matcher = matcher(query)?;
    let (include, exclude) = (globs(&query.include)?, globs(&query.exclude)?);
    let root = query.root.canonicalize().ok().filter(|root| root.is_dir() && !guard.refuses_root(root)).ok_or("This folder cannot be searched.")?;
    let mut files = list(&root, guard, query.ignored, stop);
    let left_out = files.len() == FILES_MAX;
    files.retain(|rel| include.as_ref().is_none_or(|set| set.is_match(rel)) && !exclude.as_ref().is_some_and(|set| set.is_match(rel)));

    let next = AtomicUsize::new(0);
    let enough = AtomicBool::new(false);
    let (files, over) = (&files, || stop() || enough.load(Ordering::Relaxed));
    std::thread::scope(|scope| {
        let (send, receive) = mpsc::channel::<(usize, Vec<Found>)>();
        for _ in 0..threads().min(files.len().div_ceil(CHUNK)) {
            let (send, matcher, next, over, root) = (send.clone(), matcher.clone(), &next, &over, &root);
            scope.spawn(move || {
                let mut searcher = SearcherBuilder::new().binary_detection(BinaryDetection::quit(0)).line_number(true).build();
                while !over() {
                    let from = next.fetch_add(CHUNK, Ordering::Relaxed);
                    let Some(chunk) = files.get(from..files.len().min(from + CHUNK)).filter(|chunk| !chunk.is_empty()) else { return };
                    let found = chunk.iter().take_while(|_| !over()).filter_map(|rel| in_file(&mut searcher, &matcher, guard, root, rel)).collect();
                    if send.send((from / CHUNK, found)).is_err() {
                        return;
                    }
                }
            });
        }
        drop(send);

        // the threads are done in any order: what is ahead of its turn waits
        let mut waiting = BTreeMap::new();
        let (mut turn, mut count, mut more) = (0, 0, false);
        let mut ready: Vec<Found> = Vec::new();
        let mut told: Option<Instant> = None;
        for (chunk, found) in receive {
            waiting.insert(chunk, found);
            while let Some(found) = waiting.remove(&turn) {
                turn += 1;
                for mut file in found {
                    if count + file.hits.len() > HITS_MAX {
                        more = true;
                        file.hits.truncate(HITS_MAX - count);
                    }
                    count += file.hits.len();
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
        Ok(Done { more: more || left_out })
    })
}

fn in_file(searcher: &mut Searcher, matcher: &RegexMatcher, guard: &Guard, root: &Path, rel: &str) -> Option<Found> {
    let path = root.join(rel);
    let file = guard.open(root, &path, FILE_MAX)?;
    let mut lines = Lines { matcher, hits: Vec::new(), binary: false };
    searcher.search_file(matcher, &file, &mut lines).ok()?;
    (!lines.binary && !lines.hits.is_empty()).then_some(Found { path, rel: rel.into(), hits: lines.hits })
}

struct Lines<'a> {
    matcher: &'a RegexMatcher,
    hits: Vec<Hit>,
    binary: bool,
}

impl Sink for Lines<'_> {
    type Error = std::io::Error;

    fn matched(&mut self, _: &Searcher, found: &SinkMatch<'_>) -> Result<bool, Self::Error> {
        let bytes = found.bytes();
        let bytes = bytes.strip_suffix(b"\n").unwrap_or(bytes);
        let bytes = bytes.strip_suffix(b"\r").unwrap_or(bytes);
        let line = found.line_number().unwrap_or(1);
        self.matcher
            .find_iter(bytes, |one| {
                if !one.is_empty() {
                    let (text, at) = excerpt(bytes, one.start(), one.end());
                    self.hits.push(Hit { line, column: String::from_utf8_lossy(&bytes[..one.start()]).chars().count() + 1, text, at });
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

/// A line as a narrow list shows it: not indented, and from a little before the match, which is otherwise
/// out of sight.
fn excerpt(line: &[u8], start: usize, end: usize) -> (String, [usize; 2]) {
    let indent = line.iter().take(start).take_while(|byte| byte.is_ascii_whitespace()).count();
    let is_start = |at: usize| line.get(at).is_none_or(|byte| byte & 0xc0 != 0x80);
    let near = |mut at: usize| {
        while !is_start(at) {
            at += 1;
        }
        at
    };
    let from = if start - indent > BEFORE { near(start - BEFORE / 2) } else { indent };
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
    use crate::files::tests::project;

    type Hits = Vec<(String, u64, usize, String)>;

    fn found(root: &Path, guard: &Guard, query: Query) -> Result<(Hits, bool), String> {
        let mut all = Vec::new();
        let done = search(&Query { root: root.into(), ..query }, guard, &|| false, &mut |found| {
            all.extend(found.into_iter().flat_map(|file| file.hits.into_iter().map(move |hit| (file.rel.clone(), hit.line, hit.column, hit.text[hit.at[0]..hit.at[1]].to_string()))));
        })?;
        Ok((all, done.more))
    }

    fn places(root: &Path, guard: &Guard, query: Query) -> Vec<(String, u64, usize)> {
        found(root, guard, query).unwrap().0.into_iter().map(|(rel, line, column, _)| (rel, line, column)).collect()
    }

    const FILES: [(&str, &str); 7] = [
        ("src/a.rs", "let needle = 1;\r\n\tété Needle needles\n"),
        ("docs/b.md", "a needle\n"),
        (".gitignore", "*.log"),
        (".git/HEAD", "needle"),
        ("out.log", "needle\n"),
        (".env", "needle"),
        ("bin", "needle\0\n"),
    ];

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
            let (text, at) = excerpt(line.as_bytes(), start, start + word.len());
            assert_eq!(&text[at[0]..at[1]], word);
            text
        };
        assert_eq!(cut("\t\tlet a\t= 1;", "a"), "let a = 1;");
        assert_eq!(cut(&format!("{}needle{}", "é".repeat(100), "ü".repeat(400)), "needle").chars().next(), Some('…'));
        assert!(cut(&format!("{}needle{}", "é".repeat(100), "ü".repeat(400)), "needle").len() < LINE_MAX + 8);
        let long = "n".repeat(1000);
        let (text, at) = excerpt(long.as_bytes(), 0, 1000);
        assert_eq!((text.len(), at), (LINE_MAX, [0, LINE_MAX]));
    }

    /// The order of the paths, whichever thread was first; and where it stops, it says so.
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
