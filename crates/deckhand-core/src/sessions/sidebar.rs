//! The left column: which sessions and projects it lists, in which order, and what the user has pinned to its top or hidden from it.
//!
//! **What waits for the user is never left out,** whoever has set the filter or hidden something: neither an open session nor its project.
//! Of the open ones the one that somebody is in comes first, so that an answer there doesn't move the list under their pointer; then those
//! that wait, and then the last visited. (`attention` has the order in which things need the user: that is another one, on purpose.)

use std::{
    cmp::Reverse,
    collections::{BTreeMap, BTreeSet},
};

use deckhand_protocol::{
    authority::Target,
    command::desk::{Done, Pinnable, SessionHide, SessionPin, SidebarSection, SortBy},
    error::{ErrorCode, Refusal},
    id::{ConversationId, ProjectId, SessionId},
    policy::Reach,
    table::Table,
    text::{Line, Wall},
    view::{Mark, ProjectRow, SidebarFilter},
};
use serde::{Deserialize, Serialize};

use super::{
    Sessions, Side, Viewer, agents, arranged,
    attention::{self, Need},
    mark, panes, project_of, shown,
};
use crate::{
    engine::{Cx, Handle, Outcome},
    harness,
    model::Model,
    settings,
    views::See,
    workspace::{self, Used},
};

/// So many are pinned, and so many hidden. One more takes the place of the oldest.
pub(super) const LISTED_MAX: usize = 500;

/// What is pinned, or hidden. A session is by its conversation, once it has one: so it is still when that is opened again.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Listed {
    Project(ProjectId),
    Session(SessionId),
    Conversation(ConversationId),
}
impl Listed {
    fn is_project(&self) -> bool {
        matches!(self, Self::Project(_))
    }
}
/// Which of the two lists of pinned things.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum PinnedOf {
    Projects,
    Sessions,
}

fn conversation_of(model: &Model, session: SessionId) -> Option<ConversationId> {
    if let Some(agent) = shown::main_agent(model, session) {
        return harness::started(model, agent)?.conversation.clone();
    }
    let rows = &model[Sessions];
    rows.layout(session).ok()?.tabs.iter().find_map(|it| match rows.dormant.get(&it.tab)? {
        super::Dormant::Agent { conversation, .. } if rows.tabs.get(&it.tab)?.stays => conversation.clone(),
        _ => None,
    })
}
fn as_listed(model: &Model, session: SessionId) -> Listed {
    conversation_of(model, session).map_or(Listed::Session(session), Listed::Conversation)
}
fn is_it(model: &Model, session: SessionId, listed: &Listed) -> bool {
    *listed == Listed::Session(session) || matches!(listed, Listed::Conversation(it) if conversation_of(model, session).as_ref() == Some(it))
}
fn place(model: &Model, of: PinnedOf, is_it: impl Fn(&Listed) -> bool) -> Option<u32> {
    model[Sessions].pinned.get(&of)?.iter().position(is_it).map(|at| u32::try_from(at).expect("they are few"))
}
pub(super) fn pinned(model: &Model, session: SessionId) -> Option<u32> {
    place(model, PinnedOf::Sessions, |it| is_it(model, session, it))
}
pub(super) fn is_hidden(model: &Model, session: SessionId) -> bool {
    model[Sessions].hidden.iter().any(|(it, ())| is_it(model, session, it))
}
/// A folder that was opened by itself: it stands among the workspaces, and in no list of sessions.
pub(super) fn is_only_a_folder(model: &Model, session: SessionId) -> bool {
    let has_none = |side| model[Sessions].layout(session).is_ok_and(|layout| layout.panes_of(side).all(|pane| layout.strip(pane).next().is_none()));
    project_of(model, session).is_none() && (model[Sessions].session(session).is_ok_and(|row| row.files_only) || has_none(Side::Main) && !has_none(Side::Files))
}

/// What `workspace` has to know of each project: where work waits it stays on the list, and so do pinned ones.
pub(super) fn used(model: &Model) -> BTreeMap<ProjectId, Used> {
    let sessions = &model[Sessions];
    // (one that was told and is nothing any more is told that, too)
    let mut all: BTreeMap<_, _> = sessions.used.iter().map(|(project, _)| (*project, Used::default())).collect();
    for (at, it) in sessions.pinned.get(&PinnedOf::Projects).into_iter().flatten().enumerate() {
        if let Listed::Project(project) = it {
            all.entry(*project).or_default().pinned = Some(u32::try_from(at).expect("they are few"));
        }
    }
    for (tab, _) in sessions.dots.iter().filter(|(_, dot)| matches!(dot.mark, Mark::Waiting | Mark::Question)) {
        let project = sessions.tabs.get(tab).and_then(|tab| project_of(model, tab.session));
        project.into_iter().for_each(|project| all.entry(project).or_default().waits = true);
    }
    all
}
/// How its sessions are, and whether it is pinned.
pub fn in_projects(see: &See<'_>, rows: &mut Table<ProjectId, ProjectRow>) {
    let mut all: BTreeMap<ProjectId, Vec<(Mark, bool)>> = BTreeMap::new();
    for (session, row) in see.model[Sessions].sessions.iter().filter(|(id, row)| !row.is_atlas() && agents::may_see_session(see, **id)) {
        let project = row.works_in().and_then(|it| it.project);
        project.into_iter().for_each(|project| all.entry(project).or_default().push(mark::of_session(see, *session)));
    }
    for (project, marks) in all {
        if let Some(row) = rows.0.get_mut(&project) {
            (row.mark, row.unseen) = (mark::strongest(marks.iter().map(|it| it.0)), marks.iter().any(|it| it.1));
        }
    }
}

// ---- the filter

/// How well a text fits what somebody looks for: each word is somewhere in it, or its letters are, in their order. `None`: one isn't.
/// `beside`: what else may have the word, whole. That counts for half.
pub(super) fn fits(words: &str, text: &str, beside: &str) -> Option<usize> {
    let (text, beside) = (text.to_lowercase(), beside.to_lowercase());
    let begins = |text: &str, at: usize| !text[..at].chars().next_back().is_some_and(char::is_alphanumeric);
    let whole = |text: &str, word: &str| text.find(word).map(|at| 10 * word.chars().count() + if at == 0 { 30 } else { 0 } + if begins(text, at) { 15 } else { 0 });
    let letters = |word: &str| {
        let mut left = text.chars();
        word.chars().all(|letter| left.any(|it| it == letter)).then(|| word.chars().count())
    };
    words.to_lowercase().split_whitespace().map(|word| whole(&text, word).or_else(|| letters(word)).max(whole(&beside, word).map(|it| it / 2))).sum()
}
/// What the short filters go by: what waits, before what runs.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub(super) struct Is {
    pub waits: bool,
    pub runs: bool,
    pub pinned: bool,
}
impl Is {
    fn passes(self, filter: &SidebarFilter) -> bool {
        let runs = self.runs && !self.waits;
        (!filter.pinned || self.pinned) && (!(filter.running || filter.waiting) || filter.running && runs || filter.waiting && self.waits)
    }
}
fn is_like(one: &attention::One) -> Is {
    let has = |need| one.tabs.iter().any(|tab| tab.need == Some(need));
    Is { waits: has(Need::Answer), runs: has(Need::Works) || has(Need::Asks), pinned: false }
}

// ---- the open sessions

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Open {
    pub session: SessionId,
    pub title: String,
    pub project: String,
    pub is: Is,
    pub is_here: bool,
    /// A higher one was visited later.
    pub visited: Option<usize>,
}
impl Open {
    fn passes(&self, filter: &SidebarFilter) -> bool {
        fits(filter.text.as_str(), &self.title, &self.project).is_some() && self.is.passes(filter)
    }
    fn is_listed(&self, filter: &SidebarFilter) -> bool {
        self.is.waits || self.passes(filter)
    }
}
pub(super) fn open_order(mut all: Vec<Open>, filter: &SidebarFilter) -> Vec<SessionId> {
    all.retain(|it| it.is_listed(filter));
    all.sort_by_key(|it| (!it.is_here, !it.is.waits, Reverse(it.visited)));
    all.into_iter().map(|it| it.session).collect()
}
fn all_open(see: &See<'_>, all: &[attention::One]) -> Vec<Open> {
    let (at, projects) = (shown::at(see.model, Viewer::of(see)), workspace::projects(see).unwrap_or_default());
    let one = |it: &attention::One| Open {
        session: it.session,
        title: see.line(&super::title(see.model, it.session)).as_str().into(),
        project: project_of(see.model, it.session).and_then(|project| projects.0.get(&project)).map_or("Chats".into(), |row| row.name.as_str().into()),
        is: Is { pinned: pinned(see.model, it.session).is_some(), ..is_like(it) },
        is_here: at.session == Some(it.session),
        visited: it.visited,
    };
    all.iter().filter(|it| !it.atlas).map(one).collect()
}
/// The open sessions, and those of the list of what needs the user, as this viewer's column shows them.
pub(super) fn sessions(see: &See<'_>) -> (Vec<SessionId>, Vec<SessionId>) {
    let (all, filter) = (attention::all(see), arranged::filter(see.model, Viewer::of(see)));
    let open = all_open(see, &all);
    let is_listed = |it: &attention::One| it.atlas || open.iter().any(|open| open.session == it.session && open.is_listed(&filter));
    let attention = attention::list(&all, false).into_iter().filter(|(it, _)| is_listed(it)).map(|(it, _)| it.session).collect();
    (open_order(open, &filter), attention)
}
/// How many that wait for the user the filter has taken out of the lists of the chosen project and of the chats. They are among the open ones all the same.
pub(super) fn waiting_filtered(see: &See<'_>) -> u32 {
    let (filter, chosen) = (arranged::filter(see.model, Viewer::of(see)), workspace::selected(see.model, see.who));
    let is_in_a_list = |it: &Open| project_of(see.model, it.session).is_none_or(|project| Some(project) == chosen);
    let gone = all_open(see, &attention::all(see)).into_iter().filter(|it| it.is.waits && is_in_a_list(it) && !it.passes(&filter)).count();
    gone.try_into().expect("nobody has so many sessions")
}

// ---- the projects

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Project {
    pub project: ProjectId,
    pub parent: Option<ProjectId>,
    pub group: Option<Line>,
    pub name: String,
    pub path: String,
    pub is: Is,
    pub mark: Mark,
    pub pinned: Option<u32>,
    pub hidden: bool,
    /// Left out by itself, since it is temporary or gone. A search finds it all the same.
    pub tidied: bool,
    /// One of its open sessions passes the filter.
    pub has_match: bool,
    pub used: Option<Wall>,
    pub created: Option<Wall>,
}
/// What a row goes by among those beside it.
#[derive(Debug, Clone, Default)]
struct Rank {
    pinned: Option<u32>,
    score: usize,
    needs: u8,
    used: Option<Wall>,
    created: Option<Wall>,
    name: String,
}
impl Rank {
    fn key(&self, by: SortBy) -> impl Ord + use<> {
        let pinned = (self.pinned.is_none(), self.pinned);
        // (whatever isn't pinned goes by how well it fits first)
        let free = self.pinned.is_none();
        let needs = if by == SortBy::Attention { self.needs } else { 0 };
        let last = match by {
            SortBy::Recent | SortBy::Attention => self.used,
            SortBy::Created => self.created,
            SortBy::Name => None,
        };
        let name = if by == SortBy::Name { self.name.clone() } else { String::new() };
        (pinned, free.then_some((Reverse(self.score), Reverse(needs), Reverse(last), name)))
    }
}
/// Every project that is shown, each followed by those below it. Folders that several share, and that are no project, have no row here:
/// they stand where the best of theirs does, and `ProjectRow.group` names them. (Which ones are folded is a matter of drawing.)
pub(super) fn project_order(all: &[Project], filter: &SidebarFilter, by: SortBy) -> Vec<ProjectId> {
    let there: BTreeSet<_> = all.iter().map(|it| it.project).collect();
    let mut below: BTreeMap<Option<ProjectId>, Vec<&Project>> = BTreeMap::new();
    all.iter().for_each(|it| below.entry(it.parent.filter(|parent| there.contains(parent))).or_default().push(it));
    level(&below, None, filter, by)
}
fn level(below: &BTreeMap<Option<ProjectId>, Vec<&Project>>, under: Option<ProjectId>, filter: &SidebarFilter, by: SortBy) -> Vec<ProjectId> {
    let mut groups: BTreeMap<&Line, Vec<(Rank, Vec<ProjectId>)>> = BTreeMap::new();
    let mut rows = vec![];
    for it in below.get(&under).into_iter().flatten() {
        let theirs = level(below, Some(it.project), filter, by);
        // (one that isn't listed itself is there for those below it)
        if theirs.is_empty() && !is_listed(it, filter) {
            continue;
        }
        let needs = match it.mark {
            Mark::Waiting | Mark::Error => 3,
            Mark::Unseen | Mark::Question => 2,
            Mark::Working => 1,
            Mark::Exited | Mark::Quiet => 0,
        };
        let score = fits(filter.text.as_str(), &it.name, &it.path).unwrap_or(0);
        let rank = Rank { pinned: it.pinned, score, needs, used: it.used, created: it.created, name: it.name.to_lowercase() };
        let row = (rank, [vec![it.project], theirs].concat());
        if let Some(group) = &it.group { groups.entry(group).or_default().push(row) } else { rows.push(row) }
    }
    let sorted = |mut rows: Vec<(Rank, Vec<ProjectId>)>| {
        rows.sort_by_key(|(rank, _)| rank.key(by));
        rows.into_iter().flat_map(|(_, ids)| ids).collect::<Vec<_>>()
    };
    for (group, of) in groups {
        let best = of.iter().map(|it| &it.0).fold(Rank::default(), |best, it| Rank {
            pinned: None,
            score: best.score.max(it.score),
            needs: best.needs.max(it.needs),
            used: best.used.max(it.used),
            created: best.created.max(it.created),
            name: String::new(),
        });
        let name = group.as_str().rsplit('/').next().unwrap_or_default().to_lowercase();
        rows.push((Rank { name, ..best }, sorted(of)));
    }
    sorted(rows)
}
fn is_listed(it: &Project, filter: &SidebarFilter) -> bool {
    let score = fits(filter.text.as_str(), &it.name, &it.path);
    let is_found = it.tidied && !it.hidden && score.is_some() && !filter.text.as_str().trim().is_empty();
    let is_there = !(it.hidden || it.tidied) || filter.show_hidden || is_found;
    it.is.waits || is_there && (score.is_some() && it.is.passes(filter) || it.has_match)
}
pub(super) fn projects(see: &See<'_>) -> Vec<ProjectId> {
    let (viewer, mut rows) = (Viewer::of(see), workspace::projects(see).unwrap_or_default());
    in_projects(see, &mut rows);
    let filter = arranged::filter(see.model, viewer);
    let is_filtering = !filter.text.as_str().trim().is_empty() || filter.running || filter.waiting || filter.pinned;
    let (all, tidies) = (attention::all(see), settings::tidies_projects(see.model));
    let open: Vec<_> = all_open(see, &all).into_iter().map(|it| (project_of(see.model, it.session), it)).collect();
    let one = |row: ProjectRow| {
        let its = || open.iter().filter(|(project, _)| *project == Some(row.project)).map(|(_, it)| it);
        let in_use = row.pinned.is_some() || its().next().is_some();
        Project {
            project: row.project,
            parent: row.parent,
            group: row.group,
            name: row.name.as_str().into(),
            path: row.folder.as_str().into(),
            is: Is { waits: its().any(|it| it.is.waits), runs: its().any(|it| it.is.runs), pinned: row.pinned.is_some() },
            mark: row.mark,
            pinned: row.pinned,
            hidden: row.hidden,
            tidied: !in_use && (row.temporary || tidies && row.missing),
            has_match: is_filtering && its().any(|it| it.is_listed(&filter)),
            used: row.used,
            created: row.created,
        }
    };
    let all: Vec<_> = rows.0.into_values().map(one).collect();
    project_order(&all, &filter, arranged::sort(see.model, viewer, SidebarSection::Projects))
}

// ---- pinning and hiding

/// What somebody means. `is_new`: it has to be there. What is gone can still be taken off a list.
fn meant(cx: &Cx<'_>, what: &Pinnable, is_new: bool) -> Result<Listed, Refusal> {
    match what {
        Pinnable::Project(it) => {
            if is_new {
                workspace::is_listed(cx.model, it.project)?;
            }
            Ok(Listed::Project(it.project))
        }
        Pinnable::Session(it) => cx.model[Sessions].session(it.session).map(|_| as_listed(cx.model, it.session)),
        Pinnable::Conversation(it) => {
            let is_open = || cx.model[Sessions].sessions.iter().any(|(session, _)| conversation_of(cx.model, *session).as_ref() == Some(&it.conversation));
            if is_new && !is_open() && super::history::find(&cx.see(), &it.conversation).is_err() {
                return Err(Refusal::new(ErrorCode::NotFound, format!("There is no {}.", it.conversation)));
            }
            Ok(Listed::Conversation(it.conversation.clone()))
        }
    }
}
/// Whatever of a list is the same thing: **a session and the conversation in it are one,** whichever of the two somebody names, and whichever was put
/// there. Before its agent has said which conversation that is, there is only the session.
fn is_same<'a>(model: &'a Model, what: &'a Listed, named: &Pinnable) -> impl Fn(&Listed) -> bool + use<'a> {
    let sessions: Vec<_> = match named {
        Pinnable::Session(it) => vec![it.session],
        _ => model[Sessions].sessions.iter().map(|(session, _)| *session).filter(|session| is_it(model, *session, what)).collect(),
    };
    move |it| it == what || sessions.iter().any(|session| is_it(model, *session, it))
}
fn about(cx: &Cx<'_>, what: &Pinnable) -> Result<Target, Refusal> {
    match what {
        Pinnable::Session(it) => panes::about(cx, it.session),
        _ => Ok(Target::new(Reach::AllLocal, deckhand_protocol::authority::Is::Thing { started: false, taken_over: false })),
    }
}
impl Handle<Sessions> for SessionPin {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.what)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let what = meant(cx, &self.what, self.pinned)?;
        let of = if what.is_project() { PinnedOf::Projects } else { PinnedOf::Sessions };
        let mut all = cx.model[Sessions].pinned.get(&of).cloned().unwrap_or_default();
        let was = {
            let is_same = is_same(cx.model, &what, &self.what);
            let was = all.iter().position(&is_same);
            all.retain(|it| !is_same(it));
            was
        };
        if self.pinned {
            if all.len() >= LISTED_MAX {
                all.remove(0);
            }
            // (one that is pinned stays where it was, if nobody says where to)
            let at = self.index.map(|at| at as usize).or(was).unwrap_or(all.len()).min(all.len());
            all.insert(at, what);
        }
        if cx.model[Sessions].pinned.get(&of).map_or(!all.is_empty(), |before| *before != all) {
            cx.model[Sessions].pinned.insert(of, all);
        }
        shown::settle(cx);
        Ok(Done {}.into())
    }
}
impl Handle<Sessions> for SessionHide {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.what)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let what = meant(cx, &self.what, self.hidden)?;
        if let Listed::Project(project) = what {
            workspace::hide(cx, project, self.hidden)?;
            return Ok(Done {}.into());
        }
        let is_same = is_same(cx.model, &what, &self.what);
        let gone: Vec<_> = cx.model[Sessions].hidden.iter().map(|(it, ())| it).filter(|it| is_same(it) && !(self.hidden && **it == what)).cloned().collect();
        drop(is_same);
        let hidden = &mut cx.model[Sessions].hidden;
        gone.iter().for_each(|it| _ = hidden.remove(it));
        if self.hidden && hidden.get(&what).is_none() {
            let oldest = hidden.iter().next().map(|(it, ())| it.clone()).filter(|_| hidden.len() >= LISTED_MAX);
            oldest.iter().for_each(|it| _ = hidden.remove(it));
            hidden.insert(what, ());
        }
        Ok(Done {}.into())
    }
}
/// This session closes. What was said of it is said of its conversation from now on, if it has one.
pub(super) fn closes(cx: &mut Cx<'_>, session: SessionId) {
    let (was, now) = (Listed::Session(session), as_listed(cx.model, session));
    let is_kept = now != was;
    let sessions = &mut cx.model[Sessions];
    if let Some(mut all) = sessions.pinned.get(&PinnedOf::Sessions).filter(|all| all.contains(&was)).cloned() {
        let is_there = all.contains(&now) && is_kept;
        all.retain(|it| *it != was || is_kept && !is_there);
        all.iter_mut().filter(|it| **it == was).for_each(|it| *it = now.clone());
        sessions.pinned.insert(PinnedOf::Sessions, all);
    }
    if sessions.hidden.get(&was).is_some() {
        sessions.hidden.remove(&was);
        if is_kept {
            sessions.hidden.insert(now, ());
        }
    }
}
/// A project is gone, with its id.
pub(super) fn went(cx: &mut Cx<'_>, project: ProjectId) {
    let sessions = &mut cx.model[Sessions];
    sessions.used.remove(&project);
    if let Some(mut all) = sessions.pinned.get(&PinnedOf::Projects).filter(|all| all.contains(&Listed::Project(project))).cloned() {
        all.retain(|it| *it != Listed::Project(project));
        sessions.pinned.insert(PinnedOf::Projects, all);
    }
}
pub(super) fn check(model: &Model) {
    let sessions = &model[Sessions];
    assert!(sessions.hidden.len() <= LISTED_MAX, "too much is hidden");
    for (of, all) in sessions.pinned.iter() {
        assert!(all.len() <= LISTED_MAX && all.iter().collect::<BTreeSet<_>>().len() == all.len(), "{of:?}: too many are pinned, or one twice");
        assert!(all.iter().all(|it| it.is_project() == (*of == PinnedOf::Projects)), "{of:?}: one is pinned among the others");
    }
}
