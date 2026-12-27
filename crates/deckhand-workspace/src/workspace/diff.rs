//! The change that a client looks at, and its text. It lies with that client alone, and goes with it.
//!
//! What a worker read counts only if the client still looks at that very change, and no newer one is on its way. A new choice takes the
//! old text away at once. After each look at the checkout the text is read again, and the choice goes along: to the same file in another
//! state, or if it is gone, to the first one there is.

use std::{fmt, sync::Arc, time::Duration};

use deckhand_files::secrets;
use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::Done,
        files::{ChangeScope, ChangedFile, GitState, SelectedChange, Staged},
    },
    error::{ErrorCode, Refusal},
    id::ClientId,
    view::{DiffView, FileTreeView, ViewName},
};

use super::Workspace;
use super::changes::{self, File, InCheckout, List, Part};
use crate::{
    engine::{
        Cx, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{Found, Kind, Last, Over},
            git::{AFTER, Ask, Git, Look, Repository},
        },
        links::Link,
        on,
    },
    launch::{self, UsersGit},
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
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
    who: Caller,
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
    note: Option<Words>,
}
/// (without the text: this ends in logs)
impl fmt::Debug for Diff {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Diff({} bytes)", self.raw.len())
    }
}
impl Diff {
    fn says(note: &str) -> Self {
        Self { note: Some(Words::new(note)), ..Self::default() }
    }
}
impl Chosen {
    pub fn in_file_tree(&self, see: &See<'_>, part: &Part, view: &mut FileTreeView) {
        let own = |it: &SelectedChange| Some(SelectedChange { file: ChangedFile { path: part.own(&it.file.path)?.into(), state: it.file.state }, ..it.clone() });
        let Diff { text, note, .. } = &self.diff;
        view.selected = self.change.as_ref().and_then(own);
        view.diff = view.selected.as_ref().map(|_| DiffView { text: text.to_string(), loading: self.reads.is_some(), note: note.as_ref().map(|note| see.line(note)) });
    }
}

/// Some client shows this checkout's changes now. One that is away, or has the panel closed, doesn't.
pub fn is_looked_at(model: &Model, top: &Place) -> bool {
    let shows = |link: &Link| link.views.contains(&ViewName::FileTree) && link.client().and_then(|client| model[Workspace].chosen.get(&client)).is_some_and(|it| it.of.top == *top);
    model.engine.links().any(|(_, link)| shows(link))
}
/// Somebody came, went, or shows something else than before: a choice goes with its client, and what is shown now is as it is now.
pub fn settle(cx: &mut Cx<'_>) {
    let here: Vec<_> = cx.model.engine.links().filter_map(|(_, link)| link.client()).collect();
    cx.model[Workspace].chosen.remove_each(|client, _| !here.contains(client));
    let shown: Vec<_> = cx.model[Workspace].chosen.iter().filter(|(_, it)| is_looked_at(cx.model, &it.of.top)).map(|(_, it)| it.of.clone()).collect();
    for of in shown {
        if !cx.model[Workspace].changes.get(&of.top).is_some_and(|known| known.is_new(cx)) {
            changes::want(cx, &of);
        }
    }
}
/// No tab shows this checkout's changes any more.
pub fn let_go(cx: &mut Cx<'_>, top: &Place) {
    cx.model[Workspace].chosen.remove_each(|_, chosen| chosen.of.top == *top);
}
/// This client has a checkout's changes in front of it from now on, and wants to see that of this file, or else the first one.
pub fn looks_at(cx: &mut Cx<'_>, of: &InCheckout, file: Option<String>) {
    // (what an agent opens is read, too: it asks for the list next)
    changes::want(cx, of);
    let Some(client) = cx.client().filter(|_| cx.caller.is_user()) else { return };
    let is_there = cx.model[Workspace].chosen.get(&client).is_some_and(|it| it.of.top == of.top);
    if !is_there || file.is_some() {
        cx.model[Workspace].chosen.insert(client, Chosen { of: of.clone(), wish: file, who: cx.caller.clone(), change: None, diff: Diff::default(), reads: None });
    }
}
/// The user chooses a change that is listed. (Their view has it before they have the answer.)
pub fn select(cx: &mut Cx<'_>, of: &InCheckout, change: SelectedChange) -> Outcome<Done> {
    let client = cx.client().ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Only a window or a browser shows a change."))?;
    let (part, (_, list)) = (Part::of(cx.model, cx.caller, of)?, changes::listed(cx.model, of)?);
    let change = SelectedChange { file: part.meant(&change.file), ..change };
    if list.find(&change.file, change.scope).is_none_or(|it| part.path(it).is_none()) {
        return Err(Refusal::new(ErrorCode::Stale, format!("{} isn't among the changes any more.", change.file.path)));
    }
    let is_same = |it: &Chosen| it.of == *of && it.change.as_ref() == Some(&change);
    if !cx.model[Workspace].chosen.get(&client).is_some_and(is_same) {
        cx.model[Workspace].chosen.insert(client, Chosen { of: of.clone(), wish: None, who: cx.caller.clone(), change: Some(change), diff: Diff::default(), reads: None });
    }
    read(cx, client);
    Ok(Done {}.into())
}
/// A new list of this checkout is there.
pub fn follow(cx: &mut Cx<'_>, top: &Place) {
    let Some(list) = cx.model[Workspace].changes.get(top).and_then(|known| known.list.clone()) else { return };
    let clients: Vec<_> = cx.model[Workspace].chosen.iter().filter(|(_, it)| it.of.top == *top).map(|(client, _)| *client).collect();
    for client in clients {
        let part = cx.model[Workspace].chosen.get(&client).and_then(|it| Part::of(cx.model, &it.who, &it.of).ok());
        let chosen = cx.model[Workspace].chosen.change(&client).expect("just seen");
        let now = part.and_then(|part| chosen.goes_to(&list, &part));
        let path = |it: &Option<SelectedChange>| it.as_ref().map(|it| it.file.path.clone());
        if path(&now) != path(&chosen.change) {
            chosen.diff = Diff::default();
        }
        chosen.change = now;
        chosen.wish = None;
        read(cx, client);
    }
}
impl Chosen {
    fn goes_to(&self, list: &List, part: &Part) -> Option<SelectedChange> {
        let may = || list.files.iter().filter(|it| part.path(it).is_some());
        let is = |it: &File, staged| SelectedChange { file: it.is(), scope: it.scope, staged };
        match &self.change {
            Some(was) => {
                let same = |it: &&File| it.path == was.file.path && it.scope == was.scope;
                let found = may().filter(same).min_by_key(|it| it.state != was.file.state);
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
    let chosen = cx.model[Workspace].chosen.get(&cx.client()?)?;
    let (_, list) = changes::listed(cx.model, of).ok()?;
    let sides = |it: &SelectedChange| Some(side(list.find(&it.file, it.scope)?, list, it.staged));
    let is_it = chosen.of == *of && chosen.change.as_ref().is_some_and(|it| it.file == change.file && it.scope == change.scope && sides(it) == sides(change));
    is_it.then(|| chosen.diff.clone())
}

/// Has the text of its change read.
fn read(cx: &mut Cx<'_>, client: ClientId) {
    let began = cx.unit();
    let Some((of, change)) = cx.model[Workspace].chosen.get(&client).and_then(|it| Some((it.of.clone(), it.change.clone()?))) else { return };
    let Ok((_, list)) = changes::listed(cx.model, &of) else { return };
    let Some(file) = list.find(&change.file, change.scope).cloned() else { return };
    let side = side(&file, list, change.staged);
    let now = if file.is_secret {
        Err(Diff::says("This file can hold a key or a password, so its text is never shown here."))
    } else if file.is_submodule && file.says.is_empty() {
        Err(Diff::says("This is a repository of its own. What is changed in it is shown there."))
    } else if file.is_binary {
        Err(Diff::says("This is a binary file: there is no text to compare."))
    } else {
        let begun = launch::git(cx).and_then(|git| cx.begin(on::work(Reads { git, of, file, side }), HasRead { client, change, began }));
        begun.map_err(|why| Diff::says(why.message()))
    };
    let chosen = cx.model[Workspace].chosen.change(&client).expect("just seen");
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
        if let Some(chosen) = cx.model[Workspace].chosen.change(&self.client).filter(|it| self.is_wanted(it)) {
            chosen.diff = came.unwrap_or_else(|why| Diff::says(why.message()));
            chosen.reads = None;
        }
        Ok(Done {}.into())
    }
}
impl Unasked for HasRead {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Workspace].chosen.get(&self.client).is_some_and(|it| self.is_wanted(it))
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
            Some(raw) if raw.is_empty() => return Ok(without_hunks(&self.file)),
            Some(raw) => raw,
            None => return Ok(Diff::says("This change is too large to show.")),
        };
        // Of a longer one the hunks that are shown whole can be staged. A secret is hidden before anything is cut
        let starts = starts(&raw);
        let whole = if raw.len() <= SHOWN_MAX { starts.len() } else { starts.iter().filter(|at| **at <= SHOWN_MAX).count() - 1 };
        let end = starts.get(whole).copied().unwrap_or(raw.len());
        let mut text = secrets::hidden(&String::from_utf8_lossy(&raw[..raw.len().min(secrets::MOST)])).into_owned();
        let note = (whole < starts.len())
            .then(|| Words::new("This is only the beginning, up to a change that is too long to show. Open the file to see more, and stage all of it, or that part in a terminal."));
        if note.is_some() {
            let cut = self::starts(text.as_bytes()).get(whole).copied().filter(|at| (1..=SHOWN_MAX).contains(at));
            text.truncate(cut.unwrap_or_else(|| text.floor_char_boundary(SHOWN_MAX)));
        }
        Ok(Diff { raw: raw[..end].into(), text: text.into(), note })
    }
}
/// Where each hunk begins, also in a conflict's diff, which has one more `@`. (Every line of a text begins with a sign of its own.)
fn starts(raw: &[u8]) -> Vec<usize> {
    (0..raw.len()).filter(|at| raw[*at..].starts_with(b"@@") && (*at == 0 || raw[at - 1] == b'\n')).collect()
}
/// Each hunk of a file with all of its lines.
pub fn split(raw: &[u8]) -> Vec<&[u8]> {
    let starts = starts(raw);
    starts.iter().enumerate().map(|(i, at)| &raw[*at..starts.get(i + 1).copied().unwrap_or(raw.len())]).collect()
}
fn without_hunks(it: &File) -> Diff {
    Diff::says(match (&it.from, it.state) {
        (Some(_), _) => "It was only renamed. Its text is the same.",
        (_, GitState::Untracked) => "This new file is empty.",
        _ => "Its text is the same: only its kind or its permissions changed.",
    })
}
/// What git says of a file, from the first hunk on: empty if there is none. `None`: it is too much.
pub fn hunks(git: &dyn Git, of: &Repository, file: &File, side: &Side) -> Result<Option<Vec<u8>>, Refusal> {
    let mut args = vec!["--no-color", "-M", "--unified=3"];
    args.extend(match side {
        Side::Committed(base) => vec![&**base, "HEAD"],
        Side::Staged => vec!["--cached"],
        Side::Unstaged | Side::New => vec![],
    });
    // (what isn't staged of one whose new name is staged is a change like any other. And at the old name there can be another file)
    let from = file.from.as_deref().filter(|_| *side != Side::Unstaged || file.work == 'R');
    args.extend(from.map(|_| "--diff-filter=R"));
    args.extend(["--", &file.path]);
    args.extend(from);
    let answer = git.ask(of, &Ask::new(Look::Diff, args), READ_MAX)?;
    match answer.code {
        // (that of a conflict begins with one more `@`)
        Some(0) => {
            let find = |text: &[u8], what: &[u8]| text.windows(what.len()).position(|it| it == what);
            // (of another kind of file git tells twice: how the one goes, and how the other comes)
            let text = &answer.out[..find(&answer.out, b"\ndiff --git ").map_or(answer.out.len(), |at| at + 1)];
            Ok(Some(find(text, b"\n@@").map_or(vec![], |at| text[at + 1..].into())))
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
    let hunk = || format!("@@ -0,0 +1,{} @@ new file\n{}", lines.len(), lines.iter().map(|line| format!("+{line}\n")).collect::<String>());
    Ok(Some(if lines.is_empty() { vec![] } else { hunk().into() }))
}
