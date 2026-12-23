//! Links in a terminal (src/term_links.odin): an OSC 8 hyperlink, a web or mail URL in the text, or
//! the path of a file that is there, with an optional line or heading. A soft-wrapped line is read
//! as one.
//!
//! What a program prints is not trusted: only http, https and mailto URLs that show where they go
//! are links, and only regular files that are not credentials. (The core checks both again when one
//! is opened.) Network and removable volumes are never looked at: a stat there can hang.
//!
//! A look at any disk can take long, so finding a link is two steps: [`links_at`] reads the grid and
//! says what may be one, by the text alone, and [`first_there`] looks which of those files are there,
//! on a background thread.

use std::path::{Component, Path, PathBuf};

use ghostty_sys::{Point, PointSpace, Terminal};

/// Soft-wrapped rows read either side of the pointer's.
const MAX_ROWS: u32 = 8;
/// The second cell of a wide character, in a line's characters (a noncharacter; '\0': an empty cell).
const SPACER: char = '\u{10ffff}';

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum LinkTarget {
    /// http, https or mailto
    Url(String),
    File(FileLink),
}

/// The pattern of a mod's `[[link_handlers]]`: what clicked links it is for.
#[derive(Clone, Debug)]
pub struct LinkPattern(regex::Regex);

impl LinkPattern {
    /// What a pattern may take once it is compiled: a short one can ask for a lot.
    const COMPILED_MAX: usize = 1 << 20;

    /// None: it does not compile, or not within that.
    pub fn new(pattern: &str) -> Option<Self> {
        regex::RegexBuilder::new(pattern).size_limit(Self::COMPILED_MAX).build().ok().map(Self)
    }

    /// Whether it is anywhere in `text`.
    pub fn is_in(&self, text: &str) -> bool {
        self.0.is_match(text)
    }
}

/// A file to show: its absolute path, and a line (1 on) with its column, or a Markdown heading's id.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileLink {
    pub path: PathBuf,
    pub line: Option<u32>,
    pub column: Option<u32>,
    pub anchor: Option<String>,
}

/// Cells of one viewport row, both ends included.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Segment {
    pub row: u32,
    pub start: u16,
    pub end: u16,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TermLink {
    pub target: LinkTarget,
    /// an OSC 8 hyperlink: its text may say something else than its target
    pub osc8: bool,
    /// what to underline, top down
    pub segments: Vec<Segment>,
}

/// Which files count.
#[derive(Clone, Debug, Default)]
pub struct LinkContext {
    /// false: another machine's terminal, whose paths mean nothing here
    pub files: bool,
    /// what relative paths are relative to
    pub cwd: Option<PathBuf>,
    pub home: Option<PathBuf>,
}

impl LinkContext {
    /// For a terminal of this machine: its shell's reported directory (OSC 7), else `cwd`.
    pub fn local(t: &Terminal, cwd: Option<PathBuf>) -> Self {
        let pwd = t.pwd();
        let reported = if has_prefix(&pwd, "file://") { parse_file_url(&pwd).map(|f| f.path) } else { Some(PathBuf::from(pwd)).filter(|p| p.is_absolute()) };
        Self { files: true, cwd: reported.filter(|p| !slow_or_device(p)).or(cwd), home: std::env::home_dir() }
    }
}

// ---- which URLs open ----

/// `prefix` is lower case ASCII; `s` may be in any ASCII case (İ is not i).
fn has_prefix(s: &str, prefix: &str) -> bool {
    s.as_bytes().get(..prefix.len()).is_some_and(|p| p.eq_ignore_ascii_case(prefix.as_bytes()))
}

/// Characters that end a line, do not show, or reorder text (rune_breaks_line, rune_hidden).
fn misleading(c: char) -> bool {
    c.is_control()
        || matches!(c, '\u{2028}' | '\u{2029}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{2064}' | '\u{2066}'..='\u{206f}' | '\u{200b}'..='\u{200f}')
        || matches!(c, '\u{feff}' | '\u{fff9}'..='\u{fffb}' | '\u{e0000}'..='\u{e007f}' | '\u{61c}' | '\u{ad}' | '\u{180e}' | '\u{115f}' | '\u{1160}' | '\u{3164}' | '\u{ffa0}')
        || matches!(c, '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

/// Whether terminal output may open `url`: http or https with a host, or mailto with an address.
/// Refused: blanks, hidden and direction characters, a backslash (readers disagree on where the host
/// ends), and user info before the host (the host shown must be the one opened).
pub fn url_allowed(url: &str) -> bool {
    if url.chars().any(|c| c == ' ' || c == '\\' || misleading(c)) {
        return false;
    }
    for scheme in ["https://", "http://"] {
        if has_prefix(url, scheme) {
            let host = url[scheme.len()..].split(['/', '?', '#']).next().unwrap_or_default();
            return !host.is_empty() && !host.contains('@');
        }
    }
    has_prefix(url, "mailto:") && url.len() > "mailto:".len()
}

/// A URL for a tip or a menu: one line of at most `max` characters. It is cut after the host (or the
/// mail address), and a host that is too long in its middle, so where it goes always shows.
pub fn link_label(url: &str, max: usize) -> String {
    const HOST_TAIL: usize = 30;
    let s: Vec<char> = url.chars().filter(|c| c.is_control() || matches!(c, '\u{2028}' | '\u{2029}') || !misleading(*c)).map(|c| if misleading(c) { ' ' } else { c }).collect();
    if s.len() <= max {
        return s.into_iter().collect();
    }
    let find = |from: usize, any: &[char]| s[from..].iter().position(|c| any.contains(c)).map_or(s.len(), |i| from + i);
    let text: String = s.iter().collect();
    let (scheme, head) = if let Some(i) = text.find("://") {
        let scheme = text[..i].chars().count() + 3;
        (scheme, find(scheme, &['/', '?', '#']))
    } else if has_prefix(&text, "mailto:") {
        ("mailto:".len(), find(0, &['?']))
    } else {
        (0, 0)
    };
    let cut = |front: usize, back: usize, of: &[char]| of[..front].iter().chain(['…'].iter()).chain(&of[of.len() - back..]).collect::<String>();
    if head >= max {
        let room = max.saturating_sub(scheme + 1);
        if room < 2 {
            return cut(max.saturating_sub(1), 0, &s);
        }
        let tail = HOST_TAIL.min(room - 1);
        return cut(scheme + room - tail, tail, &s[..head]);
    }
    let room = max - head - 1;
    if room < 2 { cut(head, 0, &s) } else { cut(head + room.div_ceil(2), room / 2, &s) }
}

// ---- URLs in text ----

/// Printable ASCII but for a few that delimit, and letters and digits of any script.
fn url_char(c: char) -> bool {
    if c.is_ascii() { c.is_ascii_graphic() && !matches!(c, '<' | '>' | '"' | '`' | '{' | '}' | '|' | '\\' | '^') } else { c.is_alphanumeric() }
}

/// Where a run of URL characters from `i` ends. A wide character's second cell goes with it.
fn run_end(line: &[char], mut i: usize) -> usize {
    while i < line.len() && (url_char(line[i]) || (line[i] == SPACER && i > 0 && url_char(line[i - 1]))) {
        i += 1;
    }
    i
}

/// `end` without what closes a sentence, and closing brackets that were not opened after `start`.
fn trim_end(line: &[char], start: usize, mut end: usize) -> usize {
    let count = |end: usize, c: char| line[start..end].iter().filter(|x| **x == c).count();
    while end > start {
        let trim = match line[end - 1] {
            '.' | ',' | ':' | ';' | '!' | '?' | '\'' | '*' => true,
            ')' => count(end, ')') > count(end, '('),
            ']' => count(end, ']') > count(end, '['),
            _ => false,
        };
        if !trim {
            break;
        }
        end -= 1;
    }
    end
}

/// The URL over `line[at]`: its first and last index. Its scheme starts a word.
fn find_url(line: &[char], at: usize) -> Option<(usize, usize)> {
    let mut i = 0;
    while i <= at && i < line.len() {
        let starts_word = !line[..i].iter().rev().find(|c| **c != SPACER).is_some_and(|c| c.is_alphanumeric());
        let scheme = ["https://", "http://", "mailto:"].into_iter().find(|p| starts_word && line.len() - i >= p.len() && p.chars().zip(&line[i..]).all(|(a, b)| a == b.to_ascii_lowercase()));
        let Some(scheme) = scheme else {
            i += 1;
            continue;
        };
        let body = i + scheme.len();
        let end = trim_end(line, i, run_end(line, body)).max(body);
        if end > body && (i..end).contains(&at) {
            return Some((i, end - 1));
        }
        i = end;
    }
    None
}

fn text_of(line: &[char]) -> String {
    line.iter().filter(|c| **c != SPACER && **c != '\0').collect()
}

// ---- files ----

/// The path without `.`, `..` and doubled slashes, by its text alone.
fn clean(p: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in p.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                out.pop();
            }
            c => out.push(c),
        }
    }
    out
}

/// A Windows network path or device (`\\server\share`, `//server/share`, `\\.\`): a look at one signs in to
/// that server. `\\?\C:\` is a local path written out.
fn unc(p: &Path) -> bool {
    let b = p.as_os_str().as_encoded_bytes();
    let slashes = b.iter().take(2).filter(|b| matches!(b, b'/' | b'\\')).count();
    slashes == 2 && !b.strip_prefix(br"\\?\").is_some_and(|rest| rest.get(1) == Some(&b':'))
}

/// Network and mounted volumes (a stat can hang, or mount one), and devices.
fn slow_or_device(p: &Path) -> bool {
    let cleaned = clean(p);
    unc(p) || ["/net", "/Volumes", "/System/Volumes/Data/net", "/dev"].iter().any(|d| cleaned.starts_with(d))
}

/// Keys, tokens and sign-ins, by name and by the folders that hold them (src/fsio/cred.odin).
fn secret(p: &Path, home: Option<&Path>) -> bool {
    let name = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
    let dotfiles = [".env", ".envrc", ".netrc", ".npmrc", ".pypirc", ".htpasswd", ".git-credentials", ".pgpass", ".credentials.json", ".claude.json"];
    let sign_ins = ["auth.json", "oauth.json", "mcp-auth.json", "models-store.json"];
    dotfiles.contains(&&*name)
        || sign_ins.contains(&&*name)
        || name.starts_with(".env.")
        || ["id_rsa", "id_dsa", "id_ecdsa", "id_ed25519"].iter().any(|k| name.starts_with(k))
        || [".pem", ".key", ".p12", ".pfx", ".keystore", ".jks", ".keychain", ".keychain-db"].iter().any(|e| name.ends_with(e))
        || p.to_string_lossy().contains("/Library/Keychains/")
        || home.is_some_and(|h| [".ssh", ".aws", ".gnupg", ".kube", ".docker/config.json", ".config/gh/hosts.yml"].iter().any(|s| p.starts_with(h.join(s))))
}

/// `p` cleaned, if its name is one that may be looked at and shown. Does not touch the disk.
fn nameable(p: &Path, home: Option<&Path>) -> Option<PathBuf> {
    let cleaned = clean(p);
    (cleaned.is_absolute() && !slow_or_device(p) && !secret(&cleaned, home)).then_some(cleaned)
}

/// Whether a [`nameable`] path is a regular file, and what it leads to may be shown too. Blocks.
fn showable(p: &Path, home: Option<&Path>) -> bool {
    #[cfg(test)]
    tests::LOOKS.set(tests::LOOKS.get() + 1);
    if !p.metadata().is_ok_and(|m| m.is_file()) {
        return false;
    }
    let Ok(real) = p.canonicalize() else { return false };
    let real_home = home.and_then(|h| h.canonicalize().ok());
    !slow_or_device(&real) && !secret(&real, home) && !secret(&real, real_home.as_deref())
}

fn parse_line(s: &str) -> Option<u32> {
    if s.is_empty() || s.len() > 10 || !s.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    s.parse().ok().filter(|n| (1..=1 << 30).contains(n))
}

/// What follows a `#`: `L12`, `L12-L20` or `L12-20` a line, anything else a heading.
fn parse_fragment(f: &str) -> (Option<u32>, Option<String>) {
    if let Some(rest) = f.strip_prefix(['L', 'l']) {
        let (first, last) = rest.split_once('-').unwrap_or((rest, "1"));
        let last = last.strip_prefix(['L', 'l']).unwrap_or(last);
        if let Some(n) = parse_line(first).filter(|_| !last.is_empty() && last.bytes().all(|b| b.is_ascii_digit())) {
            return (Some(n), None);
        }
    }
    (None, Some(f.to_string()).filter(|f| !f.is_empty()))
}

/// A line, and maybe a column in it.
type Place = (u32, Option<u32>);

/// Splits `:line`, `:line:col`, `(line)`, `(line:col)`, `#Lline` or `#heading` off a path.
fn split_position(s: &str) -> (&str, Option<Place>, Option<String>) {
    if let Some((base, fragment)) = s.split_once('#').filter(|(b, _)| !b.is_empty()) {
        let (line, anchor) = parse_fragment(fragment);
        return (base, line.map(|n| (n, None)), anchor);
    }
    if let Some((base, inner)) = s.strip_suffix(')').and_then(|s| s.rsplit_once('(')).filter(|(b, _)| !b.is_empty()) {
        let (line, col) = inner.split_once(':').map_or((inner, None), |(line, col)| (line, Some(col)));
        let column = col.map(parse_line);
        if let (Some(n), None | Some(Some(_))) = (parse_line(line), column) {
            return (base, Some((n, column.flatten())), None);
        }
    }
    if let Some((base, last)) = s.rsplit_once(':').filter(|(b, _)| !b.is_empty())
        && let Some(n) = parse_line(last)
    {
        return match base.rsplit_once(':').filter(|(b, _)| !b.is_empty()).and_then(|(b, line)| Some((b, parse_line(line)?))) {
            Some((base, line)) => (base, Some((line, Some(n))), None),
            None => (base, Some((n, None)), None),
        };
    }
    (s, None, None)
}

/// A slash or an extension: plain words are not looked up.
fn looks_like_path(s: &str) -> bool {
    if matches!(s, "" | "/" | "." | "..") {
        return false;
    }
    s.contains('/')
        || s.rsplit_once('.').is_some_and(|(stem, ext)| !stem.is_empty() && (1..=16).contains(&ext.len()) && ext.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'_' | b'-')))
}

fn file_link(path: PathBuf, place: Option<Place>, anchor: Option<String>) -> FileLink {
    let markdown = path.extension().is_some_and(|e| ["md", "markdown", "mdx"].iter().any(|m| e.eq_ignore_ascii_case(m)));
    FileLink { path, line: place.map(|(line, _)| line), column: place.and_then(|(_, column)| column), anchor: anchor.filter(|_| markdown) }
}

/// The files `s` (a path or a file:// URL) may name, the likeliest first.
fn files_named(s: &str, cx: &LinkContext) -> Vec<FileLink> {
    if s.is_empty() || s.len() > 1024 {
        return Vec::new();
    }
    let home = cx.home.as_deref();
    let file = |path: &Path, line, anchor| nameable(path, home).map(|p| file_link(p, line, anchor));
    if has_prefix(s, "file://") {
        let Some(f) = parse_file_url(s) else { return Vec::new() };
        // a position the program put in the path
        let split = f.path.to_str().map(split_position).filter(|(base, ..)| f.line.is_none() && f.anchor.is_none() && Path::new(base) != f.path);
        let split = split.and_then(|(base, line, anchor)| file(Path::new(base), line, anchor));
        return file(&f.path, f.line.map(|line| (line, f.column)), f.anchor.clone()).into_iter().chain(split).collect();
    }
    let resolve = |base: &str, line, anchor| {
        if !looks_like_path(base) || unc(Path::new(base)) {
            return None;
        }
        let path = match base.strip_prefix("~/") {
            Some(rest) => home?.join(rest),
            None if base.starts_with('/') => PathBuf::from(base),
            None => cx.cwd.as_ref()?.join(base),
        };
        file(&path, line, anchor)
    };
    let (base, place, anchor) = split_position(s);
    // what looked like a position may be part of the name (notes#2.md)
    let whole = (base != s).then(|| resolve(s, None, None)).flatten();
    resolve(base, place, anchor).into_iter().chain(whole).collect()
}

fn this_host(host: &str) -> bool {
    let host = host.to_ascii_lowercase();
    if host.is_empty() || host == "localhost" {
        return true;
    }
    let Some(own) = own_host() else { return false };
    let short = |h: &str| h.strip_suffix(".local").unwrap_or(h).to_string();
    host == own || short(&host) == short(&own)
}

#[cfg(unix)]
fn own_host() -> Option<String> {
    let mut buf = [0u8; 256];
    // SAFETY: the buffer and its length.
    if unsafe { libc::gethostname(buf.as_mut_ptr().cast(), buf.len()) } != 0 {
        return None;
    }
    let n = buf.iter().position(|b| *b == 0)?;
    std::str::from_utf8(&buf[..n]).ok().filter(|h| !h.is_empty()).map(str::to_ascii_lowercase)
}

#[cfg(not(unix))]
fn own_host() -> Option<String> {
    None
}

/// The file a `file://` URL of this machine names (`ls --hyperlink`, rg, eza write the host in).
pub fn parse_file_url(url: &str) -> Option<FileLink> {
    if !has_prefix(url, "file://") || url.chars().any(|c| c.is_ascii_control()) {
        return None;
    }
    let rest = &url["file://".len()..];
    let (host, rest) = rest.split_at(rest.find('/')?);
    if !this_host(host) {
        return None;
    }
    let (rest, fragment) = rest.split_once('#').unwrap_or((rest, ""));
    let path = rest.split('?').next().filter(|p| p.len() > 1)?;
    let mut bytes = Vec::with_capacity(path.len());
    let mut it = path.bytes();
    while let Some(b) = it.next() {
        if b != b'%' {
            bytes.push(b);
            continue;
        }
        let mut hex = || (it.next()? as char).to_digit(16);
        let b = (hex()? << 4 | hex()?) as u8;
        if b.is_ascii_control() {
            return None;
        }
        bytes.push(b);
    }
    let (line, anchor) = parse_fragment(fragment);
    Some(FileLink { path: String::from_utf8(bytes).ok()?.into(), line, column: None, anchor })
}

/// What may be a file's path over `line[at]`, the likeliest first: first and last index, and the file.
fn find_files(line: &[char], at: usize, cx: &LinkContext) -> Vec<(usize, usize, FileLink)> {
    let at = if line[at] == SPACER { at.saturating_sub(1) } else { at };
    if !url_char(line[at]) {
        return Vec::new();
    }
    let mut start = at;
    while start > 0 && (url_char(line[start - 1]) || (line[start - 1] == SPACER && start > 1 && url_char(line[start - 2]))) {
        start -= 1;
    }
    let end = run_end(line, at);
    let attempt = |from: usize| {
        let end = trim_end(line, from, end);
        let files = if (from..end).contains(&at) { files_named(&text_of(&line[from..end]), cx) } else { Vec::new() };
        files.into_iter().map(move |f| (from, end - 1, f))
    };
    // the whole run first, then after what often comes before a path: (path, key=path, a:path
    let openers = (start..=at).filter(|i| matches!(line[*i], '(' | '[' | '\'' | '*' | ',' | ';' | '=' | ':')).take(16);
    std::iter::once(start).chain(openers.map(|i| i + 1)).flat_map(attempt).collect()
}

/// The first of what [`links_at`] found that is there: a URL always is, a file if it is a regular one
/// that may be shown. Looks at the disk, so never on the window's thread.
pub fn first_there(candidates: Vec<TermLink>, home: Option<&Path>) -> Option<TermLink> {
    candidates.into_iter().find(|l| match &l.target {
        LinkTarget::Url(_) => true,
        LinkTarget::File(f) => showable(&f.path, home),
    })
}

// ---- reading the grid ----

#[derive(Clone, Default)]
struct LineCell {
    ch: char,
    uri: String,
}

/// Viewport row `y`, appended to `out`.
fn read_row(t: &Terminal, y: u32, out: &mut Vec<LineCell>) {
    for x in 0..t.cols() {
        let mut c = LineCell::default();
        if let Some(cell) = t.cell(PointSpace::Viewport, Point::new(x, y)) {
            c.ch = if cell.wide().is_spacer() { SPACER } else { cell.codepoint().unwrap_or('\0') };
            c.uri = cell.hyperlink();
        }
        out.push(c);
    }
}

/// What may be the link at a viewport cell, by its text alone, the likeliest first: one URL, or files
/// that [`first_there`] has to look for.
pub fn links_at(t: &Terminal, x: u16, y: u32, cx: &LinkContext) -> Vec<TermLink> {
    let (cols, rows) = (usize::from(t.cols()), u32::from(t.rows()));
    if usize::from(x) >= cols || y >= rows {
        return Vec::new();
    }
    let wraps = |y: u32| t.cell(PointSpace::Viewport, Point::new(0, y)).is_some_and(|c| c.row_wraps());
    let (mut top, mut bottom) = (y, y);
    while top > 0 && y - top < MAX_ROWS && wraps(top - 1) {
        top -= 1;
    }
    while bottom + 1 < rows && bottom - y < MAX_ROWS && wraps(bottom) {
        bottom += 1;
    }
    let mut cells = Vec::with_capacity((bottom - top + 1) as usize * cols);
    for y in top..=bottom {
        read_row(t, y, &mut cells);
    }
    let at = (y - top) as usize * cols + usize::from(x);
    // cells first..=last of the line, as a run on each of its rows
    let segments = |first: usize, last: usize| {
        (first / cols..=last / cols)
            .map(|r| Segment { row: top + r as u32, start: if r == first / cols { (first % cols) as u16 } else { 0 }, end: if r == last / cols { last % cols } else { cols - 1 } as u16 })
            .collect()
    };

    let uri = cells[at].uri.clone();
    if !uri.is_empty() {
        // a hyperlink is what it says or nothing: its text is never read for another
        let targets: Vec<LinkTarget> = if url_allowed(&uri) {
            vec![LinkTarget::Url(uri.clone())]
        } else if cx.files && has_prefix(&uri, "file://") {
            files_named(&uri, cx).into_iter().map(LinkTarget::File).collect()
        } else {
            Vec::new()
        };
        if targets.is_empty() {
            return Vec::new();
        }
        let segments = hyperlink_segments(t, y, &uri);
        return targets.into_iter().map(|target| TermLink { target, osc8: true, segments: segments.clone() }).collect();
    }
    let line: Vec<char> = cells.iter().map(|c| c.ch).collect();
    if let Some((first, last)) = find_url(&line, at) {
        let url = text_of(&line[first..=last]);
        if url_allowed(&url) {
            return vec![TermLink { target: LinkTarget::Url(url), osc8: false, segments: segments(first, last) }];
        }
    }
    if !cx.files {
        return Vec::new();
    }
    find_files(&line, at, cx).into_iter().map(|(first, last, file)| TermLink { target: LinkTarget::File(file), osc8: false, segments: segments(first, last) }).collect()
}

/// Every run of cells linked to `uri` on row `y` and on the rows next to it, up to the first without
/// one: a program that breaks a long link over rows itself (in a table's column, say) opens it again
/// on each.
fn hyperlink_segments(t: &Terminal, y: u32, uri: &str) -> Vec<Segment> {
    let runs = |y: u32| {
        let mut cells = Vec::new();
        read_row(t, y, &mut cells);
        let mut out: Vec<Segment> = Vec::new();
        for (x, _) in cells.iter().enumerate().filter(|(_, c)| c.uri == uri) {
            let x = x as u16;
            match out.last_mut() {
                Some(s) if s.end + 1 == x => s.end = x,
                _ => out.push(Segment { row: y, start: x, end: x }),
            }
        }
        out
    };
    let above = (y.saturating_sub(MAX_ROWS)..y).rev().map(runs).take_while(|r| !r.is_empty());
    let below = (y..=(y + MAX_ROWS).min(u32::from(t.rows()) - 1)).map(runs).take_while(|r| !r.is_empty());
    let mut out: Vec<Segment> = above.flatten().chain(below.flatten()).collect();
    out.sort_by_key(|s| (s.row, s.start));
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How often the disk was looked at.
        pub(super) static LOOKS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    /// Both steps at once.
    fn link_at(t: &Terminal, x: u16, y: u32, cx: &LinkContext) -> Option<TermLink> {
        first_there(links_at(t, x, y, cx), cx.home.as_deref())
    }

    fn url_in(line: &str, at: usize) -> String {
        let line: Vec<char> = line.chars().collect();
        find_url(&line, at).map(|(a, b)| text_of(&line[a..=b])).unwrap_or_default()
    }

    #[test]
    fn a_handlers_pattern_is_anywhere_in_a_link_and_of_a_bounded_size() {
        let pull = LinkPattern::new(r"git\.test/[^/]+/pull/\d+").unwrap();
        assert_eq!(["https://git.test/a/pull/12#x", "https://gitstest/a/pull/12", "https://git.test/a/pull/"].map(|link| pull.is_in(link)), [true, false, false]);
        for pattern in ["(", "a(?=b)", r"(a)\1", r"(\w{100}){100}"] {
            assert!(LinkPattern::new(pattern).is_none(), "{pattern}");
        }
        assert!(regex::Regex::new(r"(\w{40}){3}").is_ok() && LinkPattern::new(r"(\w{40}){3}").is_none(), "less than the library lets it be");
    }

    #[test]
    fn urls_in_text() {
        for (line, at, want) in [
            ("see https://example.com/a/b now", 4, "https://example.com/a/b"),
            ("see https://example.com/a/b now", 26, "https://example.com/a/b"),
            ("see https://example.com/a/b now", 2, ""),
            ("see https://example.com/a/b now", 27, ""),
            ("Go to https://example.com/x.", 8, "https://example.com/x"),
            ("at https://example.com/x, then", 8, "https://example.com/x"),
            ("is it https://example.com/x?", 8, "https://example.com/x"),
            ("'https://example.com/q?a=1&b=2';", 3, "https://example.com/q?a=1&b=2"),
            ("\"http://example.com/\"", 3, "http://example.com/"),
            ("(see https://example.com/x)", 8, "https://example.com/x"),
            ("(https://en.wikipedia.org/wiki/Foo_(bar))", 8, "https://en.wikipedia.org/wiki/Foo_(bar)"),
            ("[link](https://example.com/y).", 10, "https://example.com/y"),
            ("<https://example.com/z>", 4, "https://example.com/z"),
            ("https://example.com/a[1]]", 4, "https://example.com/a[1]"),
            ("│https://example.com/x│", 4, "https://example.com/x"),
            ("mail mailto:someone@example.invalid.", 8, "mailto:someone@example.invalid"),
            ("xhttps://example.com", 4, ""),
            ("https:// nothing", 2, ""),
            ("HTTPS://EXAMPLE.COM/", 2, "HTTPS://EXAMPLE.COM/"),
            ("http://a.example http://b.example", 20, "http://b.example"),
            ("file:///etc/passwd", 3, ""),
            ("javascript:alert(1)", 3, ""),
            ("ftp://example.com/", 3, ""),
            ("x maİlto:a@example.invalid", 4, ""),
            ("see https://日本.jp/x now", 6, "https://日本.jp/x"),
        ] {
            assert_eq!(url_in(line, at), want, "{line} at {at}");
        }
    }

    #[test]
    fn urls_that_open() {
        for u in
            ["https://example.com", "http://localhost:8080/x", "mailto:a@example.invalid", "HTTPS://Example.com/", "https://example.com/@user", "https://example.com/?to=a@b.c", "https://日本.jp/x"]
        {
            assert!(url_allowed(u), "{u}");
        }
        for u in [
            "",
            "file:///etc/passwd",
            "javascript:alert(1)",
            "data:text/html,hi",
            "vscode://x",
            "ssh://host",
            "about:blank",
            "https://",
            "http:///x",
            "http://?x",
            "mailto:",
            "https://exa mple.com",
            "  https://example.com",
            "https://example.com/\x07",
            "https://a.com\\@evil.com/",
            "https://a.com/x\\y",
            "https://user@evil.example/",
            "http://good.example@evil.example/x",
            "maİlto:a@example.invalid",
            "httpſ://example.com",
            "https://example.com/\u{202e}evil",
            "https://exa\u{200b}mple.com/",
            "https://example.com/\u{2066}x",
            "https://example.com/\u{ad}",
        ] {
            assert!(!url_allowed(u), "{u:?}");
        }
    }

    #[test]
    fn labels_show_where_a_link_goes() {
        assert_eq!(link_label("https://example.com/x", 60), "https://example.com/x");
        let got = link_label(&format!("https://example.com/{}/end", "a".repeat(300)), 60);
        assert!(got.starts_with("https://example.com/a") && got.ends_with("/end") && got.contains('…'), "{got}");
        let got = link_label(&format!("mailto:a@example.invalid?body={}", "x".repeat(60_000)), 80);
        assert!(got.starts_with("mailto:a@example.invalid"), "{got}");
        for max in [80, 60, 40] {
            let got = link_label(&format!("https://accounts.google.com.{}.evil.io/login", "q".repeat(260)), max);
            assert!(got.starts_with("https://") && got.contains("qqqq.evil.io"), "{got}");
        }
        // every length is bounded, whatever there is room for
        let urls = [format!("https://{}.io/{}", "b".repeat(77), "p".repeat(50)), format!("日本語{}", "x".repeat(99)), "https://a/\n\u{202e}b".repeat(20)];
        for u in &urls {
            for max in 2..90 {
                let got = link_label(u, max);
                assert!(got.chars().count() <= max && !got.contains(misleading), "{max}: {got:?}");
            }
        }
    }

    fn term(cols: u16, rows: u16, text: &str) -> Terminal {
        let mut t = Terminal::new(cols, rows).unwrap();
        t.write(text.as_bytes());
        t
    }

    fn url(l: &TermLink) -> &str {
        match &l.target {
            LinkTarget::Url(u) => u,
            LinkTarget::File(f) => f.path.to_str().unwrap(),
        }
    }

    fn seg(row: u32, start: u16, end: u16) -> Segment {
        Segment { row, start, end }
    }

    #[test]
    fn a_wrapped_url_is_one() {
        let cx = LinkContext::default();
        let long = "https://example.com/aaaaaaaaaabbbbbbbbbbcccccccccc";
        let t = term(20, 5, &format!("go {long} ok\r\n"));
        for (x, y) in [(3, 0), (5, 1), (12, 2)] {
            let l = link_at(&t, x, y, &cx).unwrap();
            assert_eq!((url(&l), l.osc8), (long, false));
            assert_eq!(l.segments, [seg(0, 3, 19), seg(1, 0, 19), seg(2, 0, 12)]);
        }
        assert_eq!(link_at(&t, 15, 2, &cx), None);
        assert_eq!(link_at(&t, 99, 99, &cx), None);
        let t = term(20, 5, "https://example.com/\r\nbcd\r\n");
        assert_eq!(url(&link_at(&t, 2, 0, &cx).unwrap()), "https://example.com/");
        assert_eq!(link_at(&t, 1, 1, &cx), None, "a line break ends it");
    }

    #[test]
    fn a_hyperlink_a_program_broke_over_rows() {
        let cx = LinkContext::default();
        let table = |open: &str, close: &str| {
            format!(
                "│ Kind │ Link           │ Stat │\r\n│ PR   │ {open}https://github{close} │ merg │\r\n│      │ {open}.com/acme/proj{close} │ ed   │\r\n│      │ {open}ects/pull/4242{close} │      │\r\n└──────┴────────────────┴──────┘\r\n"
            )
        };
        let t = term(40, 8, &table("\x1b]8;;https://github.com/acme/projects/pull/4242\x1b\\", "\x1b]8;;\x1b\\"));
        for (x, y) in [(15, 2), (9, 1), (22, 3)] {
            let l = link_at(&t, x, y, &cx).unwrap();
            assert_eq!((url(&l), l.osc8), ("https://github.com/acme/projects/pull/4242", true));
            assert_eq!(l.segments, [seg(1, 9, 22), seg(2, 9, 22), seg(3, 9, 22)]);
        }
        for (x, y) in [(3, 1), (26, 1), (26, 2), (12, 0), (12, 4)] {
            assert_eq!(link_at(&t, x, y, &cx), None, "at {x},{y}");
        }
        // as plain text each row is on its own
        let t = term(40, 8, &table("", ""));
        let l = link_at(&t, 12, 1, &cx).unwrap();
        assert_eq!((url(&l), &l.segments[..]), ("https://github", &[seg(1, 9, 22)][..]));
        assert_eq!(link_at(&t, 12, 2, &cx), None);
    }

    #[test]
    fn wide_characters_in_links() {
        let cx = LinkContext::default();
        let t = term(30, 5, "a https://日本.jp/x b\r\n\x1b]8;;https://example.com/jp\x1b\\日本語\x1b]8;;\x1b\\ c\r\n");
        for x in [3, 10, 11, 13, 18] {
            let l = link_at(&t, x, 0, &cx).unwrap();
            assert_eq!((url(&l), &l.segments[..]), ("https://日本.jp/x", &[seg(0, 2, 18)][..]));
        }
        for x in [0, 1, 4, 5] {
            let l = link_at(&t, x, 1, &cx).unwrap();
            assert_eq!((url(&l), &l.segments[..]), ("https://example.com/jp", &[seg(1, 0, 5)][..]));
        }
        // a target that is refused is no link, whatever the text says
        let t = term(40, 2, "\x1b]8;;javascript:alert(1)\x1b\\https://good.example\x1b]8;;\x1b\\");
        assert_eq!(link_at(&t, 3, 0, &cx), None);
    }

    #[cfg(unix)]
    #[test]
    fn file_urls() {
        let f = |u: &str| parse_file_url(u).map(|f| (f.path.to_str().unwrap().to_string(), f.line, f.anchor));
        let some = |p: &str, line, anchor: Option<&str>| Some((p.to_string(), line, anchor.map(str::to_string)));
        assert_eq!(f("file:///Users/test/my%20plan.md"), some("/Users/test/my plan.md", None, None));
        assert_eq!(f("file://localhost/tmp/main.odin#L12"), some("/tmp/main.odin", Some(12), None));
        assert_eq!(f("FILE:///tmp/main.odin#L12-L20"), some("/tmp/main.odin", Some(12), None));
        assert_eq!(f("file:///tmp/plan.md?x#my-heading"), some("/tmp/plan.md", None, Some("my-heading")));
        assert_eq!(f(&format!("file://{}/tmp/a#L7", own_host().unwrap())), some("/tmp/a", Some(7), None));
        for bad in [
            "file://evil.example/etc/passwd",
            "file://user@localhost/etc/passwd",
            "file:///tmp/a%00b",
            "file:///tmp/a\0b",
            "file:///tmp/a%0ab",
            "file:///tmp/a%ffb",
            "file:///tmp/a%2",
            "file://",
            "file://localhost",
            "https://example.com/a.md",
        ] {
            assert_eq!(f(bad), None, "{bad:?}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn files_in_text() {
        let dir = tempfile::tempdir().unwrap();
        let base = dir.path().canonicalize().unwrap();
        let (home, proj) = (base.join("home"), base.join("home/proj"));
        for f in [
            "proj/src/main.odin",
            "proj/README.md",
            "proj/foo_(bar).md",
            "notes.md",
            "proj/my plan.md",
            "proj/notes#2.md",
            "proj/.env",
            "proj/.env.local",
            ".ssh/id_rsa",
            ".ssh/config.txt",
            "proj/plainword",
            "proj/server.key",
        ] {
            let p = home.join(f);
            std::fs::create_dir_all(p.parent().unwrap()).unwrap();
            std::fs::write(p, "hello\n").unwrap();
        }
        std::os::unix::fs::symlink(home.join("proj/.env"), home.join("proj/innocent.txt")).unwrap();
        let cx = |cwd: &Path| LinkContext { files: true, cwd: Some(cwd.into()), home: Some(home.clone()) };
        let find = |line: &str, needle: &str, cwd: &Path| {
            let chars: Vec<char> = line.chars().collect();
            let at = line[..line.find(needle).unwrap()].chars().count() + 1;
            let found = find_files(&chars, at, &cx(cwd)).into_iter().find(|(_, _, f)| showable(&f.path, Some(&home)));
            found.map(|(a, b, f)| (text_of(&chars[a..=b]), f.path, f.line, f.anchor))
        };
        let (main, readme) = (proj.join("src/main.odin"), proj.join("README.md"));
        let abs = main.to_str().unwrap();
        let space = format!("file://{}/my%20plan.md#L5", proj.display());
        // the line, a part of the path, the directory; the text, the file, its line and heading
        type Case<'a> = (&'a str, &'a str, &'a Path, &'a str, &'a Path, Option<u32>, Option<&'a str>);
        let cases: &[Case] = &[
            (&format!("open {abs} now"), "main", &proj, abs, &main, None, None),
            ("see ~/notes.md#intro.", "notes", &proj, "~/notes.md#intro", &home.join("notes.md"), None, Some("intro")),
            ("error in src/main.odin:42:10: bad", "src", &proj, "src/main.odin:42:10", &main, Some(42), None),
            ("check ./src/main.odin:7,", "src", &proj, "./src/main.odin:7", &main, Some(7), None),
            ("see ../README.md#L3-L9!", "READ", &proj.join("src"), "../README.md#L3-L9", &readme, Some(3), None),
            ("read README.md now", "READ", &proj, "README.md", &readme, None, None),
            ("(see foo_(bar).md)", "foo", &proj, "foo_(bar).md", &proj.join("foo_(bar).md"), None, None),
            ("[plan](README.md).", "READ", &proj, "README.md", &readme, None, None),
            (&format!("plan: {space}."), "file", &proj, &space, &proj.join("my plan.md"), Some(5), None),
            ("Error at src/main.odin(42:5) here", "src", &proj, "src/main.odin(42:5)", &main, Some(42), None),
            ("see notes#2.md now", "notes", &proj, "notes#2.md", &proj.join("notes#2.md"), None, None),
            ("src/main.odin#heading", "src", &proj, "src/main.odin#heading", &main, None, None), // headings are Markdown's
        ];
        for (line, needle, cwd, text, path, n, anchor) in cases {
            assert_eq!(find(line, needle, cwd), Some((text.to_string(), path.to_path_buf(), *n, anchor.map(str::to_string))), "{line}");
        }
        for (text, column) in [("a.rs:42:10", Some(10)), ("a.rs(42:5)", Some(5)), ("a.rs:42", None), ("a.rs(42)", None), ("a.rs#L42", None)] {
            assert_eq!(split_position(text), ("a.rs", Some((42, column)), None), "{text}");
        }
        for (line, needle) in [
            ("missing src/does_not_exist.odin here", "src"),
            ("dir ./src here", "src"),
            ("word plainword here", "plain"),
            ("secret ./.env here", ".env"),
            ("secret ./.env.local here", ".env"),
            ("key ~/.ssh/id_rsa here", ".ssh"),
            ("in ~/.ssh/config.txt here", ".ssh"),
            ("key server.key here", "server"),
            ("a link innocent.txt to .env", "innocent"),
        ] {
            assert_eq!(find(line, needle, &proj), None, "{line}");
        }
        for p in ["/net/attacker.example/notes.md", "/Volumes/Gone/notes.md", "/dev/null", "/tmp/../dev/null"] {
            assert_eq!(nameable(Path::new(p), None), None, "{p}");
        }

        // on the grid: an OSC 8 file link, and a path wrapped over rows
        let text = format!("a \x1b]8;;file://{}#title\x1b\\open plan\x1b]8;;\x1b\\ \x1b]8;;file://{}\x1b\\secret\x1b]8;;\x1b\\\r\n", readme.display(), proj.join(".env").display());
        let t = term(40, 5, &text);
        let l = link_at(&t, 5, 0, &cx(&proj)).unwrap();
        assert_eq!(l.target, LinkTarget::File(FileLink { path: readme.clone(), line: None, column: None, anchor: Some("title".into()) }));
        assert_eq!((l.osc8, &l.segments[..]), (true, &[seg(0, 2, 10)][..]));
        assert_eq!(link_at(&t, 14, 0, &cx(&proj)), None, "a credential");
        assert_eq!(link_at(&t, 5, 0, &LinkContext { files: false, ..cx(&proj) }), None, "another machine's");
        let t = term(12, 5, "go src/main.odin:14 ok");
        for (x, y) in [(3, 0), (5, 1)] {
            let l = link_at(&t, x, y, &cx(&proj)).unwrap();
            assert_eq!(l.target, LinkTarget::File(FileLink { path: main.clone(), line: Some(14), column: None, anchor: None }));
            assert_eq!(l.segments, [seg(0, 3, 11), seg(1, 0, 6)]);
        }
        // relative to where the shell says it is
        let t = term(40, 2, &format!("\x1b]7;file://localhost{}\x07README.md", proj.display()));
        assert!(link_at(&t, 1, 0, &LinkContext::local(&t, None)).is_some());
        let t = term(40, 2, "\x1b]7;file://localhost/net/x\x07");
        assert_eq!(LinkContext::local(&t, Some("/tmp".into())).cwd, Some("/tmp".into()));
    }

    /// What the pointer is over is found without the disk: the same whether its files are there or not.
    #[cfg(unix)]
    #[test]
    fn finding_links_never_looks_at_the_disk() {
        let dir = tempfile::tempdir().unwrap();
        let cx = LinkContext { files: true, cwd: Some(dir.path().into()), home: Some(dir.path().into()) };
        let t = term(60, 6, &format!("a.md:3 (~/b.md) https://a.b/c {}\r\n\x1b]8;;file://{}/a.md:7\x1b\\osc\x1b]8;;\x1b\\", "x/".repeat(40), dir.path().display()));
        let sweep = || -> Vec<TermLink> { (0..6).flat_map(|y| (0..60).map(move |x| (x, y))).flat_map(|(x, y)| links_at(&t, x, y, &cx)).collect() };
        LOOKS.set(0);
        let before = sweep();
        assert!(before.len() > 100 && before.iter().any(|l| l.osc8));
        assert_eq!(first_there(links_at(&t, 0, 0, &cx), None), None);
        assert_ne!(LOOKS.replace(0), 0, "the second step does");
        std::fs::write(dir.path().join("a.md"), "x").unwrap();
        assert_eq!(sweep(), before);
        assert_eq!(LOOKS.get(), 0);
        assert!(first_there(links_at(&t, 0, 0, &cx), None).is_some());
    }

    /// A Windows network path is refused by its name, however it is written: a look at it would sign in
    /// to a server the program picked.
    #[test]
    fn network_paths_are_never_candidates() {
        for p in [r"\\server\share\x.md", "//server/share/x.md", r"\/server/share/x.md", r"/\server\share\x.md", r"\\?\UNC\server\share\x.md", r"\\.\pipe\x.md", "//?/UNC/server/x.md"] {
            assert!(slow_or_device(Path::new(p)), "{p}");
            let cx = LinkContext { files: true, cwd: Some("/work".into()), home: None };
            assert_eq!(files_named(p, &cx), [], "{p}");
            // nor relative to one
            assert_eq!(files_named("x.md", &LinkContext { cwd: Some(p.into()), ..cx }), [], "{p}");
        }
        for url in ["file:////server/share/x.md", "file://server/share/x.md", "file:///%5Cserver/share/x.md", "file://localhost//server/share/x.md:3"] {
            assert_eq!(files_named(url, &LinkContext { files: true, ..Default::default() }), [], "{url}");
        }
        let t = term(60, 2, "\x1b]7;file://localhost//server/share\x07see //server/share/x.md");
        assert_eq!(links_at(&t, 10, 0, &LinkContext { files: true, ..Default::default() }), []);
        assert_eq!(LinkContext::local(&t, None).cwd, None);
        for p in [r"\\?\C:\x.md", r"C:\x.md", "/x.md", "x//y.md"] {
            assert!(!unc(Path::new(p)), "{p}");
        }
    }
}
