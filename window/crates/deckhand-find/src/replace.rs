//! Replacing what a search found: which edits a file gets ([`Plan`]), what they make of its text and what
//! puts it back ([`Job`]), which files may be replaced in at all ([`gate`]), and writing to one nobody has
//! open ([`stage`], then [`Staged::commit`]).

use std::{
    collections::{HashMap, HashSet},
    ops::Range,
    path::PathBuf,
    sync::Arc,
};
#[cfg(unix)]
use std::{
    ffi::{OsStr, OsString},
    fs::File,
    io::{Read as _, Write as _},
    path::Path,
    sync::atomic::{AtomicU64, Ordering},
};

#[cfg(unix)]
use rustix::fs::{AtFlags, Mode, OFlags, RenameFlags, Stat};
use sha2::{Digest as _, Sha256};

#[cfg(unix)]
use crate::guard::{BESIDE, Guard, is_folder_at, open_as_it_is};
use crate::search::{FILE_MAX, Found};

/// How much of the texts that were replaced, and of those in their place, one replace keeps for its undo.
/// What is over it is not replaced.
pub const UNDO_MAX: usize = 64 << 20;

/// What tells a text from every other.
pub type Digest = [u8; 32];

pub fn digest(text: &[u8]) -> Digest {
    Sha256::digest(text).into()
}

/// At `at`, `new` instead of `old`. In bytes, as all here is.
#[derive(Clone, PartialEq, Eq, Debug)]
pub struct Edit {
    pub at: usize,
    pub old: String,
    /// One text for all the edits of a search, where that is what they are.
    pub new: Arc<str>,
}

impl Edit {
    pub fn grows(&self) -> isize {
        self.new.len() as isize - self.old.len() as isize
    }

    pub fn end(&self) -> usize {
        self.at + self.old.len()
    }
}

/// What one file gets.
#[derive(Clone, PartialEq, Debug)]
pub struct Job {
    pub path: PathBuf,
    /// Its path from the folder that was searched.
    pub rel: String,
    /// The text the edits are of: no other gets them.
    pub was: Digest,
    /// In their order, none over another.
    pub edits: Vec<Edit>,
    /// What it makes was only ever typed, and not saved: it is for the document, never for the disk.
    pub typed: bool,
}

impl Job {
    /// The text with its edits, and the job that makes the text before of it. Or why not.
    pub fn run(&self, text: &[u8]) -> Result<(Vec<u8>, Self), &'static str> {
        if digest(text) != self.was {
            return Err(CHANGED);
        }
        let mut out = Vec::with_capacity(text.len());
        let (mut from, mut back) = (0, Vec::with_capacity(self.edits.len()));
        for edit in &self.edits {
            if edit.at < from || text.get(edit.at..edit.end()) != Some(edit.old.as_bytes()) {
                return Err(CHANGED);
            }
            out.extend_from_slice(&text[from..edit.at]);
            back.push(Edit { at: out.len(), old: edit.new.to_string(), new: edit.old.as_str().into() });
            out.extend_from_slice(edit.new.as_bytes());
            from = edit.end();
        }
        out.extend_from_slice(&text[from..]);
        if out.len() as u64 > FILE_MAX {
            return Err(TOO_LARGE);
        }
        let back = Self { path: self.path.clone(), rel: self.rel.clone(), was: digest(&out), edits: back, typed: self.typed };
        Ok((out, back))
    }
}

/// A place in a file that can be replaced.
#[derive(Debug)]
struct Place {
    line: u64,
    /// Where it was when it was found: that and the line are its name.
    column: usize,
    /// Where it is now, after others of its line were replaced.
    now: usize,
    edit: Edit,
    done: bool,
}

#[derive(Debug)]
struct Planned {
    path: PathBuf,
    rel: String,
    was: Digest,
    places: Vec<Place>,
    /// Where replaces put something in, in their order: these, and those of the searches before.
    put: Vec<Range<usize>>,
}

/// Where a place is now, by the name it was found by.
pub type Moved = Vec<(String, usize)>;

/// What a search found to replace, and how far that is.
#[derive(Default, Debug)]
pub struct Plan {
    /// Where the folder really is.
    pub root: PathBuf,
    files: Vec<Planned>,
}

impl Plan {
    /// Of a search in the folder that really is at `root`.
    pub fn new(root: PathBuf) -> Self {
        Self { root, files: Vec::new() }
    }

    /// `put_in`: what the plan before this has, for the same search made again ([`keep_put_in`]).
    pub fn add(&mut self, found: &[Found], put_in: &PutIn) {
        // (they are looked up by their paths)
        let last = self.files.last().map(|file| &file.rel);
        assert!(last.into_iter().chain(found.iter().map(|file| &file.rel)).is_sorted_by(|a, b| a < b), "a search tells the files in their order, each once");
        self.files.extend(found.iter().filter(|file| file.stays.is_none()).map(|file| {
            let place = |hit: &crate::Hit| Some(Place { line: hit.line, column: hit.column, now: hit.column, edit: hit.edit.clone()?, done: false });
            let put = put_in.get(&file.rel).filter(|(was, _)| *was == file.digest).map(|(_, put)| put.clone()).unwrap_or_default();
            Planned { path: file.path.clone(), rel: file.rel.clone(), was: file.digest, places: file.hits.iter().filter_map(place).collect(), put }
        }));
    }

    /// What is left to do, by file. A place's name is `src/a.rs:12:5`, a whole file's `/src/a.rs`. `out`: the
    /// places and files that are left out; `only`: the one place or file to do.
    pub fn jobs(&self, out: &HashSet<String>, only: Option<&str>) -> Vec<Job> {
        let job = |file: &Planned| {
            let all_out = out.contains(&format!("/{}", file.rel));
            let wanted = |place: &&Place| {
                let name = format!("{}:{}:{}", file.rel, place.line, place.column);
                !place.done && only.is_none_or(|only| only == name || only.strip_prefix('/') == Some(&file.rel)) && (only == Some(&name) || !(all_out || out.contains(&name)))
            };
            let edits: Vec<Edit> = file.places.iter().filter(wanted).map(|place| place.edit.clone()).collect();
            (!edits.is_empty()).then(|| Job { path: file.path.clone(), rel: file.rel.clone(), was: file.was, edits, typed: false })
        };
        self.files.iter().filter_map(job).collect()
    }

    /// `job` was done, and `back` undoes it. The places that are in another column now.
    pub fn did(&mut self, job: &Job, back: &Job) -> Moved {
        let at = self.files.binary_search_by(|file| file.rel.cmp(&job.rel));
        let Some(file) = at.ok().map(|at| &mut self.files[at]).filter(|file| file.was == job.was) else { return Vec::new() };
        file.was = back.was;
        let (mut before, mut by) = (job.edits.iter().peekable(), 0);
        for put in &mut file.put {
            while let Some(edit) = before.next_if(|edit| edit.at < put.start) {
                by += edit.grows();
            }
            *put = put.start.saturating_add_signed(by)..put.end.saturating_add_signed(by);
        }
        file.put.extend(back.edits.iter().map(|edit| edit.at..edit.end()));
        file.put.sort_by_key(|put| put.start);
        let mut moved = Vec::new();
        let mut edits = job.edits.iter().peekable();
        // by how much what follows is moved: in the file, and in its line
        let (mut bytes, mut line, mut columns) = (0, 0, 0);
        for place in &mut file.places {
            if place.line != line {
                (line, columns) = (place.line, 0);
            }
            if columns != 0 {
                place.now = place.now.saturating_add_signed(columns);
                moved.push((format!("{}:{}:{}", file.rel, place.line, place.column), place.now));
            }
            if edits.next_if(|edit| edit.at == place.edit.at).is_some() {
                place.done = true;
                bytes += place.edit.grows();
                columns += place.edit.new.chars().count() as isize - place.edit.old.chars().count() as isize;
                place.edit.at = place.edit.at.saturating_add_signed(bytes - place.edit.grows());
            } else {
                place.edit.at = place.edit.at.saturating_add_signed(bytes);
            }
        }
        debug_assert!(edits.next().is_none(), "what was done was planned");
        moved
    }

    /// Where in each file something was put in, and the text that is of.
    pub fn put_in(&self) -> PutIn {
        self.files.iter().filter(|file| !file.put.is_empty()).map(|file| (file.rel.clone(), (file.was, file.put.clone()))).collect()
    }
}

pub type PutIn = HashMap<String, (Digest, Vec<Range<usize>>)>;

/// What a replace just put in is not replaced again when the search for the same runs again by itself:
/// `foo` is in the `foobar` that took its place.
pub fn keep_put_in(found: &mut [Found], put_in: &PutIn) {
    for file in found {
        let Some((_, put)) = put_in.get(&file.rel).filter(|(was, _)| *was == file.digest) else { continue };
        for hit in &mut file.hits {
            if hit.edit.as_ref().is_some_and(|edit| put.iter().any(|put| edit.at < put.end && put.start < edit.end())) {
                (hit.with, hit.edit) = (None, None);
            }
        }
    }
}

/// Why a file that is not as it was is left alone.
pub const CHANGED: &str = "it changed meanwhile";
pub(crate) const TOO_LARGE: &str = "it would be over 20 MB";

/// A file that may be replaced in, whoever writes to it then.
#[cfg(unix)]
pub struct Target {
    file: File,
    before: Stat,
    /// Its folder: from here by that, and nobody can put another in its place.
    dir: File,
    name: OsString,
}

/// The one gate: whether the file at `path`, which is where the search found it, may be replaced in. It is
/// the user's own and has no other name; no link leads to it. Else why not.
#[cfg(unix)]
pub fn gate(root: &Path, guard: &Guard, path: &Path) -> Result<Target, &'static str> {
    if guard.hides(path) {
        return Err("it may hold credentials");
    }
    let gone = "it is not there any more";
    let file = guard.open(root, path, FILE_MAX).ok_or(gone)?;
    let before = rustix::fs::fstat(&file).map_err(|_| gone)?;
    if before.st_nlink != 1 {
        return Err("it has another name too, by a hard link");
    }
    if before.st_uid != rustix::process::geteuid().as_raw() {
        return Err("it is another user's");
    }
    let (Some(parent), Some(name)) = (path.parent(), path.file_name()) else { return Err(gone) };
    let dir = open_as_it_is(parent).ok_or(gone)?;
    if !rustix::fs::statat(&dir, name, AtFlags::SYMLINK_NOFOLLOW).is_ok_and(|now| (now.st_dev, now.st_ino) == (before.st_dev, before.st_ino)) {
        return Err(CHANGED);
    }
    if rustix::fs::accessat(&dir, name, rustix::fs::Access::WRITE_OK, AtFlags::empty()).is_err() {
        return Err("it is read-only");
    }
    Ok(Target { file, before, dir, name: name.to_owned() })
}

#[cfg(unix)]
impl Target {
    fn text(&mut self) -> std::io::Result<Vec<u8>> {
        let mut text = Vec::new();
        self.file.read_to_end(&mut text)?;
        Ok(text)
    }

    /// Whether the disk has the text `was` is of.
    pub fn has(mut self, was: &Digest) -> bool {
        self.text().is_ok_and(|text| digest(&text) == *was)
    }
}

/// The new file, written beside the one it is for.
#[cfg(unix)]
pub struct Staged {
    dir: File,
    /// Where that is to be still.
    folder: PathBuf,
    name: OsString,
    beside: String,
    /// The file that was searched, and ours.
    searched: Stat,
    ours: Stat,
    written: bool,
    was: Digest,
    back: Job,
}

/// Which of the two files that are ours to delete.
#[cfg(unix)]
#[derive(Clone, Copy)]
enum Which {
    Searched,
    Ours,
}

/// What lies beside was just looked at, and is one of the two. (It is deleted by its name: nobody writes to a
/// hidden file of that name between the look and that.)
#[cfg(unix)]
struct Seen;

/// Where [`Staged::commit`] is: another program may do anything there.
#[cfg(unix)]
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Step {
    Staged,
    Looked,
    Swapped,
    Checked,
    PutBack,
}

/// Writes what `job` makes of a file beside it, with its mode, its group and its attributes.
#[cfg(unix)]
pub fn stage(mut target: Target, job: &Job) -> Result<Staged, String> {
    let at = |error: rustix::io::Errno| std::io::Error::from(error).to_string();
    let text = target.text().map_err(|error| error.to_string())?;
    let (text, back) = job.run(&text)?;
    let Target { file, before, dir, name } = target;
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let beside = format!("{BESIDE}{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed));
    let made = rustix::fs::openat(&dir, &beside, OFlags::WRONLY | OFlags::CREATE | OFlags::EXCL | OFlags::NOFOLLOW | OFlags::CLOEXEC, Mode::from_raw_mode(0o600)).map_err(at)?;
    let mut made = File::from(made);
    let ours = rustix::fs::fstat(&made).map_err(at)?;
    let folder = job.path.parent().unwrap_or(Path::new("")).to_owned();
    let mut staged = Staged { dir, folder, name, beside, searched: before, ours, written: false, was: job.was, back };
    like(&file, &before, &made).and_then(|()| made.write_all(&text)).map_err(|error| error.to_string())?;
    rustix::fs::fsync(&made).map_err(at)?;
    staged.written = true;
    Ok(staged)
}

#[cfg(unix)]
impl Staged {
    /// Puts the new file in the place of the old one, and gives what undoes it. The two are swapped, so
    /// that nothing is gone before it was looked at: if what comes out is not the very file that was
    /// searched, it goes back, and the error says so.
    pub fn commit(self) -> Result<Job, String> {
        self.commit_by(&mut |_| ())
    }

    fn commit_by(self, at: &mut dyn FnMut(Step)) -> Result<Job, String> {
        use rustix::io::Errno;
        at(Step::Staged);
        if !is_folder_at(&self.dir, &self.folder) || self.lies(self.beside.as_ref(), Which::Ours).is_none() {
            return Err(self.kept());
        }
        at(Step::Looked);
        self.swap().map_err(|error| match error {
            Errno::NOENT => self.kept(),
            Errno::NOTSUP | Errno::INVAL => "its disk cannot swap two files".into(),
            error => std::io::Error::from(error).to_string(),
        })?;
        at(Step::Swapped);
        let searched = self.lies(self.beside.as_ref(), Which::Searched);
        if self.lies(&self.name, Which::Ours).is_none() {
            return Err(self.kept()); // somebody saved it since, or it was not ours that went in
        }
        let there = is_folder_at(&self.dir, &self.folder);
        at(Step::Checked);
        if there && searched.is_some_and(|seen| self.discard(seen)) || !self.is_beside() {
            return Ok(self.back.clone());
        }
        if self.swap().is_ok() {
            at(Step::PutBack);
            if self.lies(self.beside.as_ref(), Which::Ours).is_none() {
                // somebody saved it again meanwhile: the newest is the file, and the one before is kept
                self.swap().ok();
            }
        }
        Err(self.kept())
    }

    /// Why it was not replaced, and where another text of the file is now. (Ours goes when this is dropped.)
    fn kept(&self) -> String {
        if !self.is_beside() || self.lies(self.beside.as_ref(), Which::Ours).is_some() {
            return CHANGED.into();
        }
        format!("{CHANGED}; another text of it is in {}", Path::new(&self.back.rel).with_file_name(&self.beside).display())
    }

    fn is_beside(&self) -> bool {
        rustix::fs::statat(&self.dir, &self.beside, AtFlags::SYMLINK_NOFOLLOW).is_ok()
    }

    fn swap(&self) -> rustix::io::Result<()> {
        rustix::fs::renameat_with(&self.dir, &self.beside, &self.dir, &self.name, RenameFlags::EXCHANGE)
    }

    /// Whether the file `name` is the one that was searched, as it was then (the swap itself is a change of
    /// its times), or ours, with our text.
    fn lies(&self, name: &OsStr, which: Which) -> Option<Seen> {
        let file = rustix::fs::openat(&self.dir, name, OFlags::RDONLY | OFlags::NOFOLLOW | OFlags::NONBLOCK | OFlags::CLOEXEC, Mode::empty()).ok()?;
        let now = rustix::fs::fstat(&file).ok()?;
        let has = |was: &Digest| {
            let mut text = Vec::new();
            File::from(file).take(FILE_MAX + 1).read_to_end(&mut text).is_ok() && digest(&text) == *was
        };
        let id = |one: &Stat| (one.st_dev, one.st_ino);
        let about = |one: &Stat| (id(one), one.st_mode, one.st_uid, one.st_gid, one.st_nlink);
        let is_it = match which {
            Which::Searched => about(&now) == about(&self.searched) && has(&self.was),
            Which::Ours => id(&now) == id(&self.ours) && (!self.written || has(&self.back.was)),
        };
        is_it.then_some(Seen)
    }

    /// Nothing else here deletes, and this only the text that was searched, or ours.
    fn discard(&self, _: Seen) -> bool {
        rustix::fs::unlinkat(&self.dir, &self.beside, AtFlags::empty()).is_ok()
    }
}

#[cfg(unix)]
impl Drop for Staged {
    fn drop(&mut self) {
        if let Some(seen) = self.lies(self.beside.as_ref(), Which::Ours) {
            self.discard(seen);
        }
    }
}

/// Gives `made` what `file` has besides its text.
#[cfg(unix)]
fn like(file: &File, about: &Stat, made: &File) -> std::io::Result<()> {
    #[cfg(target_os = "macos")]
    {
        use std::os::fd::AsRawFd as _;
        // SAFETY: both files are open throughout, and it takes no state.
        if unsafe { libc::fcopyfile(file.as_raw_fd(), made.as_raw_fd(), std::ptr::null_mut(), libc::COPYFILE_ACL | libc::COPYFILE_XATTR) } < 0 {
            return Err(std::io::Error::last_os_error());
        }
    }
    #[cfg(not(target_os = "macos"))]
    let _ = file;
    // (a group the user is not in cannot be given)
    let _ = rustix::fs::fchown(made, None, Some(rustix::fs::Gid::from_raw(about.st_gid)));
    Ok(rustix::fs::fchmod(made, Mode::from_raw_mode(about.st_mode))?)
}

/// Where there is no way to swap two files and look at what came out, no file is replaced.
#[cfg(not(unix))]
mod nowhere {
    use std::{convert::Infallible, path::Path};

    use super::{Digest, Job};
    use crate::guard::Guard;

    pub struct Target(Infallible);
    pub struct Staged(Infallible);

    pub fn gate(_: &Path, _: &Guard, _: &Path) -> Result<Target, &'static str> {
        Err("files cannot be replaced on this system")
    }

    impl Target {
        pub fn has(self, _: &Digest) -> bool {
            match self.0 {}
        }
    }

    pub fn stage(target: Target, _: &Job) -> Result<Staged, String> {
        match target.0 {}
    }

    impl Staged {
        pub fn commit(self) -> Result<Job, String> {
            match self.0 {}
        }
    }
}
#[cfg(not(unix))]
pub use nowhere::{Staged, Target, gate, stage};

#[cfg(all(test, unix))] // (each searches files and replaces in them, which is refused elsewhere)
mod tests {
    use std::{collections::BTreeMap, fs, os::unix::fs::PermissionsExt as _};

    use grep_matcher::{Captures as _, Matcher as _};
    use proptest::{prelude::*, sample::select};

    use super::*;
    use crate::time_budget::ran;
    use crate::{
        Query,
        files::tests::project,
        search::{Done, matcher, search},
    };

    fn query(text: &str, with: &str) -> Query {
        Query { text: text.into(), replace: Some(with.into()), ..Default::default() }
    }

    fn regex(text: &str, with: &str) -> Query {
        Query { regex: true, ..query(text, with) }
    }

    fn found(root: &Path, guard: &Guard, query: &Query) -> (Vec<Found>, Done) {
        let mut all = Vec::new();
        let done = search(&Query { root: root.into(), ..query.clone() }, guard, &|| false, &mut |some| all.extend(some)).unwrap();
        (all, done)
    }

    /// Does `job` to the file on disk.
    fn rewrite(root: &Path, guard: &Guard, job: &Job) -> Result<Job, String> {
        stage(gate(root, guard, &job.path)?, job)?.commit()
    }

    fn plan(root: &Path, found: &[Found]) -> Plan {
        let mut plan = Plan::new(root.into());
        plan.add(found, &PutIn::new());
        plan
    }

    /// Every file there is, and its bytes.
    fn on_disk(root: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
        let mut all = BTreeMap::new();
        for entry in fs::read_dir(root).unwrap().map(|entry| entry.unwrap()) {
            match entry.file_type().unwrap() {
                kind if kind.is_dir() => all.extend(on_disk(&entry.path())),
                kind if kind.is_file() => drop(all.insert(entry.path(), fs::read(entry.path()).unwrap())),
                _ => {}
            }
        }
        all
    }

    /// Replaces all but `out`. What undoes it.
    fn replace(plan: &mut Plan, guard: &Guard, out: &HashSet<String>, only: Option<&str>) -> (Vec<Job>, Moved) {
        let root = plan.root.clone();
        replace_by(plan, out, only, &mut |job| rewrite(&root, guard, job).unwrap())
    }

    /// `does` a job, and gives what undoes it.
    fn replace_by(plan: &mut Plan, out: &HashSet<String>, only: Option<&str>, does: &mut dyn FnMut(&Job) -> Job) -> (Vec<Job>, Moved) {
        let (mut undo, mut moved) = (Vec::new(), Vec::new());
        for job in plan.jobs(out, only) {
            let back = does(&job);
            moved.extend(plan.did(&job, &back));
            undo.push(back);
        }
        (undo, moved)
    }

    /// The same by the matcher's own way, line by line. (It would also put something in for a match of nothing.)
    fn by_line(text: &str, query: &Query) -> String {
        let matcher = matcher(query).unwrap();
        let with = query.replace.as_ref().unwrap();
        let (bom, text) = text.strip_prefix('\u{feff}').map_or(("", text), |rest| ("\u{feff}", rest));
        let mut out = bom.as_bytes().to_vec();
        for line in text.split_inclusive('\n') {
            let own = line.strip_suffix("\r\n").or_else(|| line.strip_suffix('\n')).unwrap_or(line);
            let own = own.strip_suffix('\r').filter(|_| !line.ends_with("\r\n")).unwrap_or(own);
            let mut groups = matcher.new_captures().unwrap();
            let put = |groups: &grep_regex::RegexCaptures, out: &mut Vec<u8>| {
                if query.regex {
                    groups.interpolate(|name| matcher.capture_index(name), own.as_bytes(), with.as_bytes(), out);
                } else {
                    out.extend_from_slice(with.as_bytes());
                }
                true
            };
            matcher.replace_with_captures(own.as_bytes(), &mut groups, &mut out, put).unwrap();
            out.extend_from_slice(&line.as_bytes()[own.len()..]);
        }
        String::from_utf8(out).unwrap()
    }

    fn text() -> impl Strategy<Value = String> {
        let part = select(vec!["foo", "Foo", "o", "bar", "é", "foofoo", " ", "\t", "\n", "\n", "\r\n", "\r", "$1", "."]);
        (any::<bool>(), prop::collection::vec(part, 0..24)).prop_map(|(bom, parts)| format!("{}{}", if bom { "\u{feff}" } else { "" }, parts.concat()))
    }

    fn asked() -> impl Strategy<Value = Query> {
        let words = select(vec![
            ("foo", false),
            ("$1", false),
            (".", false),
            ("é", false),
            ("(f)(o+)", true),
            ("(?P<a>foo)|bar", true),
            ("^.", true),
            ("o+$", true),
            (r"\bfoo\b", true),
            ("[^ ]+", true),
            ("(o)(é)?", true),
        ]);
        let with = select(vec!["", "foo", "foofoo", "$1", "${a}x", "$0$0", "é$$", "$2$1", "$9-"]);
        (words, with, any::<bool>(), any::<bool>()).prop_map(|((text, regex), with, case, word)| Query { regex, case, word, ..query(text, with) })
    }

    proptest! {
        #![proptest_config(ProptestConfig { cases: 400, failure_persistence: None, ..ProptestConfig::default() })]

        #[test]
        fn what_is_shown_is_done_what_is_left_out_stays_and_undo_gives_the_same_bytes(texts in prop::collection::vec(text(), 1..4), query in asked(), chosen in any::<u64>()) {
            let names: Vec<String> = (0..texts.len()).map(|i| format!("d/{i}.txt")).collect();
            let made: Vec<(&str, &str)> = names.iter().map(String::as_str).zip(texts.iter().map(String::as_str)).collect();
            let (_dir, root, guard) = project(&made);
            let before = on_disk(&root);
            // (what is written is what `Job::run` makes, whatever that is: the tests below have it on disk)
            let mut files = before.clone();
            let run = |files: &mut BTreeMap<PathBuf, Vec<u8>>, job: &Job| {
                let (text, back) = job.run(&files[&job.path]).unwrap();
                files.insert(job.path.clone(), text);
                back
            };
            let (all, _) = found(&root, &guard, &query);

            // a replace finds what a search does
            let (plain, _) = found(&root, &guard, &Query { replace: None, ..query.clone() });
            let places = |found: &[Found]| found.iter().flat_map(|file| file.hits.iter().map(|hit| (file.rel.clone(), hit.line, hit.column, hit.text[hit.at[0]..hit.at[1]].to_owned()))).collect::<Vec<_>>();
            prop_assert_eq!(places(&all), places(&plain));

            // what a row says is what the file gets
            for file in &all {
                let text = &before[&file.path];
                for hit in &file.hits {
                    let old = &hit.text[hit.at[0]..hit.at[1]];
                    let clean = |text: &str| text.replace(|c: char| c.is_ascii_control(), " ");
                    match &hit.edit {
                        Some(edit) => {
                            prop_assert_eq!(&text[edit.at..edit.end()], edit.old.as_bytes());
                            prop_assert_eq!((old, hit.with.clone()), (&*clean(&edit.old), Some(clean(&edit.new))));
                        }
                        None => prop_assert!(hit.with.is_none()),
                    }
                }
            }

            // in one go
            let mut one = plan(&root, &all);
            let (undo, _) = replace_by(&mut one, &HashSet::new(), None, &mut |job| run(&mut files, job));
            let after = files.clone();
            for (name, text) in names.iter().zip(&texts) {
                prop_assert_eq!(String::from_utf8(after[&root.join(name)].clone()).unwrap(), by_line(text, &query));
            }
            prop_assert!(one.jobs(&HashSet::new(), None).is_empty(), "it is all done");
            for back in &undo {
                run(&mut files, back);
            }
            prop_assert_eq!(&files, &before);

            // in two: some are left out, and stay as they are until they are done too
            let name = |file: &Found, hit: &crate::Hit| format!("{}:{}:{}", file.rel, hit.line, hit.column);
            let edits: Vec<(String, String, &Edit)> = all.iter().flat_map(|file| file.hits.iter().filter_map(move |hit| Some((file.rel.clone(), name(file, hit), hit.edit.as_ref()?)))).collect();
            let out: HashSet<String> = edits.iter().enumerate().filter(|(i, _)| chosen >> (i % 64) & 1 == 1).map(|(_, (_, name, _))| name.clone()).collect();
            let mut two = plan(&root, &all);
            let (first, moved) = replace_by(&mut two, &out, None, &mut |job| run(&mut files, job));
            let half = files.clone();
            let moved: HashMap<_, _> = moved.into_iter().collect();
            for (rel, name, edit) in edits.iter().filter(|(_, name, _)| out.contains(name)) {
                let mut at = name.rsplitn(3, ':');
                let (column, line): (usize, usize) = (at.next().unwrap().parse().unwrap(), at.next().unwrap().parse().unwrap());
                let column = moved.get(name).copied().unwrap_or(column);
                let text = String::from_utf8(half[&root.join(rel)].clone()).unwrap();
                let line = text.trim_start_matches('\u{feff}').split('\n').nth(line - 1).unwrap();
                let there: String = line.chars().skip(column - 1).collect();
                prop_assert!(there.starts_with(&edit.old), "{} is at {} of {:?}", name, column, line);
            }
            let (second, _) = replace_by(&mut two, &HashSet::new(), None, &mut |job| run(&mut files, job));
            prop_assert_eq!(&files, &after);
            for back in second.iter().chain(&first) {
                run(&mut files, back);
            }
            prop_assert_eq!(&files, &before);
        }
    }

    #[test]
    fn one_place_is_done_by_its_name_and_not_offered_again() {
        let (_dir, root, guard) = project(&[("a.txt", "foo foo\nfoo\n"), ("b.txt", "foo\n")]);
        let (all, _) = found(&root, &guard, &query("foo", "foobar"));
        let mut plan = plan(&root, &all);
        let out = HashSet::from(["a.txt:1:5".to_owned()]);
        let (_, moved) = replace(&mut plan, &guard, &out, Some("a.txt:1:1"));
        assert_eq!(moved, [("a.txt:1:5".to_owned(), 8)]);
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "foobar foo\nfoo\n");
        // the search that runs again by itself does not offer what was put in
        let (mut again, _) = found(&root, &guard, &query("foo", "foobar"));
        keep_put_in(&mut again, &plan.put_in());
        let offered: Vec<_> = again.iter().flat_map(|file| file.hits.iter().map(move |hit| (&*file.rel, hit.line, hit.column, hit.edit.is_some()))).collect();
        assert_eq!(offered, [("a.txt", 1, 1, false), ("a.txt", 1, 8, true), ("a.txt", 2, 1, true), ("b.txt", 1, 1, true)]);
        // nor does the one after another replace in the same file
        let mut next = Plan::new(root.clone());
        next.add(&again, &plan.put_in());
        assert_eq!(next.put_in(), plan.put_in());
        replace(&mut next, &guard, &HashSet::new(), Some("a.txt:1:8"));
        let (mut third, _) = found(&root, &guard, &query("foo", "foobar"));
        keep_put_in(&mut third, &next.put_in());
        assert_eq!(third[0].hits.iter().map(|hit| hit.edit.is_some()).collect::<Vec<_>>(), [false, false, true]);
    }

    #[test]
    fn a_file_is_done_but_for_what_is_left_out() {
        let (_dir, root, guard) = project(&[("a.txt", "foo foo\nfoo\n"), ("b.txt", "foo\n")]);
        let (all, _) = found(&root, &guard, &query("foo", "foobar"));
        let mut plan = plan(&root, &all);
        let out = HashSet::from(["a.txt:1:5".to_owned()]);
        replace(&mut plan, &guard, &out, Some("a.txt:1:1"));
        replace(&mut plan, &guard, &out, Some("/a.txt"));
        assert_eq!((fs::read_to_string(root.join("a.txt")).unwrap(), fs::read_to_string(root.join("b.txt")).unwrap()), ("foobar foo\nfoobar\n".into(), "foo\n".into()));
        // a file that is left out is so whatever of it was found
        let whole = HashSet::from(["/a.txt".to_owned()]);
        assert_eq!(plan.jobs(&whole, None).iter().map(|job| &*job.rel).collect::<Vec<_>>(), ["b.txt"]);
        // one that was left out is done when it is asked for by itself
        replace(&mut plan, &guard, &out, Some("a.txt:1:5"));
        assert_eq!(fs::read_to_string(root.join("a.txt")).unwrap(), "foobar foobar\nfoobar\n");
    }

    #[test]
    fn a_pattern_that_may_not_be_meant_is_told() {
        let (_dir, root, guard) = project(&[("a.txt", "foo\n")]);
        let said = |query: Query| found(&root, &guard, &query).1.note;
        assert!(said(regex("x*", "y")).contains("nothing at all"));
        assert!(said(regex("(o)", "$1$2")).contains("no group “2”: nothing is put in for it."));
        assert!(said(regex("(o)", "$1a")).contains("no group “1a”: nothing is put in for it. For group 1 write ${1}."));
        for fine in [regex("(?P<n>o)", "${n}$1$0$$"), query("$2", "$2"), Query { replace: None, ..regex("x*", "") }] {
            assert_eq!(said(fine), "");
        }
    }

    #[test]
    fn what_cannot_be_written_as_it_was_read_is_found_and_stays() {
        let (_dir, root, guard) = project(&[("a.txt", "foo"), (".env", "foo"), (".git/x", "foo")]);
        fs::write(root.join("latin.txt"), b"foo \xe9\n").unwrap();
        fs::write(root.join("wide.txt"), [&[0xff, 0xfe][..], &"foo\n".encode_utf16().flat_map(u16::to_le_bytes).collect::<Vec<_>>()].concat()).unwrap();
        fs::write(root.join("binary"), [&b"foo\n"[..], &vec![b'x'; 200_000], b"\0"].concat()).unwrap();
        fs::write(root.join("large.txt"), [&b"foo\n"[..], &vec![b'x'; FILE_MAX as usize - 5], b"\n"].concat()).unwrap();
        fs::write(root.join("larger.txt"), [&b"foo\n"[..], &vec![b'x'; FILE_MAX as usize], b"\n"].concat()).unwrap();
        fs::write(root.join("two"), "foo").unwrap();
        fs::hard_link(root.join("two"), root.join("names")).unwrap();
        fs::write(root.join("read"), "foo").unwrap();
        fs::set_permissions(root.join("read"), fs::Permissions::from_mode(0o444)).unwrap();
        let (all, _) = found(&root, &guard, &query("foo", "food"));
        let stays: Vec<_> = all.iter().map(|file| (&*file.rel, file.stays, file.hits[0].edit.is_some(), file.hits[0].with.is_some())).collect();
        assert_eq!(
            stays,
            [
                ("a.txt", None, true, true),
                ("large.txt", Some(TOO_LARGE), false, false),
                ("latin.txt", Some("not UTF-8"), false, false),
                ("names", Some("it has another name too, by a hard link"), false, false),
                ("read", Some("it is read-only"), false, false),
                ("two", Some("it has another name too, by a hard link"), false, false),
                ("wide.txt", Some("not UTF-8"), false, false)
            ]
        );
        assert_eq!(plan(&root, &all).jobs(&HashSet::new(), None).len(), 1);
    }

    #[test]
    fn what_is_too_much_to_keep_is_not_replaced() {
        let third = "x".repeat(UNDO_MAX / 4);
        let (_dir, root, guard) = project(&[("a", &third), ("b", &third), ("c", "xx"), ("d", &third), ("e", &third), ("f", &third)]);
        let (all, _) = found(&root, &guard, &regex("x+", "y"));
        let stays: Vec<_> = all.iter().map(|file| (&*file.rel, file.stays.is_some())).collect();
        assert_eq!(stays, [("a", false), ("b", false), ("c", false), ("d", false), ("e", true), ("f", true)]);
    }

    /// The window's thread does this at the end: ten times the files are to take some ten times as long, not
    /// a hundred.
    #[test]
    fn what_was_done_is_found_at_once_among_many_files() {
        let took = |count: usize| {
            let edit = Edit { at: 0, old: "foo".into(), new: "bar".into() };
            let hit = crate::Hit { line: 1, column: 1, text: "foo".into(), at: [0, 3], with: None, edit: Some(edit) };
            let file = |n| Found { path: PathBuf::new(), rel: format!("some/folder/of/the/project/{n:06}.rs"), hits: vec![hit.clone()], stays: None, digest: digest(b"foo") };
            let found: Vec<Found> = (0..count).map(file).collect();
            let mut plan = plan(Path::new(""), &found);
            let done: Vec<(Job, Job)> = plan.jobs(&HashSet::new(), None).into_iter().map(|job| (job.clone(), job.run(b"foo").unwrap().1)).collect();
            let since = ran();
            assert!(done.iter().all(|(job, back)| plan.did(job, back).is_empty()));
            let took = ran() - since;
            assert!(plan.jobs(&HashSet::new(), None).is_empty());
            took
        };
        // and a second replace in one file, which has as many places of the first
        let again = |count: usize| {
            let text = "xy".repeat(count);
            let found = |old: &str, from: usize, text: &str| {
                let edit = |n| Edit { at: from + n * (text.len() / count), old: old.into(), new: "".into() };
                let hits = (0..count).map(|n| crate::Hit { line: 1 + n as u64, column: 1, text: old.into(), at: [0, 1], with: None, edit: Some(edit(n)) }).collect();
                [Found { path: PathBuf::new(), rel: "a".into(), hits, stays: None, digest: digest(text.as_bytes()) }]
            };
            let done = |plan: &mut Plan, text: &str| {
                let job = plan.jobs(&HashSet::new(), None).remove(0);
                let (text, back) = job.run(text.as_bytes()).unwrap();
                let since = ran();
                plan.did(&job, &back);
                (String::from_utf8(text).unwrap(), ran() - since)
            };
            let mut first = plan(Path::new(""), &found("y", 1, &text));
            let (text, _) = done(&mut first, &text);
            let mut second = Plan::new(PathBuf::new());
            second.add(&found("x", 0, &text), &first.put_in());
            let (text, took) = done(&mut second, &text);
            assert_eq!((&*text, second.put_in()["a"].1.iter().all(|put| *put == (0..0))), ("", true));
            took
        };
        for took in [&took as &dyn Fn(usize) -> _, &again] {
            let least = |count| (0..3).map(|_| took(count)).min().unwrap();
            let (few, many) = (least(1_000), least(10_000));
            assert!(many < few * 50, "{few:?}, then {many:?}");
        }
    }

    /// What is unsaved is looked in, and is what its edits are of.
    #[test]
    fn the_text_of_a_file_that_is_open_counts() {
        let (_dir, root, guard) = project(&[("a.txt", "foo\n"), ("b.txt", "foo\n"), ("empty", ""), ("none", "")]);
        let unsaved = HashMap::from([(root.join("a.txt"), "é\n foo".to_owned()), (root.join("empty"), "foo".to_owned())]);
        for replace in [None, Some("x".to_owned())] {
            let (all, _) = found(&root, &guard, &Query { unsaved: unsaved.clone(), replace, ..query("foo", "") });
            assert_eq!(all.iter().map(|file| (file.hits[0].line, file.hits[0].column)).collect::<Vec<_>>(), [(2, 2), (1, 1), (1, 1)]);
        }
        let (all, _) = found(&root, &guard, &Query { unsaved, ..query("foo", "x") });
        let jobs = plan(&root, &all).jobs(&HashSet::new(), None);
        assert_eq!(rewrite(&root, &guard, &jobs[0]), Err(CHANGED.into()), "the disk has another text");
        assert_eq!(jobs[0].run("é\n foo".as_bytes()).unwrap().0, "é\n x".as_bytes());
    }

    #[test]
    fn a_file_keeps_what_it_has_besides_its_text() {
        let (_dir, root, guard) = project(&[("run.sh", "\u{feff}foo\r\nfoo\n"), ("one", "foo")]);
        let (file, link) = (root.join("run.sh"), root.join("link"));
        fs::set_permissions(&file, fs::Permissions::from_mode(0o751)).unwrap();
        // (attributes and access lists are kept on a Mac only)
        let xattr = |args: &[&str]| std::process::Command::new("/usr/bin/xattr").args(args).arg(&file).output().unwrap();
        assert!(!cfg!(target_os = "macos") || xattr(&["-w", "dev.deckhand.test", "kept"]).status.success());
        std::os::unix::fs::symlink(&file, &link).unwrap();
        let (all, _) = found(&root, &guard, &query("foo", ""));
        assert_eq!(all.len(), 2, "not by the link");
        let (undo, _) = replace(&mut plan(&root, &all), &guard, &HashSet::new(), None);
        let kept = |text: &str| {
            assert_eq!(fs::read_to_string(&link).unwrap(), text);
            assert!(fs::symlink_metadata(&link).unwrap().is_symlink());
            assert_eq!(fs::metadata(&file).unwrap().permissions().mode() & 0o7777, 0o751);
            assert!(!cfg!(target_os = "macos") || xattr(&["-p", "dev.deckhand.test"]).stdout == b"kept\n");
            assert_eq!(fs::read_dir(&root).unwrap().count(), 3, "nothing is left beside it");
        };
        kept("\u{feff}\r\n\n");
        assert_eq!(fs::read(root.join("one")).unwrap(), b"");
        for back in &undo {
            rewrite(&root, &guard, back).unwrap();
        }
        kept("\u{feff}foo\r\nfoo\n");
        assert_eq!(fs::read(root.join("one")).unwrap(), b"foo", "out of nothing, too");
    }

    /// Each of these is done between the search and the replace.
    #[test]
    fn what_is_not_as_it_was_found_is_left_alone() {
        type Change = fn(&Path, &Path);
        let meanwhile: [(&str, Change); 10] = [
            ("it changed", |file, _| fs::write(file, "a foo\n").unwrap()),
            ("it changed, and is as long", |file, _| fs::write(file, "foo?").unwrap()),
            ("it is gone", |file, _| fs::remove_file(file).unwrap()),
            ("it is read-only", |file, _| fs::set_permissions(file, fs::Permissions::from_mode(0o444)).unwrap()),
            ("it is a link", |file, out| {
                fs::remove_file(file).unwrap();
                std::os::unix::fs::symlink(out.join("a.txt"), file).unwrap();
            }),
            ("its folder is a link that leads out", |file, out| {
                fs::remove_dir_all(file.parent().unwrap()).unwrap();
                std::os::unix::fs::symlink(out, file.parent().unwrap()).unwrap();
            }),
            ("its folder is a link to another of the project, with the same text", |file, _| {
                let folder = file.parent().unwrap();
                fs::rename(folder, folder.with_file_name("aside")).unwrap();
                fs::create_dir(folder.with_file_name("by")).unwrap();
                fs::write(folder.with_file_name("by").join("a.txt"), "foo\n").unwrap();
                std::os::unix::fs::symlink(folder.with_file_name("by"), folder).unwrap();
            }),
            ("it has another name", |file, out| fs::hard_link(file, out.join("b.txt")).unwrap()),
            ("it is a folder", |file, _| {
                fs::remove_file(file).unwrap();
                fs::create_dir(file).unwrap();
            }),
            ("its folder takes no other file", |file, _| fs::set_permissions(file.parent().unwrap(), fs::Permissions::from_mode(0o555)).unwrap()),
        ];
        for (what, change) in meanwhile {
            let (_dir, root, guard) = project(&[("in/a.txt", "foo\n"), ("in/b.txt", "foo\n")]);
            let (_other, out, _) = project(&[("a.txt", "foo\n")]);
            let (all, _) = found(&root, &guard, &query("foo", "bar"));
            let jobs = plan(&root, &all).jobs(&HashSet::new(), None);
            change(&root.join("in/a.txt"), &out);
            let before = (on_disk(&root), on_disk(&out));
            assert!(rewrite(&root, &guard, &jobs[0]).is_err(), "{what}");
            assert_eq!((on_disk(&root), on_disk(&out)), before, "{what}");
            fs::set_permissions(root.join("in"), fs::Permissions::from_mode(0o755)).unwrap();
        }
        // what may hold a secret, whoever planned it
        let (_dir, root, guard) = project(&[(".env", "foo"), (".git/config", "foo"), (".deckhand-replace-1-2", "foo")]);
        assert_eq!(found(&root, &guard, &query("foo", "bar")).0, []);
        for rel in [".env", ".git/config", ".deckhand-replace-1-2"] {
            let job = Job { path: root.join(rel), rel: rel.into(), was: digest(b"foo"), edits: vec![Edit { at: 0, old: "foo".into(), new: "bar".into() }], typed: false };
            assert!(rewrite(&root, &guard, &job).is_err());
            assert_eq!(fs::read(root.join(rel)).unwrap(), b"foo");
        }
    }

    /// What another program does to the file; where it writes, a text no other has.
    #[derive(Clone, Copy, Debug)]
    enum Act {
        Write,
        Save,
        Delete,
        Link,
        Folder,
        /// Its folder goes elsewhere in the project, out of it, or into `.git`; another, a copy or a link
        /// to it is in its place.
        Parent,
        Out,
        Git,
        Mode,
        HardLink,
        /// The same to what lies beside.
        BesideWrite,
        BesideSave,
        BesideDelete,
    }

    const ACTS: [Act; 13] =
        [Act::Write, Act::Save, Act::Delete, Act::Link, Act::Folder, Act::Parent, Act::Out, Act::Git, Act::Mode, Act::HardLink, Act::BesideWrite, Act::BesideSave, Act::BesideDelete];
    const STEPS: [Step; 5] = [Step::Staged, Step::Looked, Step::Swapped, Step::Checked, Step::PutBack];
    const OLD: &str = "a foo\n";
    const NEW: &str = "a bar\n";

    /// The other program, and what it knows. It goes by the file's path, `p/in/a.txt`.
    struct Other {
        top: PathBuf,
        /// Where the folder is that was searched: it may have moved it.
        own: PathBuf,
        /// How it left the file.
        left: Vec<u8>,
        /// What it wrote beside after that was looked at first: it may be the file's text now.
        beside: Vec<Vec<u8>>,
        /// The texts it wrote, but for those it took away again.
        texts: Vec<String>,
        /// It changed something before the swap.
        early: bool,
        /// Everything but the file and what lies beside it, as it left it.
        rest: BTreeMap<PathBuf, Vec<u8>>,
        count: usize,
    }

    /// What is there under this name, whatever it is.
    fn state(file: &Path) -> Vec<u8> {
        match fs::symlink_metadata(file) {
            Err(_) => b"nothing".to_vec(),
            Ok(about) if about.is_dir() => b"a folder".to_vec(),
            Ok(about) if about.is_symlink() => fs::read_link(file).unwrap().into_os_string().into_encoded_bytes(),
            Ok(_) => fs::read(file).unwrap(),
        }
    }

    impl Other {
        fn lie_beside(&self) -> Vec<String> {
            let names = fs::read_dir(&self.own).unwrap().map(|entry| entry.unwrap().file_name().into_string().unwrap());
            names.filter(|name| name.starts_with(BESIDE)).collect()
        }

        fn rest(&self) -> BTreeMap<PathBuf, Vec<u8>> {
            let mut all = on_disk(&self.top);
            all.retain(|path, _| !path.starts_with(&self.own) || path.ends_with("b.txt"));
            all
        }

        fn does(&mut self, act: Act, step: Step) {
            let (file, folder) = (self.top.join("p/in/a.txt"), self.top.join("p/in"));
            self.count += 1;
            let (n, own) = (self.count, fs::canonicalize(&folder).unwrap() == self.own);
            let mine = format!("mine {n}\n");
            let has = |text: &str, all: &BTreeMap<PathBuf, Vec<u8>>| all.values().any(|one| one == text.as_bytes());
            let before = on_disk(&self.top);
            let beside = self.lie_beside().first().map_or(self.own.join("none"), |name| self.own.join(name));
            let save = |file: &Path| {
                let new = self.top.join(format!("out/new{n}"));
                fs::write(&new, &mine).unwrap();
                fs::rename(&new, file).or_else(|_| fs::remove_file(&new).and(Err(std::io::ErrorKind::IsADirectory.into())))
            };
            let clear = || if file.is_dir() && !file.is_symlink() { fs::remove_dir_all(&file) } else { fs::remove_file(&file) };
            let done = match act {
                Act::Write => fs::write(&file, &mine),
                Act::Save => save(&file),
                Act::BesideWrite | Act::BesideSave | Act::BesideDelete if !beside.exists() => Err(std::io::ErrorKind::NotFound.into()),
                Act::BesideWrite => fs::write(&beside, &mine),
                Act::BesideSave => save(&beside),
                Act::BesideDelete => fs::remove_file(&beside),
                Act::Delete => clear(),
                Act::Link => {
                    let to = self.top.join(format!("out/linked{n}"));
                    fs::write(&to, &mine).unwrap();
                    clear().ok();
                    std::os::unix::fs::symlink(&to, &file)
                }
                Act::Folder => {
                    clear().ok();
                    fs::create_dir(&file).and_then(|()| fs::write(file.join("inner"), &mine))
                }
                Act::Parent | Act::Out | Act::Git => {
                    let place = if matches!(act, Act::Parent) {
                        "p/aside"
                    } else if matches!(act, Act::Out) {
                        "out/moved"
                    } else {
                        "p/.git/moved"
                    };
                    let (aside, link) = (self.top.join(format!("{place}{n}")), folder.is_symlink());
                    fs::rename(&folder, &aside).unwrap();
                    if own && !link {
                        self.own = aside;
                    }
                    match act {
                        Act::Out => fs::create_dir(&folder).and_then(|()| fs::write(&file, OLD)),
                        Act::Git => std::os::unix::fs::symlink(&self.own, &folder),
                        _ => std::os::unix::fs::symlink(self.top.join("p/by"), &folder),
                    }
                }
                Act::Mode => fs::set_permissions(&file, fs::Permissions::from_mode(0o700)),
                Act::HardLink => fs::hard_link(&file, self.top.join(format!("out/name/{n}"))),
            };
            let after = on_disk(&self.top);
            let to_beside = matches!(act, Act::BesideWrite | Act::BesideSave | Act::BesideDelete);
            self.texts.retain(|text| !has(text, &before) || has(text, &after));
            // (what it writes beside just before that is deleted is gone: see `Seen`)
            self.texts.extend((has(&mine, &after) && !(to_beside && step == Step::Checked)).then_some(mine.clone()));
            self.early |= done.is_ok() && (own || to_beside) && matches!(step, Step::Staged | Step::Looked);
            if done.is_ok() && own && matches!(act, Act::Write | Act::Save | Act::Delete | Act::Link | Act::Folder) {
                self.left = state(&file);
            }
            if done.is_ok() && matches!(act, Act::BesideWrite | Act::BesideSave) && step != Step::Staged {
                self.beside.push(mine.into_bytes());
            }
            if done.is_ok() && self.early && matches!((act, step), (Act::BesideDelete, Step::Swapped | Step::Checked)) {
                (self.early, self.left) = (false, OLD.into()); // whatever came out, it was that
            }
            self.rest = self.rest();
        }
    }

    /// What another program does at any step of a commit, and once more at any step, to the file, its folder or
    /// what lies beside: the file is as it was shown, or as that program left it, and no text it wrote is gone. (But for one that has the file open
    /// from before the swap and writes to it after the check: nobody could tell.)
    #[test]
    fn whatever_another_program_does_meanwhile_no_text_of_its_is_lost() {
        let nobody = Guard::new(&crate::Places::default());
        let acts: Vec<Option<(Act, Step)>> = std::iter::once(None).chain(ACTS.iter().flat_map(|act| STEPS.map(|step| Some((*act, step))))).collect();
        let at = |act: &Option<(Act, Step)>| act.map(|(_, step)| STEPS.iter().position(|one| *one == step));
        let row = |first: &Option<(Act, Step)>| {
            let (mut done, mut refused, mut kept, mut same, mut reached) = (0, 0, 0, 0, Vec::new());
            // (two at different steps are the same case whichever is named first)
            let before = |second: &&Option<(Act, Step)>| second.is_none() || first.is_some() && at(first) <= at(second);
            // (what the first makes it end before the step of the second is the first by itself, which is run first)
            let mut alone: Option<Vec<Step>> = None;
            for second in acts.iter().filter(before) {
                if let (Some((_, step)), Some(steps)) = (second, &alone)
                    && !steps.contains(step)
                {
                    same += 1;
                    continue;
                }
                let case = format!("{first:?}, {second:?}");
                let dir = tempfile::tempdir().unwrap();
                let top = dir.path().canonicalize().unwrap();
                for (file, text) in [("p/.git/x", ""), ("p/in/a.txt", OLD), ("p/in/b.txt", OLD), ("p/by/a.txt", OLD), ("out/c.txt", OLD), ("out/name/0", "")] {
                    fs::create_dir_all(top.join(file).parent().unwrap()).unwrap();
                    fs::write(top.join(file), text).unwrap();
                }
                let root = top.join("p");
                let job = Job { path: root.join("in/a.txt"), rel: "in/a.txt".into(), was: digest(OLD.as_bytes()), edits: vec![Edit { at: 2, old: "foo".into(), new: "bar".into() }], typed: false };
                let mut other = Other { own: root.join("in"), top, left: OLD.into(), beside: Vec::new(), texts: Vec::new(), early: false, rest: BTreeMap::new(), count: 0 };
                other.rest = other.rest();
                let staged = stage(gate(&root, &nobody, &job.path).unwrap(), &job).unwrap();
                let from = reached.len();
                let ended = staged.commit_by(&mut |step| {
                    reached.push(step);
                    for (act, at) in [first, second].into_iter().flatten() {
                        if *at == step {
                            other.does(*act, step);
                        }
                    }
                });
                alone.get_or_insert_with(|| reached[from..].to_vec());
                let (all, now, beside) = (on_disk(&other.top), state(&other.own.join("a.txt")), other.lie_beside());
                match &ended {
                    Ok(back) => {
                        assert!(!other.early, "{case}: something was not as it was searched");
                        assert!(now == if other.left == OLD.as_bytes() { NEW.as_bytes() } else { &other.left }, "{case}: {now:?} is not what was shown, nor what was written since");
                        assert_eq!(back.run(NEW.as_bytes()).unwrap().0, OLD.as_bytes());
                        done += 1;
                    }
                    Err(_) => {
                        assert!(now == other.left || other.beside.contains(&now), "{case}: {now:?} is neither as it was nor as it was left");
                        let ours = all.iter().filter(|(path, text)| *text == NEW.as_bytes() && !path.starts_with(other.top.join("out/name"))).count();
                        assert_eq!(ours, 0, "{case}: ours is still there");
                        refused += 1;
                    }
                }
                for text in &other.texts {
                    assert!(all.values().any(|one| one == text.as_bytes()), "{case}: {text:?} is gone");
                }
                assert_eq!(other.rest(), other.rest, "{case}: another file was changed");
                for name in &beside {
                    assert!(ended.as_ref().is_err_and(|why| why.contains(name)), "{case}: {name} is not named in {ended:?}");
                    kept += 1;
                }
            }
            (done, refused, kept, same, reached)
        };
        let rows: Vec<_> = std::thread::scope(|scope| {
            let some = acts.chunks(acts.len().div_ceil(8)).map(|some| scope.spawn(|| some.iter().map(row).collect::<Vec<_>>()));
            some.collect::<Vec<_>>().into_iter().flat_map(|some| some.join().unwrap()).collect()
        });
        let (done, refused, kept, same) = rows.iter().fold((0, 0, 0, 0), |sum, row| (sum.0 + row.0, sum.1 + row.1, sum.2 + row.2, sum.3 + row.3));
        let (steps, all) = (STEPS.len(), ACTS.len() * STEPS.len());
        assert_eq!(done + refused + same, 1 + all + all * (all + ACTS.len()) / 2, "none, one, and two at each two of {steps} steps");
        assert!(done > 0 && refused > 0 && kept > 0 && STEPS.iter().all(|step| rows.iter().any(|row| row.4.contains(step))), "{done} {refused} {kept}");
        println!("{done} done, {refused} left, {same} not another case, {kept} with a text kept beside");
    }
}
