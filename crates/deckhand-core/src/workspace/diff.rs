//! The change that a client looks at, and its text. It lies with that client alone, and goes with it.
//!
//! What a worker read counts only if the client still looks at that very change, and no newer one is on its way. A new choice takes the
//! old text away at once. After each look at the checkout the text is read again, and the choice goes along: to the same file in another
//! state, or if it is gone, to the first one there is.

use std::{fmt, sync::Arc, time::Duration};

use deckhand_files::secrets;
use deckhand_protocol::{
    command::{
        desk::Done,
        files::{ChangeScope, GitState, SelectedChange, Staged},
    },
    error::{ErrorCode, Refusal},
    id::ClientId,
    text::Line,
    view::{DiffView, FileTreeView},
};

use super::changes::{self, File, InCheckout, List};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{Found, Kind, Last, Over},
            git::{AFTER, Ask, Git, Look, Repository},
        },
        on,
    },
    launch::{self, UsersGit},
    model::place::Place,
};

/// Of a larger one nothing is read, and so much of one is shown. (v1: `CHANGES_DIFF_BYTES_MAX`, `VIEW_DIFF_MAX`)
const READ_MAX: usize = 16 << 20;
const SHOWN_MAX: usize = 256 << 10;
const WITHIN: Duration = Duration::from_secs(20);

#[derive(Debug, Clone, PartialEq)]
pub struct Chosen {
    pub of: InCheckout,
    /// The way to the file whose change it wants to see, until a list says which one that is.
    wish: Option<String>,
    /// The client isn't at this machine.
    is_elsewhere: bool,
    change: Option<SelectedChange>,
    diff: Diff,
    /// When the newest reading of it began that isn't over.
    reads: Option<UnitNo>,
}
/// What a worker read of a change.
#[derive(Clone, Default, PartialEq)]
pub struct Diff {
    /// As git says it, from the first hunk on.
    pub raw: Arc<[u8]>,
    /// The same for somebody to read.
    text: Arc<str>,
    note: Option<Line>,
}
/// (without the text: this ends in logs)
impl fmt::Debug for Diff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Diff({} bytes)", self.raw.len())
    }
}
impl Diff {
    fn says(note: &str) -> Self {
        Self { note: Some(Line::cleaned(note)), ..Self::default() }
    }
}
impl Chosen {
    pub fn in_file_tree(&self, view: &mut FileTreeView) {
        view.selected = self.change.clone();
        let Diff { text, note, .. } = &self.diff;
        view.diff = self.change.as_ref().map(|_| DiffView { text: text.to_string(), loading: self.reads.is_some(), note: note.clone() });
    }
}

/// Some client has this checkout's changes in front of it.
pub fn is_looked_at(it: &super::Workspace, top: &Place) -> bool {
    it.chosen.iter().any(|(_, chosen)| chosen.of.top == *top)
}
/// No tab shows this checkout's changes any more.
pub fn let_go(cx: &mut Cx<'_>, top: &Place) {
    cx.model.workspace.chosen.remove_each(|_, chosen| chosen.of.top == *top);
}
/// This client has a checkout's changes in front of it from now on, and wants to see that of this file, or else the first one.
pub fn looks_at(cx: &mut Cx<'_>, of: &InCheckout, file: Option<String>) {
    let Some(client) = cx.client().filter(|_| cx.caller.is_user()) else { return };
    let is_there = cx.model.workspace.chosen.get(&client).is_some_and(|it| it.of.top == of.top);
    if !is_there || file.is_some() {
        let is_elsewhere = cx.see().is_elsewhere();
        cx.model.workspace.chosen.insert(client, Chosen { of: of.clone(), wish: file, is_elsewhere, change: None, diff: Diff::default(), reads: None });
    }
    changes::want(cx, of);
}
/// The user chooses a change that is listed. (Their view has it before they have the answer.)
pub fn select(cx: &mut Cx<'_>, of: &InCheckout, change: SelectedChange) -> Outcome<Done> {
    let client = cx.client().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Only a window or a browser shows a change."))?;
    let (_, list) = changes::listed(cx.model, of)?;
    let file = list.find(&change.file, change.scope).filter(|it| !(cx.see().is_elsewhere() && it.is_only_here()));
    if file.is_none() {
        return Err(Refusal::new(ErrorCode::Stale, format!("{} isn't among the changes any more.", change.file.path)));
    }
    let is_same = |it: &Chosen| it.of == *of && it.change.as_ref() == Some(&change);
    if !cx.model.workspace.chosen.get(&client).is_some_and(is_same) {
        let is_elsewhere = cx.see().is_elsewhere();
        cx.model.workspace.chosen.insert(client, Chosen { of: of.clone(), wish: None, is_elsewhere, change: Some(change), diff: Diff::default(), reads: None });
    }
    read(cx, client);
    Ok(Done {}.into())
}
/// A new list of this checkout is there.
pub fn follow(cx: &mut Cx<'_>, top: &Place) {
    let Some(list) = cx.model.workspace.changes.get(top).and_then(|known| known.list.clone()) else { return };
    let clients: Vec<_> = cx.model.workspace.chosen.iter().filter(|(_, it)| it.of.top == *top).map(|(client, _)| *client).collect();
    for client in clients {
        let chosen = cx.model.workspace.chosen.change(&client).expect("just seen");
        let now = chosen.goes_to(&list);
        if now != chosen.change {
            let is_of_same_file = now.as_ref().zip(chosen.change.as_ref()).is_some_and(|(now, was)| now.file.path == was.file.path);
            chosen.change = now;
            if !is_of_same_file {
                chosen.diff = Diff::default();
            }
        }
        chosen.wish = None;
        read(cx, client);
    }
}
impl Chosen {
    fn goes_to(&self, list: &List) -> Option<SelectedChange> {
        let may = || list.files.iter().filter(|it| !(self.is_elsewhere && it.is_only_here()));
        let is = |it: &File, staged| SelectedChange { file: it.is(), scope: it.scope, staged };
        match &self.change {
            Some(was) => {
                let same = |it: &&File| it.path == was.file.path && it.scope == was.scope;
                let found = may().find(|it| same(it) && it.state == was.file.state).or_else(|| may().find(same));
                let next = || may().find(|it| it.scope == was.scope).or_else(|| may().next()).map(|it| is(it, false));
                found.map(|it| is(it, was.staged)).or_else(next)
            }
            None => may().find(|it| self.wish.as_ref() == Some(&it.path)).or_else(|| may().next()).map(|it| is(it, false)),
        }
    }
}

/// Which two texts are compared.
#[derive(Debug, Clone, PartialEq)]
pub enum Side {
    /// The commit where the branch began, and the last one.
    Committed(String),
    /// The last commit and the index.
    Staged,
    /// The index and the file.
    Unstaged,
    /// Nothing and the file: git doesn't have it.
    New,
}
/// Of a file that is staged in part, `staged` says which of the two.
pub fn side(file: &File, list: &List, staged: bool) -> Side {
    match (file.scope, file.state) {
        (ChangeScope::Committed, _) => Side::Committed(list.base.clone().unwrap_or_default()),
        (_, GitState::Untracked) => Side::New,
        _ if file.staged == Staged::All || file.staged == Staged::Partly && staged => Side::Staged,
        _ => Side::Unstaged,
    }
}
/// What this client was shown of the change, with these two sides. Nothing, if it looks at another one.
pub fn shown(cx: &Cx<'_>, of: &InCheckout, change: &SelectedChange) -> Option<Diff> {
    let chosen = cx.model.workspace.chosen.get(&cx.client()?)?;
    let (_, list) = changes::listed(cx.model, of).ok()?;
    let sides = |it: &SelectedChange| Some(side(list.find(&it.file, it.scope)?, list, it.staged));
    let is_it = chosen.of == *of && chosen.change.as_ref().is_some_and(|it| it.file == change.file && it.scope == change.scope && sides(it) == sides(change));
    is_it.then(|| chosen.diff.clone())
}

/// Has the text of its change read.
fn read(cx: &mut Cx<'_>, client: ClientId) {
    let began = cx.unit();
    let Some((of, change)) = cx.model.workspace.chosen.get(&client).and_then(|it| Some((it.of.clone(), it.change.clone()?))) else { return };
    let Ok((_, list)) = changes::listed(cx.model, &of) else { return };
    let Some(file) = list.find(&change.file, change.scope).cloned() else { return };
    let side = side(&file, list, change.staged);
    let now = if file.is_secret {
        Err(Diff::says("This file can hold a key or a password, so its text is never shown here."))
    } else if file.is_submodule {
        Err(Diff::says("This is a repository of its own. What is changed in it is shown there."))
    } else if file.is_binary {
        Err(Diff::says("This is a binary file: there is no text to compare."))
    } else {
        let begun = launch::git(cx).and_then(|git| cx.begin(on::work(Reads { git, of, file, side }), HasRead { client, change, began }));
        begun.map_err(|why| Diff::says(cx.see().refusal(why).message()))
    };
    let chosen = cx.model.workspace.chosen.change(&client).expect("just seen");
    match now {
        Ok(()) => chosen.reads = Some(began),
        Err(diff) => (chosen.diff, chosen.reads) = (diff, None),
    }
}
#[derive(Debug, Clone, PartialEq)]
struct HasRead {
    client: ClientId,
    change: SelectedChange,
    began: UnitNo,
}
impl HasRead {
    fn is_wanted(&self, chosen: &Chosen) -> bool {
        chosen.change.as_ref() == Some(&self.change) && chosen.reads == Some(self.began)
    }
}
impl Step for HasRead {
    type Came = Diff;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Diff, Refusal>) -> Outcome<Done> {
        if let Some(chosen) = cx.model.workspace.chosen.change(&self.client).filter(|it| self.is_wanted(it)) {
            chosen.diff = came.unwrap_or_else(|why| Diff::says(why.message()));
            chosen.reads = None;
        }
        Ok(Done {}.into())
    }
}
impl Unasked for HasRead {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.workspace.chosen.get(&self.client).is_some_and(|it| self.is_wanted(it))
    }
}

#[derive(Debug, PartialEq)]
struct Reads {
    git: UsersGit,
    of: InCheckout,
    file: File,
    side: Side,
}
impl Work for Reads {
    type Made = Diff;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = WITHIN.saturating_add(AFTER);
    fn work(self, outside: &mut dyn Outside) -> Result<Diff, Refusal> {
        let git = &*outside.git(&self.git, WITHIN);
        let of = self.of.repository(outside, git)?;
        let raw = match self.side {
            Side::New => new(outside, &self.of.top, &self.file)?,
            side => hunks(git, &of, &self.file, &side)?,
        };
        let raw = match raw {
            Some(raw) if raw.is_empty() => return Ok(self.file.without_hunks()),
            Some(raw) => raw,
            None => return Ok(Diff::says("This change is too large to show.")),
        };
        let is_cut = raw.len() > SHOWN_MAX;
        let end = if is_cut { raw[..SHOWN_MAX].iter().rposition(|byte| *byte == b'\n').map_or(SHOWN_MAX, |at| at + 1) } else { raw.len() };
        let text = secrets::hidden(&String::from_utf8_lossy(&raw[..end])).into();
        let note = is_cut.then(|| Line::cleaned("This is only the beginning. Open the file to see more."));
        Ok(Diff { raw: raw[..end].into(), text, note })
    }
}
impl File {
    fn without_hunks(&self) -> Diff {
        Diff::says(&match (&self.from, self.state) {
            (Some(from), _) => format!("Renamed from {from}. Its text is the same."),
            (_, GitState::Untracked) => "This new file is empty.".into(),
            _ => "Its text is the same: only its kind or its permissions changed.".into(),
        })
    }
}
/// What git says of a file, from the first hunk on: empty if there is none. `None`: it is too much.
pub fn hunks(git: &dyn Git, of: &Repository, file: &File, side: &Side) -> Result<Option<Vec<u8>>, Refusal> {
    let mut args = vec!["--no-color", "-M", "--unified=3"];
    match side {
        Side::Committed(base) => args.extend([base, "HEAD"]),
        Side::Staged => args.push("--cached"),
        Side::Unstaged | Side::New => {}
    }
    args.extend(["--", &file.path]);
    args.extend(file.from.as_deref());
    let answer = git.ask(of, &Ask::new(Look::Diff, args), READ_MAX)?;
    match answer.code {
        // (that of a conflict begins with one more `@`)
        Some(0) => {
            let start = answer.out.windows(3).position(|it| it == b"\n@@").map_or(answer.out.len(), |at| at + 1);
            Ok(Some(answer.out[start..].into()))
        }
        Some(_) => Err(Refusal::new(ErrorCode::ProgramFailed, format!("Git couldn't compare {}.", file.path))),
        None => Ok(None),
    }
}
/// A file that git doesn't have, as if it were added.
fn new(outside: &mut dyn Outside, top: &Place, file: &File) -> Result<Option<Vec<u8>>, Refusal> {
    let gone = || Refusal::new(ErrorCode::NotFound, format!("{} isn't there any more.", file.path));
    let (place, files) = (top.inside(&file.path).ok_or_else(gone)?, outside.files());
    let Found { is: Some(is), .. } = files.at(&place, Last::Itself)? else { return Err(gone()) };
    if is.kind != Kind::File {
        return Err(Refusal::new(ErrorCode::NotReadable, format!("{} is no file.", file.path)));
    }
    if is.size > READ_MAX as u64 {
        return Ok(None);
    }
    let read = files.read(&place, READ_MAX, Over::Refuse)?;
    if read.is.is.id != is.id || read.is.at != place {
        return Err(gone());
    }
    let text = String::from_utf8_lossy(&read.bytes);
    let lines: Vec<_> = text.lines().collect();
    if lines.is_empty() {
        return Ok(Some(vec![]));
    }
    let lines_of = lines.iter().map(|line| format!("+{line}\n")).collect::<String>();
    Ok(Some(format!("@@ -0,0 +1,{} @@ new file\n{lines_of}", lines.len()).into()))
}
