//! What changes a checkout by git: staging, unstaging, discarding, committing. Only the user does any of it.
//!
//! **One at a time for each checkout,** whichever tab asks. An act names a change as the list had it, looks whether it still is that one,
//! and refuses if it isn't. What becomes of it is told once, also if nobody waits for it any more, and then the checkout is read again. A
//! lock of git's is never taken away.
//!
//! **A discard takes away what is the user's, so it asks before.** The question's value has the very file that was there, and what git had
//! of it. What the last commit has comes back from there; what it doesn't have goes into the Trash, and nothing is ever removed.

use std::{fmt, sync::Arc, time::Duration};

use deckhand_files::secrets;
use deckhand_protocol::{
    command::{
        desk::Done,
        files::{ChangeScope, ChangedFile, GitState, SelectedChange, Staged},
    },
    error::{ErrorCode, Refusal},
    text::Line,
};

use super::{
    changes::{self, File, InCheckout, List},
    diff::{self, Side},
};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Hitch, Item, Kind, Last},
            git::{AFTER, Ask, Change, Committed, Did, End, Git, Head, Ran, Repository},
        },
        on,
    },
    launch::{self, UsersGit},
    model::place::Place,
};

const WITHIN: Duration = Duration::from_secs(30);
/// Hooks may look through all of it, or test it. (v1: `changes_commit_timeout`)
const COMMIT_WITHIN: Duration = Duration::from_secs(120);
/// How long somebody waits for a place among git's workers.
const QUEUE_WAIT: Duration = Duration::from_secs(60);

// ---- one at a time

/// Has it done, and waits for what becomes of it.
fn act<W: Work<Made = ()>>(cx: &mut Cx<'_>, of: &InCheckout, work: W) -> Outcome<Done> {
    changes::acts(cx, &of.top)?;
    let no = cx.nonce();
    cx.begin(on::work(work), Acted { top: of.top.clone(), no: no.clone() })?;
    cx.wait(on::end_of::<Done>(&no, W::AT_MOST.saturating_add(QUEUE_WAIT)), IsDone)
}
#[derive(Debug, Clone, PartialEq)]
struct Acted {
    top: Place,
    no: String,
}
impl Step for Acted {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        changes::acted(cx, &self.top);
        cx.end_of(&self.no, &came.map(|()| Done {}));
        Ok(Done {}.into())
    }
}
impl Unasked for Acted {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<Done>(&self.no))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct IsDone;
impl Step for IsDone {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came.map(Into::into)
    }
}

// ---- what is asked

fn refuse(code: ErrorCode, why: impl Into<String>) -> Refusal {
    Refusal::new(code, why)
}
/// The change that is meant, as the list has it. What a browser isn't shown, it doesn't change either.
fn meant<'a>(cx: &'a Cx<'_>, of: &InCheckout, file: &ChangedFile) -> Result<(&'a List, &'a File), Refusal> {
    let (_, list) = changes::listed(cx.model, of)?;
    let found = list.find(file, ChangeScope::Uncommitted).filter(|it| !(cx.see().is_elsewhere() && it.is_only_here()));
    found.map(|it| (list, it)).ok_or_else(|| refuse(ErrorCode::Stale, format!("{} isn't among the changes any more.", file.path)))
}
/// Stages a file, or one hunk of it, or takes that out of what is staged. `hunk`: its `@@` line, in the text that this client was shown.
pub fn stage(cx: &mut Cx<'_>, of: &InCheckout, file: &ChangedFile, hunk: Option<&Line>, does: Does) -> Outcome<Done> {
    let (list, it) = meant(cx, of, file)?;
    match does {
        Does::Stage if !it.has_unstaged() => return Err(refuse(ErrorCode::AlreadyDone, format!("All of {} is staged.", it.path))),
        Does::Unstage if it.staged == Staged::None => return Err(refuse(ErrorCode::AlreadyDone, format!("Nothing of {} is staged.", it.path))),
        _ if it.is_submodule && it.says.is_empty() => {
            return Err(refuse(ErrorCode::NotNow, format!("{} is a repository of its own. Commit what is changed in it there first.", it.path)));
        }
        Does::Stage | Does::Unstage => {}
    }
    let hunk = hunk.map(|hunk| hunk_of(cx, of, it, hunk, does)).transpose()?.flatten();
    let work = Stages { git: launch::git(cx)?, of: of.clone(), file: it.clone(), hunk, does, has_commit: list.has_commit };
    act(cx, of, work)
}
/// The whole text of a hunk. `None`: the change has only this one, and it goes by the file.
fn hunk_of(cx: &Cx<'_>, of: &InCheckout, it: &File, hunk: &Line, does: Does) -> Result<Option<Hunk>, Refusal> {
    let no = |why: &str| Err(refuse(ErrorCode::NotNow, format!("{} {why}", it.path)));
    match (it.state, does) {
        (GitState::Untracked, _) => return no("is new: stage all of it."),
        (GitState::Conflicted, _) => return no("has a conflict. Resolve that first."),
        _ if it.is_secret => return Err(refuse(ErrorCode::CredentialsFile, format!("{} can hold a key or a password: stage all of it.", it.path))),
        _ if it.index == 'T' || it.work == 'T' => return no("is another kind of file now: stage or unstage all of it."),
        (_, Does::Stage) if it.work == 'D' => return Ok(None),
        (_, Does::Unstage) if matches!(it.index, 'A' | 'C' | 'D') => return Ok(None),
        _ => {}
    }
    let change = SelectedChange { file: it.is(), scope: it.scope, staged: does == Does::Unstage };
    let shown = diff::shown(cx, of, &change).ok_or_else(|| refuse(ErrorCode::Stale, format!("Look at the change of {} first.", it.path)))?;
    let is_it = |its: &&[u8]| {
        let head = String::from_utf8_lossy(its.split(|byte| *byte == b'\n').next().unwrap_or_default());
        [Line::cleaned(&head), Line::cleaned(&secrets::hidden(&head))].contains(hunk)
    };
    let found = split(&shown.raw).into_iter().find(is_it).ok_or_else(|| changed(it))?;
    Ok(Some(Hunk(found.into())))
}
fn changed(it: &File) -> Refusal {
    refuse(ErrorCode::Stale, format!("{} has changed since. Look at it again.", it.path))
}
/// Each hunk of a file with all of its lines. (Every line of a text begins with a sign of its own.)
fn split(raw: &[u8]) -> Vec<&[u8]> {
    let starts: Vec<_> = (0..raw.len()).filter(|at| raw[*at..].starts_with(b"@@ ") && (*at == 0 || raw[at - 1] == b'\n')).collect();
    starts.iter().enumerate().map(|(i, at)| &raw[*at..starts.get(i + 1).copied().unwrap_or(raw.len())]).collect()
}

/// What is said of a discard before anybody is asked, or why it can't be. `trash`: the user has agreed to that, too.
pub fn may_discard(cx: &Cx<'_>, of: &InCheckout, file: &ChangedFile, trash: bool) -> Result<(), Refusal> {
    // (one that is being done has been looked at)
    if changes::listed(cx.model, of).is_ok_and(|(known, _)| known.acts) {
        return Ok(());
    }
    let (_, it) = meant(cx, of, file)?;
    let is_there = it.is.is_some();
    if it.state == GitState::Conflicted {
        return Err(refuse(ErrorCode::NotNow, format!("{} has a conflict. Resolve that in a terminal.", it.path)));
    }
    if it.is_submodule || it.path.ends_with('/') || it.is.as_ref().is_some_and(|is| is.kind == Kind::Folder) {
        return Err(refuse(ErrorCode::NotNow, format!("{} is a folder or a repository of its own, whose changes would go, too.", it.path)));
    }
    if it.state == GitState::Deleted && is_there {
        return Err(taken(&it.path));
    }
    if it.goes_to_trash() && !trash {
        return Err(refuse(ErrorCode::NotNow, format!("Git doesn't have {}, so it can't bring it back. Say that it may go into the Trash.", it.path)));
    }
    Ok(())
}
fn taken(path: &str) -> Refusal {
    refuse(ErrorCode::AlreadyExists, format!("Another file is in the place of {path} now. Discard or stage that first."))
}
impl File {
    /// Its name now isn't in the last commit.
    fn goes_to_trash(&self) -> bool {
        self.is.is_some() && (!self.is_committed || self.state == GitState::Renamed)
    }
}
/// What would be lost, by its value: another text in the file, or in the index, is another question.
pub fn discard_loses(cx: &Cx<'_>, of: &InCheckout, file: &ChangedFile) -> Option<Warning> {
    let (known, list) = changes::listed(cx.model, of).ok()?;
    let it = list.find(file, ChangeScope::Uncommitted).filter(|_| !known.acts)?;
    let name = cx.see().named(&of.top.inside(&it.path)?);
    let words = match it.goes_to_trash() {
        true => format!("{name} isn't in the last commit. It goes into the Trash, since git can't bring it back."),
        false => format!("The changes to {name} are lost, what is staged of it and what isn't."),
    };
    Some(Warning::new(&(of.top.told(), &it.path, &it.from, &it.says, &it.is), words))
}
pub fn discard(cx: &mut Cx<'_>, of: &InCheckout, file: &ChangedFile) -> Outcome<Done> {
    let (_, it) = meant(cx, of, file)?;
    let work = Discards { git: launch::git(cx)?, of: of.clone(), file: it.clone() };
    act(cx, of, work)
}
pub fn commit(cx: &mut Cx<'_>, of: &InCheckout, message: &str) -> Outcome<Done> {
    let (_, list) = changes::listed(cx.model, of)?;
    if message.trim().is_empty() {
        return Err(refuse(ErrorCode::BadArguments, "A commit needs a message."));
    }
    if !list.files.iter().any(|it| it.staged != Staged::None) {
        return Err(refuse(ErrorCode::NotNow, "Nothing is staged."));
    }
    let work = Commits { git: launch::git(cx)?, of: of.clone(), message: format!("{}\n", message.trim()) };
    act(cx, of, work)
}

// ---- what a worker does

/// What git says of this file now, if that is what the list said.
fn still(git: &dyn Git, of: &Repository, file: &File) -> Result<File, Refusal> {
    let now = changes::status(git, of)?.entries.into_iter().map(|it| changes::uncommitted(it, &Default::default()));
    now.into_iter().find(|it| it.is_same(file)).ok_or_else(|| changed(file))
}
/// Names, one after the other, for git to read. (A repository in this one has a `/` at its end.)
fn names<'a>(names: impl IntoIterator<Item = &'a String>) -> Vec<u8> {
    names.into_iter().flat_map(|name| [name.trim_end_matches('/').as_bytes(), b"\0"].concat()).collect()
}
/// `Ok` only if git says that all of it is done.
fn done(did: Result<Did, Refusal>, what: &str) -> Result<(), Refusal> {
    let Did { ran, left } = did?;
    if ran.end == End::Code(0) {
        return Ok(());
    }
    let lock = of_lock(left);
    Err(match ran.end {
        End::Code(_) => refuse(ErrorCode::ProgramFailed, format!("Git couldn't {what}.{}{lock}", last_words(&ran))),
        _ => refuse(ErrorCode::Interrupted, format!("Git was ended before it said that it could {what}. A part of that may be done: the list has what is there now.{lock}")),
    })
}
fn of_lock(left: Option<Place>) -> String {
    let words = |lock: Place| format!(" {} is there: another git is at work, or one was ended and left it. Remove it only if none is.", lock.told());
    left.map_or(String::new(), words)
}
/// The end of what it said, on one line.
fn last_words(ran: &Ran) -> String {
    let said = String::from_utf8_lossy(&ran.said).into_owned();
    let said = secrets::hidden(&said);
    let lines: Vec<_> = said.lines().map(str::trim).filter(|line| !line.is_empty()).collect();
    let last = lines[lines.len().saturating_sub(3)..].join(" · ");
    let cut = last.char_indices().nth(300).map_or(last.as_str(), |(at, _)| &last[..at]);
    if cut.is_empty() { String::new() } else { format!(" It says: {cut}") }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Does {
    Stage,
    Unstage,
}
/// (without the text: this ends in logs)
#[derive(Clone, PartialEq)]
struct Hunk(Arc<[u8]>);
impl fmt::Debug for Hunk {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Hunk({} bytes)", self.0.len())
    }
}
#[derive(Debug, PartialEq)]
struct Stages {
    git: UsersGit,
    of: InCheckout,
    file: File,
    hunk: Option<Hunk>,
    does: Does,
    has_commit: bool,
}
impl Work for Stages {
    type Made = ();
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = WITHIN.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let git = &*outside.git(&self.git, WITHIN);
        let of = &self.of.repository(outside, git)?;
        let it = &still(git, of, &self.file)?;
        let both = || [&it.path].into_iter().chain(&it.from);
        let (ask, what) = match (self.does, &self.hunk) {
            (Does::Stage, None) => (Ask::new(Change::UpdateIndex, ["--add", "--remove", "--replace", "-z", "--stdin"]).reads(names(both())), "stage"),
            (Does::Unstage, None) if self.has_commit => (Ask::new(Change::Restore, ["--staged", "--"].into_iter().chain(both().map(String::as_str))), "unstage"),
            (Does::Unstage, None) => (Ask::new(Change::UpdateIndex, ["--force-remove", "-z", "--stdin"]).reads(names(both())), "unstage"),
            (does, Some(Hunk(hunk))) => {
                // (the `@@` line alone would be the same with other words below it)
                let side = if does == Does::Stage { Side::Unstaged } else { Side::Staged };
                let now = diff::hunks(git, of, it, &side)?.unwrap_or_default();
                if !split(&now).contains(&&hunk[..]) {
                    return Err(changed(it));
                }
                let args = ["--cached", "--whitespace=nowarn"].into_iter().chain((does == Does::Unstage).then_some("-R"));
                (Ask::new(Change::Apply, args).reads(patch(&it.path, hunk)), if does == Does::Stage { "stage this part of" } else { "unstage this part of" })
            }
        };
        done(git.change(of, &ask), &format!("{what} {}", it.path))
    }
}
/// This hunk of a file that keeps its name and its kind, whatever else is staged of it.
fn patch(path: &str, hunk: &[u8]) -> Vec<u8> {
    let quoted = |side: &str| {
        let each = |it: char| match it {
            '"' | '\\' => format!("\\{it}"),
            it if it.is_ascii_control() => format!("\\{:03o}", it as u32),
            it => it.into(),
        };
        format!("\"{side}/{}\"", path.chars().map(each).collect::<String>())
    };
    let (a, b) = (quoted("a"), quoted("b"));
    let end: &[u8] = if hunk.ends_with(b"\n") { b"" } else { b"\n" };
    [format!("diff --git {a} {b}\n--- {a}\n+++ {b}\n").as_bytes(), hunk, end].concat()
}

/// First git brings back what the last commit has, then it forgets the new name, and last the file with that goes into the Trash. So
/// wherever it breaks off, each text is where it was, or in the commit, or in the Trash, and the rest can be discarded again.
#[derive(Debug, PartialEq)]
struct Discards {
    git: UsersGit,
    of: InCheckout,
    /// As it was when the user agreed.
    file: File,
}
impl Work for Discards {
    type Made = ();
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    /// (the Trash can be on a slow disk)
    const AT_MOST: Duration = WITHIN.saturating_add(AFTER).saturating_add(WITHIN);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let Self { git, of: checkout, file } = self;
        let git = &*outside.git(&git, WITHIN);
        let of = &checkout.repository(outside, git)?;
        if still(git, of, &file)?.says != file.says {
            return Err(changed(&file));
        }
        let place = |path: &str| checkout.top.inside(path).ok_or_else(|| changed(&file));
        let at = place(&file.path)?;
        // What git would write over has to be the very file that the user was asked about, and nothing else may be in the way
        let comes_back = if file.state == GitState::Renamed { file.from.as_ref() } else { file.is_committed.then_some(&file.path) };
        if let Some(path) = comes_back {
            let to = place(path)?;
            is_free(outside.files(), &checkout.top, &to)?;
            if to != at && outside.files().at(&to, Last::Itself)?.is.is_some() {
                return Err(taken(path));
            }
        }
        // (last of all looks, right before git)
        is_as_agreed(outside.files(), &at, &file)?;
        if let Some(path) = comes_back {
            let back = Ask::new(Change::Restore, ["--source=HEAD", "--staged", "--worktree", "--", path]);
            done(git.change(of, &back), &format!("bring back {path}"))?;
        }
        if comes_back != Some(&file.path) && file.state != GitState::Untracked {
            let forget = Ask::new(Change::UpdateIndex, ["--force-remove", "-z", "--stdin"]).reads(names([&file.path]));
            done(git.change(of, &forget), &format!("unstage {}", file.path)).map_err(|why| so_far(&file, comes_back, why))?;
        }
        if !file.goes_to_trash() {
            return Ok(());
        }
        let is = file.is.clone().expect("it goes there only if it is there");
        let trashed = outside.files().trash(&Item { at, is });
        trashed.map(drop).map_err(|not| {
            let why = match (&not.left, not.why) {
                (Some(left), _) => format!("Something is at {} now.", left.at.told()),
                (None, Hitch::Changed | Hitch::Missing) => "It has changed since.".into(),
                (None, why) => format!("The system refuses it ({why:?})."),
            };
            so_far(&file, comes_back, refuse(ErrorCode::ProgramFailed, format!("{} didn't go into the Trash. {why}", file.path)))
        })
    }
}
/// What was done before it broke off.
fn so_far(file: &File, came_back: Option<&String>, why: Refusal) -> Refusal {
    match came_back {
        Some(path) if *path != file.path => {
            let said = format!("{path} is back, and {} is still there. {}", file.path, why.message());
            why.in_words(said)
        }
        _ => why,
    }
}
fn is_as_agreed(files: &mut dyn Files, at: &Place, file: &File) -> Result<(), Refusal> {
    let now = files.at(at, Last::Itself)?;
    let is_same = match (&file.is, &now.is) {
        (None, None) => true,
        (Some(was), Some(now)) => was.is_still(now) && was.link == now.link,
        _ => false,
    };
    if is_same && now.real == *at { Ok(()) } else { Err(changed(file)) }
}
/// Every folder on the way is one, or nothing is there: git takes away whatever else is in its way.
fn is_free(files: &mut dyn Files, top: &Place, to: &Place) -> Result<(), Refusal> {
    let mut above = to.folder();
    while let Some(at) = above.filter(|at| at != top) {
        if files.at(&at, Last::Itself).is_ok_and(|found| found.is.is_some_and(|is| is.kind != Kind::Folder)) {
            return Err(taken(top.way_to(&at).unwrap_or_default()));
        }
        above = at.folder();
    }
    Ok(())
}

#[derive(PartialEq)]
struct Commits {
    git: UsersGit,
    of: InCheckout,
    message: String,
}
/// (without the message: this ends in logs)
impl fmt::Debug for Commits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Commits({:?})", self.of)
    }
}
impl Work for Commits {
    type Made = ();
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = COMMIT_WITHIN.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let git = &*outside.git(&self.git, COMMIT_WITHIN);
        let of = self.of.repository(outside, git)?;
        came_of(git.commit(&of, &self.message)?)
    }
}
/// What it says to whoever waits. There is a commit only if the last one is another now, whatever git's exit code says.
pub fn came_of(committed: Committed) -> Result<(), Refusal> {
    let Committed { head, did } = committed;
    match (head, did.ran.end) {
        // (whatever a hook did that came after it)
        (Head::New(_), _) => Ok(()),
        (Head::AsBefore, End::Code(0)) => Err(refuse(ErrorCode::ProgramFailed, "Git made no commit.")),
        (Head::AsBefore, End::Code(_)) => done(Ok(did), "commit"),
        (Head::AsBefore, _) => {
            let words = last_words(&did.ran) + &of_lock(did.left);
            Err(refuse(ErrorCode::Timeout, format!("The commit took too long and was ended, with its hooks. Nothing was committed.{words}")))
        }
        (Head::Unknown(_), _) => Err(refuse(ErrorCode::Interrupted, "Nobody can tell whether there is a commit now. Look before you commit again.")),
    }
}
