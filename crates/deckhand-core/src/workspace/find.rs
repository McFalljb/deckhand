//! Finding files by their names, and what they say. Both go over the same files ([`gather`]): those of a repository that git doesn't ignore,
//! or else what lies in the folder.
//!
//! A tree has a **hunt** of each kind, at most: its filter, and the search in it. What is wanted is worked out from what its viewer does with
//! it ([`settle`]), and a hunt for anything else goes. So an answer that comes too late finds none that it is of.
//!
//! **First who may, then how many.** A worker knows for whom it looks, and leaves out what they may not be told before it counts anything. A
//! script can read what the window's filter found: so it is said of each hit whether everybody is told of it, and there are enough of those.
//!
//! **A search goes on in steps.** One job finds the files. Then one after the other reads a few, and what it found shows.

use std::{borrow::Cow, cmp::Reverse, sync::Arc, time::Duration};

use deckhand_files::{acts::Over, credentials::is_secret_name, read::is_text, secrets};
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::Done,
        files::{EntryKind, FileFind, FileFindReply, FileSearch},
    },
    error::{ErrorCode, Refusal},
    text::{Line, Text},
    view::{SearchHit, SearchView},
};

use super::{
    Bounds, For, Workspace, bounds, checkouts, git,
    listing::{GIT_WAIT, some},
    reach,
    roots::{is_here, tells},
    tree::{self, Sent, Viewer},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{DEPTH_MAX, Files, Found, Id, Inside, Kind, Last, Reach, SignIn},
            git::{Ask, Look},
        },
        on,
    },
    launch::{self, UsersGit},
    model::place::{Place, Words},
    views::See,
};

/// (v1: `FILES_FILTER_MAX`, `FIND_FILES_MAX`)
pub const FOUND_MAX: usize = 500;
const FOUND_USUAL: usize = 100;
/// So many others are counted.
const OTHERS_MAX: usize = 1_000;
/// (v1: `FILE_LIST_MAX`) Only where git doesn't say which files there are.
const WALK_MAX: usize = 50_000;
const GIT_SAYS_MAX: usize = 16 << 20;
const HITS_MAX: usize = 200;
const HIT_TEXT_MAX: usize = 320;
const SEARCHED_BYTES_MAX: usize = 1 << 20;
/// Of one step of a search.
const STEP_BYTES_MAX: usize = 32 << 20;
const STEP_FILES_MAX: usize = 1_000;

/// What somebody looks for.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum What {
    Names,
    Texts,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Hunt {
    root: Place,
    text: String,
    /// `None`: it is over.
    sent: Option<Sent>,
    pub found: Arc<Hits>,
    /// Where a search goes on.
    left: Option<Left>,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hits {
    /// More than are shown, if there are more.
    hits: Vec<Hit>,
    /// Why there can be some that nobody saw, and whether everybody may be told of that.
    problem: Option<(Words, bool)>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// From the root.
    pub way: String,
    pub kind: EntryKind,
    /// Whoever gets at the root is told of it. If not, only whoever sits here.
    for_all: bool,
    /// Where the text is, and the line that has it.
    line: Option<(u32, String)>,
}
/// The files that a search has yet to read, from this one on.
#[derive(Clone, PartialEq)]
struct Left {
    root: Option<Id>,
    files: Arc<[String]>,
    from: usize,
}
/// (their names would end in the logs)
impl std::fmt::Debug for Left {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Left({} of {})", self.from, self.files.len())
    }
}
impl Hits {
    fn failed(why: &Refusal) -> Self {
        Self { hits: vec![], problem: Some((Words::new(why.message()), true)) }
    }
    /// What a reader is told of them, and why there can be more.
    pub fn told(&self, see: &See<'_>) -> (Vec<&Hit>, Option<Line>) {
        let may = |for_all| for_all || is_here(see.who);
        (self.hits.iter().filter(|hit| may(hit.for_all)).collect(), self.problem.as_ref().filter(|it| may(it.1)).map(|(why, _)| see.line(why)))
    }
}
impl Hunt {
    pub fn is_over(&self) -> bool {
        self.sent.is_none()
    }
}

// ---- whose hunts there are

/// `wanted`: by tree, what is looked for at which root.
pub fn settle(cx: &mut Cx<'_>, wanted: Vec<((Viewer, What), (Place, String))>) {
    let hunts = &mut cx.model[Workspace].hunts;
    hunts.remove_each(|key, _| !wanted.iter().any(|(other, _)| other == key));
    for (key, (root, text)) in wanted {
        let before = hunts.get(&key);
        if before.is_none_or(|it| (&it.root, &it.text) != (&root, &text)) {
            // (while somebody types, what was found so far stays until there is something else)
            let found = before.filter(|it| it.root == root && key.1 == What::Names).map_or(Arc::default(), |it| it.found.clone());
            hunts.insert(key, Hunt { root, text, sent: Some(Sent::default()), found, left: None });
        }
    }
    begin(cx);
}
/// Files came or went. (A search is of the moment in which somebody asked for it.)
pub fn again(cx: &mut Cx<'_>, which: impl Fn(&Place) -> bool) {
    let now = cx.unit();
    cx.model[Workspace].hunts.change_each(|(_, what), it| {
        if *what == What::Names && which(&it.root) {
            it.sent = Some(it.sent.unwrap_or_default().again(now));
        }
    });
    begin(cx);
}
/// (without room it waits on)
pub fn begin(cx: &mut Cx<'_>) {
    let hunts = cx.model[Workspace].hunts.iter().filter(|(_, it)| it.sent.is_some_and(Sent::waits));
    for (key, hunt) in hunts.map(|(key, it)| (key.clone(), it.clone())).collect::<Vec<_>>() {
        let (began, git, text) = (cx.unit(), launch::git(cx).ok(), hunt.text);
        let step = Hunted { key: key.clone(), began };
        let what = if key.1 == What::Names { For::List } else { For::Read };
        let begins = bounds(cx.model, &tree::caller(&key.0), &hunt.root, what).map(|bounds| match (key.1, hunt.left) {
            (what, None) => cx.begin(on::work(Finds { bounds, git, in_tree: true, text: (what == What::Names).then_some(text) }), step),
            (_, Some(left)) => cx.begin(on::work(Searches { bounds, text, left, most: HITS_MAX + 1 - hunt.found.hits.len() }), step),
        });
        let it = cx.model[Workspace].hunts.change(&key).expect("it is there");
        match begins {
            Ok(Ok(())) => it.sent = Some(Sent::at(began)),
            Ok(Err(_)) => {}
            Err(why) => (it.sent, it.left, it.found) = (None, None, Hits::failed(&why).into()),
        }
    }
}
pub fn waits(it: &super::Workspace) -> bool {
    it.hunts.iter().any(|(_, it)| it.sent.is_some_and(Sent::waits))
}
#[derive(Debug, Clone, PartialEq)]
struct Hunted {
    key: (Viewer, What),
    began: UnitNo,
}
impl Step for Hunted {
    type Came = Came;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Came, Refusal>) -> Outcome<Done> {
        if let Some(it) = cx.model[Workspace].hunts.change(&self.key)
            && let Some(sent) = it.sent.filter(|sent| sent.began == Some(self.began))
        {
            let came = came.unwrap_or_else(|why| Came { found: Hits::failed(&why), left: None });
            if self.key.1 == What::Texts {
                let found = Arc::make_mut(&mut it.found);
                found.hits.extend(came.found.hits);
                found.problem = came.found.problem.or(found.problem.take());
            } else {
                it.found = came.found.into();
            }
            it.left = came.left;
            it.sent = (sent.again || it.left.is_some()).then(Sent::default);
        }
        begin(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Hunted {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Workspace].hunts.get(&self.key).is_some_and(|it| it.sent.is_some_and(|sent| sent.began == Some(self.began)))
    }
}

// ---- a worker

/// What a job brings, and where the next one goes on.
#[derive(Debug, Clone, PartialEq)]
struct Came {
    found: Hits,
    left: Option<Left>,
}
/// `in_tree`: for a tree at this root, and not for somebody who named the folder. `text`: what their names have in them. Without it they are
/// for a search.
#[derive(Debug, Clone, PartialEq)]
struct Finds {
    bounds: Bounds,
    git: Option<UsersGit>,
    in_tree: bool,
    text: Option<String>,
}
impl Work for Finds {
    type Made = Came;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(40);
    fn work(self, outside: &mut dyn Outside) -> Result<Came, Refusal> {
        let (root, for_all) = if self.in_tree { self.bounds.look_in_tree(outside.files())? } else { (self.bounds.look(outside.files())?, true) };
        let (files, problem) = gather(outside, self.git.as_ref(), &root.real)?;
        let problem = problem.map(|(why, it)| (why, it && for_all));
        let (hits, left) = match self.text {
            Some(text) => (names(outside, (&self.bounds, for_all), &root.real, files, &text)?, None),
            None => (vec![], Some(Left { root: root.is.map(|it| it.id), files: files.into(), from: 0 })),
        };
        Ok(Came { found: Hits { hits, problem }, left })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Searches {
    bounds: Bounds,
    text: String,
    left: Left,
    most: usize,
}
impl Work for Searches {
    type Made = Came;
    const POOL: Pool = Pool::Index;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    /// Every line that has this text, exactly as it is written.
    fn work(self, outside: &mut dyn Outside) -> Result<Came, Refusal> {
        let Self { bounds, text, mut left, most } = self;
        let (root, _) = bounds.look_in_tree(outside.files())?;
        if root.is.map(|it| it.id) != left.root {
            return Err(Refusal::new(ErrorCode::Stale, "Another folder is in its place now. Search again."));
        }
        let (mut hits, mut problem, mut bytes) = (vec![], None, 0);
        let until = left.files.len().min(left.from + STEP_FILES_MAX);
        while left.from < until && hits.len() < most && bytes < STEP_BYTES_MAX {
            goes_on(outside)?;
            let way = &left.files[left.from];
            left.from += 1;
            let files = outside.files();
            let Some(at) = root.real.inside(way).filter(|at| !is_secret_name(at.name()) && !files.is_secret(at)) else { continue };
            let read = files.read(&at, SEARCHED_BYTES_MAX, Over::Refuse);
            if read.as_ref().is_err_and(|why| why.code() == ErrorCode::NoAccess) && is_told(files, &at, bounds.is_here()) {
                problem = Some((Words::new("Not every file here can be read."), true));
            }
            let Ok(read) = read else { continue };
            bytes += read.bytes.len();
            // (a link in the way leads to another file, which counts where it is)
            if read.is.at != at || bounds.judge(files, &Found { real: read.is.at, is: Some(read.is.is) }).is_err() || !is_text(&read.bytes) {
                continue;
            }
            let all = String::from_utf8_lossy(&read.bytes);
            // (nobody finds out by searching what is hidden from them)
            let shown = |line| if bounds.is_here() { Cow::from(line) } else { secrets::hidden(line) };
            let lines = all.lines().enumerate().filter(|(_, line)| line.contains(&text)).map(|(n, line)| (n as u32 + 1, shown(line)));
            let found = lines.filter(|(_, line)| line.contains(&text)).map(|(n, line)| (n, line[..line.floor_char_boundary(HIT_TEXT_MAX)].into()));
            hits.extend(found.take(most - hits.len()).map(|line| Hit { way: way.clone(), kind: EntryKind::File, for_all: true, line: Some(line) }));
        }
        let is_over = hits.len() == most || left.from == left.files.len();
        Ok(Came { found: Hits { hits, problem }, left: (!is_over).then_some(left) })
    }
}
fn goes_on(outside: &dyn Outside) -> Result<(), Refusal> {
    if outside.cancelled() { Err(Refusal::new(ErrorCode::Cancelled, "It was stopped.")) } else { Ok(()) }
}
/// Whether a reader is told that this is there.
fn is_told(files: &mut dyn Files, at: &Place, here: bool) -> bool {
    files.at(at, Last::Itself).is_ok_and(|it| it.is.is_some_and(|is| tells(here, at, &it.real, is.sign_in)))
}
/// The ways of the files in a folder, and why there can be others.
type Gathered = (Vec<String>, Option<(Words, bool)>);
fn gather(outside: &mut dyn Outside, users: Option<&UsersGit>, root: &Place) -> Result<Gathered, Refusal> {
    let cannot = |for_all| (Words::new("A folder in here can't be read."), for_all);
    let too_many = || (Words::new("There are too many files here to look at all of them."), true);
    let top = git::belongs(outside.files(), root)?.map(|(top, _)| top);
    if let Some((top, users)) = top.zip(users) {
        let within = top.way_to(root).unwrap_or_default().to_owned();
        let only = format!("./{within}");
        let ask = Ask::new(Look::LsFiles, ["-z", "--cached", "--others", "--exclude-standard", "--", &only]);
        let git = outside.git(users, GIT_WAIT);
        if let Some(said) = git.find(&top)?.and_then(|it| git.ask(&it.repository, &ask, GIT_SAYS_MAX).ok()).filter(|said| matches!(said.code, Some(0) | None)) {
            // (cut off, the last one can be the half of a name)
            let whole = &said.out[..said.out.iter().rposition(|byte| *byte == 0).unwrap_or(0)];
            let ways = whole.split(|byte| *byte == 0).filter_map(|way| std::str::from_utf8(way).ok()?.strip_prefix(&*within));
            let mut ways: Vec<_> = ways.map(|way| way.trim_start_matches('/')).filter(|way| !way.is_empty()).map(String::from).collect();
            // (one with a conflict is there for each side)
            ways.dedup();
            // ("could not open directory 'locked/'")
            let unread = said.errors.lines().filter_map(|line| top.inside(line.split('\'').nth(1)?));
            let unread = unread.map(|at| is_told(outside.files(), &at, false)).max().map(cannot);
            return Ok((ways, if said.code.is_none() { Some(too_many()) } else { unread }));
        }
    }
    let is_in = |name: &str| !name.starts_with('.') && name != "node_modules";
    let enters = |way: &crate::model::place::Way| way.path().file_name().is_some_and(|name| is_in(&name.to_string_lossy()));
    let list = outside.files().list(root, &Reach { entries: WALK_MAX, depth: DEPTH_MAX, enters: &enters })?;
    let unread = list.entries.iter().filter(|it| it.inside == Some(Inside::Unreadable)).map(|it| tells(false, root, root, it.is.sign_in)).max().map(cannot);
    let files = list.entries.iter().filter(|it| it.is.kind != Kind::Folder).filter_map(|it| it.way.path().to_str());
    let files = files.filter(|way| !way.rsplit('/').next().is_some_and(|name| name.starts_with('.')));
    Ok((files.map(String::from).collect(), if list.entries.len() < WALK_MAX { unread } else { Some(too_many()) }))
}
/// The files that fit every word, the best first. What isn't there any more, or is a sign-in, doesn't count. Of those that not everybody is
/// told of there are enough, too.
fn names(outside: &mut dyn Outside, (bounds, all): (&Bounds, bool), root: &Place, ways: Vec<String>, query: &str) -> Result<Vec<Hit>, Refusal> {
    let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut fit: Vec<_> = ways.into_iter().filter_map(|way| Some((score(&words, &way)?, way))).collect();
    fit.sort_by_key(|(score, _)| Reverse(*score));
    let (mut hits, mut for_everybody) = (vec![], 0);
    for (_, way) in fit {
        goes_on(outside)?;
        let Some(at) = root.inside(&way) else { continue };
        let Ok(Found { real, is: Some(is) }) = outside.files().at(&at, Last::Itself) else { continue };
        let for_all = all && tells(false, &at, &real, is.sign_in);
        if is.kind == Kind::Folder || is.sign_in == SignIn::Is || !(for_all || bounds.is_here() && hits.len() - for_everybody < FOUND_MAX + OTHERS_MAX) {
            continue;
        }
        let kind = if is.kind == Kind::Link { EntryKind::Link } else { EntryKind::File };
        hits.push(Hit { way, kind, for_all, line: None });
        for_everybody += usize::from(for_all);
        if for_everybody == FOUND_MAX + OTHERS_MAX {
            break;
        }
    }
    Ok(hits)
}

/// How well a file fits these words, all in small letters. A word in its name counts twice. `None`: one of them isn't there.
fn score(words: &[String], way: &str) -> Option<usize> {
    let way = way.to_lowercase();
    let name = way.rsplit('/').next().unwrap_or(&way);
    words.iter().map(|word| score_word(word, name).map(|it| 2 * it).or_else(|| score_word(word, &way))).sum()
}
/// The letters of a word come in this order. A run of them counts more, and where a word begins. (v1: `fuzzy_score`)
fn score_word(word: &str, text: &str) -> Option<usize> {
    let begins = |at: usize| !text[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    let mut whole = text.match_indices(word).map(|(at, _)| at).peekable();
    if let Some(first) = whole.peek().copied() {
        let at = whole.find(|at| begins(*at)).unwrap_or(first);
        return Some(10 * word.chars().count() + if at == 0 { 30 } else { 0 } + if begins(at) { 15 } else { 0 });
    }
    let (mut score, mut run, mut letters) = (0, false, word.chars().peekable());
    for (at, letter) in text.char_indices() {
        let Some(next) = letters.peek() else { break };
        let is_it = *next == letter;
        if is_it {
            score += 1 + if begins(at) { 6 } else { 0 } + if run { 4 } else { 0 };
            letters.next();
        }
        run = is_it;
    }
    letters.next().is_none().then_some(score)
}

// ---- commands

/// The folder that is looked in: the one that is named, or that of the caller's own session, or else what their tree shows.
fn root(cx: &Cx<'_>, ask: &FileFind) -> Result<Place, Refusal> {
    if let Some(root) = &ask.root {
        return cx.place(root, checkouts::usual_base(cx).as_ref());
    }
    let shown = || tree::root(cx.model, cx.caller).map(|(_, root)| root.clone());
    checkouts::own_base(cx).or_else(shown).ok_or_else(tree::no_project)
}
impl Handle<Workspace> for FileFind {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        reach(cx.model, cx.caller, &root(cx, self)?, For::List).map(|it| Target::new(it.at, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<FileFindReply> {
        let root = root(cx, &self)?;
        let text = self.query.as_str().trim().to_owned();
        if text.is_empty() {
            return Err(Refusal::new(ErrorCode::BadArguments, "Say what the name of the file has in it."));
        }
        let most = self.limit.map_or(FOUND_USUAL, |most| most.get() as usize).min(FOUND_MAX);
        let bounds = bounds(cx.model, cx.caller, &root, For::List)?;
        cx.wait(on::work(Finds { bounds, git: launch::git(cx).ok(), in_tree: false, text: Some(text) }), Answers { root, most })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Answers {
    root: Place,
    most: usize,
}
impl Step for Answers {
    type Came = Came;
    type Reply = FileFindReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Came, Refusal>) -> Outcome<FileFindReply> {
        let (found, see) = (came?.found, cx.see());
        let (hits, problem) = found.told(&see);
        let more = some(hits.len().saturating_sub(self.most)).unwrap_or_default();
        let paths = hits.iter().take(self.most).map(|hit| hit.way.clone()).collect();
        Ok(FileFindReply { root: see.file(&self.root), paths, more, loading: false, problem }.into())
    }
}
impl Handle<Workspace> for FileSearch {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let root = tree::root(cx.model, cx.caller).ok_or_else(tree::no_project)?.1.clone();
        if !self.text.as_str().is_empty() {
            reach(cx.model, cx.caller, &root, For::Read)?;
            if root.folder().is_none() || cx.model.engine.homes().contains(&Some(&root)) {
                return Err(Refusal::new(ErrorCode::BadArguments, "Select a project folder. This one is too wide to search in."));
            }
        }
        tree::searches(cx, self.text.as_str())
    }
}

/// Only for whoever searched: no plugin, script or agent is told what the user looks for.
pub fn view(see: &See<'_>, viewer: &Viewer) -> Option<SearchView> {
    let hunt = see.model[Workspace].hunts.get(&(viewer.clone(), What::Texts)).filter(|_| see.who.is_user())?;
    let (hits, problem) = hunt.found.told(see);
    let more = some(hits.len().saturating_sub(HITS_MAX)).unwrap_or_default();
    let hit = |hit: &Hit| hit.line.as_ref().map(|(line, text)| SearchHit { path: hit.way.clone(), line: *line, text: text.clone() });
    Some(SearchView { text: Text::new(&*hunt.text).expect("it came as one"), loading: !hunt.is_over(), hits: hits.into_iter().take(HITS_MAX).filter_map(hit).collect(), more, problem })
}
