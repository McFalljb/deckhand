//! What changes a checkout by git: staging, unstaging, discarding, committing. Only the user does any of it.
//!
//! **One at a time for each checkout,** whichever tab asks. An act names a change as the list had it, looks whether it still is that one,
//! and refuses if it isn't. What becomes of it is told once, also if nobody waits for it any more, and then the checkout is read again. A
//! lock of git's is never taken away.
//!
//! **A discard keeps every text.** Git never writes over anything: first the file, as it is then, goes into the Trash, then the index gets
//! by its exact name what the last commit has, and then git writes that out where nothing is. Whoever saves in between keeps what they
//! wrote, and is told. Killed anywhere, the list shows what is left to do, and the same command does it.

use std::{fmt, iter::successors, sync::Arc, time::Duration};

use deckhand_files::secrets::{self, Begins};
use deckhand_protocol::{
    command::{
        desk::Done,
        files::{ChangeScope, ChangedFile, GitState, SelectedChange, Staged},
    },
    error::{ErrorCode, Refusal},
    text::Line,
};

use super::{
    changes::{self, File, InCheckout, Part},
    checkouts,
    diff::{self, Side},
    says,
};
use crate::{
    engine::{
        Cx, Outcome, Step, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Hitch, Item, Kind, Last, NotDone},
            git::{AFTER, Ask, Change, Committed, Did, End, Git, Head, Look, Repository},
        },
        on,
    },
    launch::{self, UsersGit},
    model::place::Place,
};

const WITHIN: Duration = Duration::from_secs(30);
/// Hooks may look through all of it, or test it. (v1: `changes_commit_timeout`)
const COMMIT_WITHIN: Duration = Duration::from_secs(120);

/// An empty text, by git's two ways to name one.
const EMPTY: [&str; 2] = ["e69de29bb2d1d6434b8b29ae775ad8c2e48c5391", "473a0f4c3be8a93681a267e3b1e9a7dcda1185436fe141f7749120a303721813"];

// ---- one at a time

/// Has it done. What git says is read again after it, whatever came of it: a refusal takes back what the model was told, so that is
/// arranged before. (`changes::begin` waits until it is over.)
fn act<W: Work<Made = ()>>(cx: &mut Cx<'_>, of: &InCheckout, work: W) -> Outcome<Done> {
    if changes::is_acting(cx, &of.top) {
        return Err(refuse(ErrorCode::Busy, "Something else is being done with git in this checkout."));
    }
    changes::again(cx, &of.top, changes::GAP)?;
    cx.wait(on::work(work), Acts { top: of.top.clone() })
}
/// As long as something waits with it, or is at work with it, nothing else is done in this checkout.
#[derive(Debug, Clone, PartialEq)]
pub struct Acts {
    pub top: Place,
}
impl Step for Acts {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        checkouts::changed(cx, &self.top);
        changes::again(cx, &self.top, Duration::ZERO)?;
        Ok(Done {}.into())
    }
}

// ---- what is asked

fn refuse(code: ErrorCode, why: impl Into<String>) -> Refusal {
    Refusal::new(code, why)
}
/// The change that is meant, as the list has it. What somebody isn't shown, they don't change either.
fn meant<'a>(cx: &'a Cx<'_>, of: &InCheckout, file: &ChangedFile) -> Result<(Part, &'a File), Refusal> {
    let (part, (_, list)) = (Part::of(cx.model, cx.caller, of)?, changes::listed(cx.model, of)?);
    let found = list.find(&part.meant(file), ChangeScope::Uncommitted).filter(|it| part.path(it).is_some());
    found.map(|it| (part, it)).ok_or_else(|| refuse(ErrorCode::Stale, format!("{} isn't among the changes any more.", file.path)))
}
/// Stages a file, or one hunk of it, or takes that out of what is staged. `hunk`: its `@@` line, in the text that this client was shown.
pub fn stage(cx: &mut Cx<'_>, of: &InCheckout, file: &ChangedFile, hunk: Option<&Line>, does: Does) -> Outcome<Done> {
    let (_, it) = meant(cx, of, file)?;
    match does {
        Does::Stage if !it.has_unstaged() => return Err(refuse(ErrorCode::AlreadyDone, format!("All of {} is staged.", it.path))),
        Does::Unstage if it.staged == Staged::None => return Err(refuse(ErrorCode::AlreadyDone, format!("Nothing of {} is staged.", it.path))),
        _ if it.is_submodule && it.says.is_empty() => return Err(refuse(ErrorCode::NotNow, format!("Commit what is changed in {} there first.", it.path))),
        Does::Stage | Does::Unstage => {}
    }
    let hunk = hunk.map(|hunk| hunk_of(cx, of, it, hunk, does)).transpose()?.flatten();
    let work = Stages { git: launch::git(cx)?, of: of.clone(), file: it.clone(), hunk, does };
    act(cx, of, work)
}
/// The whole text of a hunk. `None`: the change has only this one, and it goes by the file.
fn hunk_of(cx: &Cx<'_>, of: &InCheckout, it: &File, hunk: &Line, does: Does) -> Result<Option<Hunk>, Refusal> {
    let no = |why: &str| Err(refuse(ErrorCode::NotNow, format!("{} {why}", it.path)));
    match it.state {
        GitState::Untracked => return no("is new: stage all of it."),
        GitState::Conflicted => return no("has a conflict. Resolve that first."),
        _ if it.is_secret => return Err(refuse(ErrorCode::CredentialsFile, format!("{} can hold a key or a password: stage all of it.", it.path))),
        // (of these it is all that there is)
        _ if it.is_submodule || does == Does::Stage && it.work == 'D' || does == Does::Unstage && matches!(it.index, 'A' | 'C' | 'D') => return Ok(None),
        _ if it.index == 'T' || it.work == 'T' => return no("is another kind of file now: stage or unstage all of it."),
        _ => {}
    }
    let change = SelectedChange { file: it.is(), scope: it.scope, staged: does == Does::Unstage };
    let shown = diff::shown(cx, of, &change).ok_or_else(|| refuse(ErrorCode::Stale, format!("Look at the change of {} first.", it.path)))?;
    let is_it = |its: &&[u8]| {
        let head = String::from_utf8_lossy(its.split(|byte| *byte == b'\n').next().unwrap_or_default());
        [Line::cleaned(&head), Line::cleaned(&secrets::hidden(&head))].contains(hunk)
    };
    let found = diff::split(&shown.raw).into_iter().find(is_it).ok_or_else(|| changed(it))?;
    Ok(Some(Quiet(found.into())))
}
fn changed(it: &File) -> Refusal {
    refuse(ErrorCode::Stale, format!("{} has changed since. Look at it again.", it.path))
}
/// What is said of a discard before anybody is asked, or why it can't be. `trash`: the user has agreed to that, too.
pub fn may_discard(cx: &Cx<'_>, of: &InCheckout, file: &ChangedFile, trash: bool) -> Result<(), Refusal> {
    let (part, it) = meant(cx, of, file)?;
    let no = |why: &str| Err(refuse(ErrorCode::NotNow, format!("{} {why}", it.path)));
    if it.from.as_ref().is_some_and(|from| part.own(from).is_none()) {
        Err(refuse(ErrorCode::OutsideProject, format!("{} has its old name outside this folder, and it would come back there.", file.path)))
    } else if it.state == GitState::Conflicted {
        no("has a conflict. Resolve that in a terminal.")
    } else if it.is_submodule || it.path.ends_with('/') || it.is.as_ref().is_some_and(|is| is.kind == Kind::Folder) {
        no("is a folder or a repository of its own, whose changes would go, too.")
    } else if it.state == GitState::Deleted && it.is.is_some() {
        Err(taken(&it.path))
    } else if it.goes_to_trash() && !trash {
        no("isn't in the last commit, so git can't bring it back. Say that it may go into the Trash.")
    } else {
        Ok(())
    }
}
fn taken(path: &str) -> Refusal {
    refuse(ErrorCode::AlreadyExists, format!("Another file is in the place of {path} now. Discard or stage that first."))
}
impl File {
    /// Git doesn't have what is there now by this name, so whoever asks has to say that they know it.
    fn goes_to_trash(&self) -> bool {
        self.is.is_some() && (self.committed().is_none() || self.from.is_some())
    }
    /// The mode and the text that the last commit has of it, by its old name if it was renamed, as `status` said it.
    fn committed(&self) -> Option<(&str, &str)> {
        let words: Vec<_> = self.says.split(' ').collect();
        // (a copy's is the other one's; and of a conflict, our own side's)
        let (mode, id) = match words[0] {
            _ if self.index == 'C' || self.work == 'C' => return None,
            "1" | "2" => (3, 6),
            "u" => (4, 8),
            _ => return None,
        };
        Some((*words.get(mode)?, *words.get(id)?)).filter(|(mode, _)| *mode != "000000")
    }
    fn old_name(&self) -> &String {
        self.from.as_ref().unwrap_or(&self.path)
    }
    /// The index has a text that neither the file nor the last commit has.
    fn loses_staged(&self) -> bool {
        let words: Vec<_> = self.says.split(' ').collect();
        self.staged == Staged::Partly && words.get(7) != words.get(6)
    }
    /// The index gets what the last commit has of it, by its exact names, all of it or nothing: git refuses it if a folder has the name of
    /// a file then, and drops nothing of that folder.
    fn unstages(&self) -> Ask<Change> {
        let back = self.committed().map(|(mode, id)| format!("{mode},{id},{}", self.old_name()));
        let goes = (back.is_none() || self.from.is_some()).then_some(&*self.path);
        let back = back.iter().flat_map(|back| ["--add", "--cacheinfo", back]);
        Ask::new(Change::UpdateIndex, back.chain(goes.into_iter().flat_map(|path| ["--force-remove", "--", path])))
    }
}
/// What becomes of it, and what is lost, by its value: another text in the file, or in the index, is another question.
pub fn discard_loses(cx: &Cx<'_>, of: &InCheckout, file: &ChangedFile) -> Option<Warning> {
    let (part, it) = meant(cx, of, file).ok()?;
    let name = part.path(it)?;
    let old = it.from.as_ref().and_then(|from| part.own(from));
    let mut words = match (old, it.committed()) {
        (Some(old), _) => format!("{old} comes back as the last commit has it, and {name} goes and isn't staged any more."),
        (None, Some(_)) => format!("{name} becomes what the last commit has."),
        (None, None) => format!("{name} goes. The last commit doesn't have it."),
    };
    if it.is.is_some() {
        words += " The file as it is now goes into the Trash.";
    }
    if it.loses_staged() {
        words += " What was staged of it and isn't in the file is lost for good.";
    }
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
    let work = Commits { git: launch::git(cx)?, of: of.clone(), message: Quiet(format!("{}\n", message.trim())) };
    act(cx, of, work)
}

// ---- what a worker does

/// What git says of this file now, if that is what the list said.
fn still(git: &dyn Git, of: &Repository, file: &File) -> Result<File, Refusal> {
    let now = changes::status(git, of)?.entries.into_iter().map(|it| changes::uncommitted(it, &Default::default()));
    now.into_iter().find(|it| it.is_same(file)).ok_or_else(|| changed(file))
}
/// `Ok` only if git says that all of it is done.
fn done(did: Result<Did, Refusal>, what: &str) -> Result<(), Refusal> {
    let did = did?;
    let (code, how) = how(did.ran.end);
    if did.ran.end == End::Code(0) { Ok(()) } else { Err(refuse(code, format!("Git {how}, and didn't say that it could {what}. The list has what is there now.{}", more(&did)))) }
}
fn how(end: End) -> (ErrorCode, &'static str) {
    match end {
        End::Code(_) => (ErrorCode::ProgramFailed, "failed"),
        End::TimeUp => (ErrorCode::Timeout, "took too long"),
        End::Stopped => (ErrorCode::Cancelled, "was stopped"),
        End::Signal(_) => (ErrorCode::Interrupted, "was ended by a signal"),
    }
}
/// The end of what it said, on one line and without a secret, also of one that was cut; and which lock is there.
fn more(did: &Did) -> String {
    let begins = if did.ran.cut { Begins::Cut } else { Begins::There };
    let last = secrets::last_lines(&String::from_utf8_lossy(&did.ran.said), begins, 3, 300);
    let said = if last.is_empty() { last } else { format!(" It says: {}.", last.replace('\n', " · ").trim_end_matches('.')) };
    let lock = |lock: &Place| format!(" {} is there: another git is at work, or one was ended and left it. Remove it only if none is.", lock.told());
    said + &did.left.as_ref().map_or(String::new(), lock)
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Does {
    Stage,
    Unstage,
}
/// (without the text: this ends in logs)
#[derive(PartialEq)]
struct Quiet<T>(T);
impl<T> fmt::Debug for Quiet<T> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("…")
    }
}
type Hunk = Quiet<Arc<[u8]>>;
#[derive(Debug, PartialEq)]
struct Stages {
    git: UsersGit,
    of: InCheckout,
    file: File,
    hunk: Option<Hunk>,
    does: Does,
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
        let (ask, what) = match (self.does, &self.hunk) {
            // (of a renamed one the old name is staged already, and what is there now is another file; a repository in this one ends with a `/`)
            (Does::Stage, None) => (Ask::new(Change::UpdateIndex, ["--add", "--remove", "--replace", "-z", "--stdin"]).reads([it.path.trim_end_matches('/').as_bytes(), b"\0"].concat()), "stage"),
            (Does::Unstage, None) => (it.unstages(), "unstage"),
            (does, Some(Quiet(hunk))) => {
                // (the `@@` line alone would be the same with other words below it)
                let side = if does == Does::Stage { Side::Unstaged } else { Side::Staged };
                let now = diff::hunks(git, of, it, &side)?.unwrap_or_default();
                if !diff::split(&now).contains(&&hunk[..]) {
                    return Err(changed(it));
                }
                let args = ["--cached", "--whitespace=nowarn"].into_iter().chain((does == Does::Unstage).then_some("-R"));
                (Ask::new(Change::Apply, args).reads(patch(&it.path, hunk)), "do that with this part of")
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

/// Its three steps: the file, as it is then, into the Trash; the index; and what the last commit has, written where nothing is.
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
        let staged = || says::ask(git, of, Look::LsFiles, ["--stage", "-z", "--", &file.path, file.old_name()])?.ok_or_else(says::no_answer);
        let before = staged()?;
        if still(git, of, &file)?.says != file.says {
            return Err(changed(&file));
        }
        // (of one that was only meant to be added, and is gone, git says that the last commit has an empty one)
        let is_empty = file.committed().is_some_and(|(_, id)| EMPTY.contains(&id));
        let is_not_there = is_empty && says::ask(git, of, Look::CatFile, ["-e", &format!("HEAD:{}", file.old_name())])?.is_none();
        let file = if is_not_there { File { says: String::new(), ..file.clone() } } else { file.clone() };
        let place = |path: &str| checkout.top.inside(path).ok_or_else(|| changed(&file));
        let (at, back) = (place(&file.path)?, file.committed().map(|_| file.old_name()));
        // (git sees to it again, when it writes. But then half of it is done)
        if let Some(back) = back {
            let to = place(back)?;
            is_free(outside.files(), &checkout.top, &to)?;
            if to != at && outside.files().at(&to, Last::Itself)?.is.is_some() {
                return Err(taken(back));
            }
        }
        is_as_agreed(outside.files(), &at, &file)?;
        let mut did = String::new();
        if let Some(is) = file.is.clone() {
            outside.files().trash(&Item { at, is }).map_err(|not| not_trashed(&file.path, &not))?;
            did = format!("{} is in the Trash. ", file.path);
        }
        if file.state == GitState::Untracked {
            return Ok(());
        }
        let half = |did: &str, why: Refusal| {
            let words = format!("{did}The rest isn't done: {}", why.message());
            if did.is_empty() { why } else { why.in_words(words) }
        };
        if staged().map_err(|why| half(&did, why))? != before {
            return Err(half(&did, refuse(ErrorCode::Stale, format!("something else of {} was staged meanwhile, and stays so.", file.path))));
        }
        done(git.change(of, &file.unstages()), &format!("unstage {}", file.path)).map_err(|why| half(&did, why))?;
        let Some(back) = back else { return Ok(()) };
        did.extend((file.staged != Staged::None).then(|| format!("What was staged of {} isn't any more. ", file.path)));
        done(git.change(of, &Ask::new(Change::CheckoutIndex, ["-u", "--", back])), &format!("write {back}")).map_err(|why| half(&did, why))
    }
}
/// `left`: it went, or something of it did, and only then was it seen that it isn't as it was.
pub fn not_trashed(path: &str, not: &NotDone) -> Refusal {
    let code = match not.why {
        Hitch::Changed | Hitch::Missing => ErrorCode::Stale,
        Hitch::Stopped => ErrorCode::Cancelled,
        Hitch::Full => ErrorCode::DiskFull,
        _ => ErrorCode::NoAccess,
    };
    let went = not.left.as_ref().map(|left| format!("{path} was changed while it went into the Trash, and what went is at {} now. Nothing else was done.", left.at.told()));
    refuse(code, went.unwrap_or_else(|| format!("{path} can't go into the Trash ({:?}), so nothing is discarded.", not.why)))
}
fn is_as_agreed(files: &mut dyn Files, at: &Place, file: &File) -> Result<(), Refusal> {
    let now = files.at(at, Last::Itself)?;
    let is_same = file.is.is_some() == now.is.is_some() && file.is.as_ref().zip(now.is.as_ref()).is_none_or(|(was, now)| was.is_still(now) && was.link == now.link);
    if is_same && now.real == *at { Ok(()) } else { Err(changed(file)) }
}
/// Every folder on the way is one, or nothing is there: git takes away whatever else is in its way.
fn is_free(files: &mut dyn Files, top: &Place, to: &Place) -> Result<(), Refusal> {
    for at in successors(to.folder(), Place::folder).take_while(|at| at != top) {
        if files.at(&at, Last::Itself).is_ok_and(|found| found.is.is_some_and(|is| is.kind != Kind::Folder)) {
            return Err(taken(top.way_to(&at).unwrap_or_default()));
        }
    }
    Ok(())
}

#[derive(Debug, PartialEq)]
struct Commits {
    git: UsersGit,
    of: InCheckout,
    message: Quiet<String>,
}
impl Work for Commits {
    type Made = ();
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = COMMIT_WITHIN.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        let git = &*outside.git(&self.git, COMMIT_WITHIN);
        let of = self.of.repository(outside, git)?;
        came_of(git.commit(&of, &self.message.0)?)
    }
}
/// What it says to whoever waits. There is a commit only if the last one is another now, whatever git's exit code says.
pub fn came_of(committed: Committed) -> Result<(), Refusal> {
    let Committed { head, did } = committed;
    let (more, (code, how)) = (more(&did), how(did.ran.end));
    match (head, did.ran.end) {
        (Head::New(_), End::Code(0)) => Ok(()),
        (Head::New(_), _) => Err(refuse(ErrorCode::ProgramFailed, format!("The commit is made. After that git {how}.{more}"))),
        (Head::AsBefore, _) => Err(refuse(code, format!("Nothing was committed. Git or a hook {how}.{more}"))),
        (Head::Unknown(_), _) => Err(refuse(ErrorCode::Interrupted, format!("Nobody can tell whether there is a commit now. Look before you commit again.{more}"))),
    }
}
