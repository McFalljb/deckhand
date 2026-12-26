//! Finding files by their names, and what they say. Both go over the same files ([`gather`]): those of a repository that git doesn't ignore,
//! or else what lies in the folder.
//!
//! A tree has a **hunt** of each kind, at most: its filter, and the search in it. What is wanted is worked out from what its viewer does with
//! it ([`settle`]), and a hunt for anything else goes. So an answer that comes too late finds none that it is of.

use std::{cmp::Reverse, sync::Arc, time::Duration};

use deckhand_files::acts::Over;
use deckhand_protocol::{
    authority::{Is, Target},
    command::{
        desk::Done,
        files::{EntryKind, FileFind, FileFindReply, FileSearch},
    },
    error::{ErrorCode, Refusal},
    number::Count,
    text::Line,
    view::{SearchHit, SearchView},
};

use super::{
    Bounds, For, bounds, git,
    listing::{GIT_WAIT, some},
    reach,
    tree::{self, Viewer},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked, UnitNo,
        io::{
            Effect, Outside, Pool, Work,
            files::{DEPTH_MAX, Files, Kind, Last, Reach, SignIn},
            git::{Ask, Look},
        },
        on,
    },
    launch::{self, UsersGit},
    model::place::{Place, Words},
    views::See,
};

/// (v1: `FILES_FILTER_MAX`, `FIND_FILES_MAX`)
const FOUND_MAX: usize = 500;
const FOUND_USUAL: usize = 100;
/// (v1: `FILE_LIST_MAX`) Only where git doesn't say which files there are.
const WALK_MAX: usize = 50_000;
const GIT_SAYS_MAX: usize = 16 << 20;
const HITS_MAX: usize = 200;
const HIT_TEXT_MAX: usize = 320;
const SEARCHED_BYTES_MAX: usize = 1 << 20;
/// Of all files together. Then a search ends with what it has.
const SEARCHED_IN_ALL_MAX: usize = 1 << 30;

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
    stands: Stands,
    hits: Arc<Hits>,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Stands {
    /// Nobody was sent yet.
    Waits,
    Runs {
        began: UnitNo,
        /// Something changed since.
        again: bool,
    },
    Done,
}
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Hits {
    pub hits: Vec<Hit>,
    /// At least so many others.
    more: usize,
    problem: Option<Words>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Hit {
    /// From the root.
    pub way: String,
    pub kind: EntryKind,
    /// It is in a place of sign-ins or an agent's own: only whoever sits here is told.
    pub guarded: bool,
    /// Where the text is, and the line that has it.
    line: Option<(u32, String)>,
}
impl Hunt {
    pub fn is_over(&self) -> bool {
        self.stands == Stands::Done
    }
    /// What this reader may be told of.
    pub fn hits(&self, see: &See<'_>) -> impl Iterator<Item = &Hit> + use<'_> {
        told(&self.hits, see.is_elsewhere())
    }
    pub fn lacks(&self, see: &See<'_>) -> (Option<Count>, Option<Line>) {
        (some(self.hits.more), self.hits.problem.as_ref().map(|why| see.line(why)))
    }
}
fn told(hits: &Hits, is_elsewhere: bool) -> impl Iterator<Item = &Hit> + use<'_> {
    hits.hits.iter().filter(move |hit| !(is_elsewhere && hit.guarded))
}

// ---- whose hunts there are

/// `wanted`: by tree, what is looked for at which root.
pub fn settle(cx: &mut Cx<'_>, wanted: Vec<((Viewer, What), (Place, String))>) {
    let hunts = &mut cx.model.workspace.hunts;
    hunts.remove_each(|key, _| !wanted.iter().any(|(other, _)| other == key));
    for (key, (root, text)) in wanted {
        let before = hunts.get(&key);
        if before.is_none_or(|it| (&it.root, &it.text) != (&root, &text)) {
            // (while somebody types, what was found so far stays until there is something else)
            let hits = before.filter(|it| it.root == root && key.1 == What::Names).map_or(Arc::default(), |it| it.hits.clone());
            hunts.insert(key, Hunt { root, text, stands: Stands::Waits, hits });
        }
    }
    begin(cx);
}
/// Files came or went. (A search is of the moment in which somebody asked for it.)
pub fn again(cx: &mut Cx<'_>, which: impl Fn(&Place) -> bool) {
    cx.model.workspace.hunts.change_each(|(_, what), it| {
        if *what == What::Names && which(&it.root) {
            it.stands = if let Stands::Runs { began, .. } = it.stands { Stands::Runs { began, again: true } } else { Stands::Waits };
        }
    });
    begin(cx);
}
pub fn begin(cx: &mut Cx<'_>) {
    let hunts = cx.model.workspace.hunts.iter().filter(|(_, it)| it.stands == Stands::Waits);
    let hunts: Vec<_> = hunts.map(|(key, it)| (key.clone(), it.root.clone(), it.text.clone())).collect();
    for (key, root, text) in hunts {
        let (began, git) = (cx.unit(), launch::git(cx).ok());
        let Ok(bounds) = bounds(cx.model, &tree::caller(&key.0), &root, For::List) else { continue };
        let step = Hunted { key: key.clone(), began };
        let has_begun = match key.1 {
            What::Names => cx.begin(on::work(Finds { bounds, git, text, most: FOUND_MAX }), step),
            What::Texts => cx.begin(on::work(Searches { bounds, git, text }), step),
        };
        if has_begun.is_ok() {
            cx.model.workspace.hunts.change(&key).expect("it is there").stands = Stands::Runs { began, again: false };
        }
    }
}
pub fn waits(it: &super::Workspace) -> bool {
    it.hunts.iter().any(|(_, it)| it.stands == Stands::Waits)
}
#[derive(Debug, Clone, PartialEq)]
struct Hunted {
    key: (Viewer, What),
    began: UnitNo,
}
impl Step for Hunted {
    type Came = Hits;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Hits, Refusal>) -> Outcome<Done> {
        if let Some(it) = cx.model.workspace.hunts.change(&self.key)
            && let Stands::Runs { began, again } = it.stands
            && began == self.began
        {
            it.hits = came.unwrap_or_else(|why| Hits { hits: vec![], more: 1, problem: Some(Words::new(why.message())) }).into();
            it.stands = if again { Stands::Waits } else { Stands::Done };
        }
        begin(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Hunted {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.workspace.hunts.get(&self.key).is_some_and(|it| matches!(it.stands, Stands::Runs { began, .. } if began == self.began))
    }
}

// ---- a worker

#[derive(Debug, Clone, PartialEq)]
struct Finds {
    bounds: Bounds,
    git: Option<UsersGit>,
    text: String,
    most: usize,
}
impl Work for Finds {
    type Made = Hits;
    const POOL: Pool = Pool::Git;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(40);
    fn work(self, outside: &mut dyn Outside) -> Result<Hits, Refusal> {
        let root = self.bounds.look(outside.files())?.real;
        let (files, is_all) = gather(outside, self.git.as_ref(), &root)?;
        Ok(names(outside.files(), &root, files, is_all, &self.text, self.most))
    }
}
/// It can take long, so it doesn't stand in the way of the other.
#[derive(Debug, Clone, PartialEq)]
struct Searches {
    bounds: Bounds,
    git: Option<UsersGit>,
    text: String,
}
impl Work for Searches {
    type Made = Hits;
    const POOL: Pool = Pool::Index;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Hits, Refusal> {
        let root = self.bounds.look(outside.files())?.real;
        let (files, is_all) = gather(outside, self.git.as_ref(), &root)?;
        texts(outside, &root, &files, is_all, &self.text)
    }
}
/// The ways of the files in a folder, and whether that is all of them.
fn gather(outside: &mut dyn Outside, users: Option<&UsersGit>, root: &Place) -> Result<(Vec<String>, bool), Refusal> {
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
            let ways = ways.map(|way| way.trim_start_matches('/')).filter(|way| !way.is_empty());
            return Ok((ways.map(String::from).collect(), said.code.is_some()));
        }
    }
    let is_in = |name: &str| !name.starts_with('.') && name != "node_modules";
    let enters = |way: &crate::model::place::Way| way.path().file_name().is_some_and(|name| is_in(&name.to_string_lossy()));
    let list = outside.files().list(root, &Reach { entries: WALK_MAX, depth: DEPTH_MAX, enters: &enters })?;
    let files = list.entries.iter().filter(|it| it.is.kind != Kind::Folder).filter_map(|it| it.way.path().to_str());
    let files = files.filter(|way| !way.rsplit('/').next().is_some_and(|name| name.starts_with('.')));
    Ok((files.map(String::from).collect(), list.entries.len() < WALK_MAX))
}
/// The files that fit every word, the best first. What isn't there any more, or is a sign-in, doesn't count.
fn names(files: &mut dyn Files, root: &Place, ways: Vec<String>, is_all: bool, query: &str, most: usize) -> Hits {
    let words: Vec<_> = query.split_whitespace().map(str::to_lowercase).collect();
    let mut fit: Vec<_> = ways.into_iter().filter_map(|way| Some((score(&words, &way)?, way))).collect();
    fit.sort_by_key(|(score, _)| Reverse(*score));
    let mut fit = fit.into_iter().map(|(_, way)| way);
    let mut hits = vec![];
    while hits.len() < most
        && let Some(way) = fit.next()
    {
        let Some(at) = root.inside(&way) else { continue };
        let Ok(Some(is)) = files.at(&at, Last::Itself).map(|it| it.is) else { continue };
        if is.kind == Kind::Folder || is.sign_in == SignIn::Is {
            continue;
        }
        let kind = if is.kind == Kind::Link { EntryKind::Link } else { EntryKind::File };
        hits.push(Hit { way, kind, guarded: matches!(is.sign_in, SignIn::Agents | SignIn::Holds), line: None });
    }
    Hits { hits, more: fit.count() + usize::from(!is_all), problem: None }
}
/// Every line that has this text, exactly as it is written.
fn texts(outside: &mut dyn Outside, root: &Place, ways: &[String], is_all: bool, text: &str) -> Result<Hits, Refusal> {
    let (mut hits, mut searched) = (vec![], 0);
    for way in ways {
        if outside.cancelled() {
            return Err(Refusal::new(ErrorCode::Cancelled, "The search was stopped."));
        }
        if hits.len() == HITS_MAX || searched > SEARCHED_IN_ALL_MAX {
            return Ok(Hits { hits, more: 1, problem: None });
        }
        let files = outside.files();
        let Some(at) = root.inside(way).filter(|at| !files.is_secret(at)) else { continue };
        // (a link in the way leads to another file, which counts where it is)
        let Ok(read) = files.read(&at, SEARCHED_BYTES_MAX, Over::Refuse) else { continue };
        searched += read.bytes.len();
        if read.is.at != at || read.bytes.contains(&0) {
            continue;
        }
        let guarded = matches!(read.is.is.sign_in, SignIn::Agents | SignIn::Holds | SignIn::Private);
        let all = String::from_utf8_lossy(&read.bytes);
        for (n, line) in all.lines().enumerate().filter(|(_, line)| line.contains(text)).take(HITS_MAX - hits.len()) {
            let line = (n as u32 + 1, line[..line.floor_char_boundary(HIT_TEXT_MAX)].into());
            hits.push(Hit { way: way.clone(), kind: EntryKind::File, guarded, line: Some(line) });
        }
    }
    let more = usize::from(!is_all || hits.len() == HITS_MAX);
    Ok(Hits { hits, more, problem: None })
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

/// The folder that is looked in: the one that is named, or that of the project that the caller has chosen.
fn root(cx: &Cx<'_>, ask: &FileFind) -> Result<Place, Refusal> {
    match &ask.root {
        Some(root) => cx.place(root, super::checkouts::usual_base(cx).as_ref()),
        None => tree::root(cx.model, cx.caller).map(|(_, root)| root.clone()).ok_or_else(tree::no_project),
    }
}
impl Handle for FileFind {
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
        cx.wait(on::work(Finds { bounds, git: launch::git(cx).ok(), text, most }), Found(root))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Found(Place);
impl Step for Found {
    type Came = Hits;
    type Reply = FileFindReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Hits, Refusal>) -> Outcome<FileFindReply> {
        let came = came?;
        let is_here = matches!(cx.caller, deckhand_protocol::caller::Caller::UserHere {});
        let paths = told(&came, !is_here).map(|hit| hit.way.clone()).collect();
        Ok(FileFindReply { root: cx.see().file(&self.0), paths, more: some(came.more).unwrap_or_default(), loading: false }.into())
    }
}
impl Handle for FileSearch {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let root = tree::root(cx.model, cx.caller).ok_or_else(tree::no_project)?.1.clone();
        if !self.text.as_str().is_empty() {
            reach(cx.model, cx.caller, &root, For::Read)?;
            if root.folder().is_none() || cx.model.engine.homes().contains(&Some(&root)) {
                return Err(Refusal::new(ErrorCode::BadArguments, "Select a project folder. This one is too wide to search in."));
            }
        }
        tree::searches(cx, &root, self.text.as_str());
        Ok(Done {}.into())
    }
}

/// Only for whoever searched: no plugin, script or agent is told what the user looks for.
pub fn view(see: &See<'_>, viewer: &Viewer, text: &str) -> Option<SearchView> {
    let hunt = see.model.workspace.hunts.get(&(viewer.clone(), What::Texts)).filter(|_| see.who.is_user() && !text.is_empty())?;
    let hit = |hit: &Hit| hit.line.as_ref().map(|(line, text)| SearchHit { path: hit.way.clone(), line: *line, text: text.clone() });
    Some(SearchView { text: Line::cleaned(text), loading: !hunt.is_over(), hits: hunt.hits(see).filter_map(hit).collect(), more: some(hunt.hits.more).unwrap_or_default() })
}
