//! Saved grants: what the user lets one agent change in the library without asking them each time.
//!
//! **A grant answers a question and nothing else.** What may be done at all, `authority` says first: a no stays one, and on Strict no grant
//! answers. Whether one does, is one rule, `GrantFacts::answers`. The engine asks for it before a change begins, before each of its steps and
//! before anything leaves for a worker: whether *any* grant answers. **A change that has begun goes by its own grant and by no other**
//! ([`answers_still`]), whatever else would let it on by then. So what the user takes away counts from then on: nothing more of it is written.
//!
//! **Whose it is:** an agent is its harness and the folder of its account, as whoever started it knows them (`Above::whose`), and never what
//! it says of itself. Everybody without an account of their own has the same one, so for that a grant names a project.
//!
//! **One for one time** is taken in the unit in which its change begins, by that request alone. If nothing came of the change, or all of it
//! went back, it is free again, and stands as the user has set it meanwhile: nothing older is ever written over it. So a grant that was
//! revoked in between stays revoked.

use std::collections::BTreeSet;

use deckhand_protocol::{
    authority::{GrantFacts, GrantPlace, GrantTaken, Is, Target},
    caller::Caller,
    command::{
        desk::Done,
        library::{GrantAction, GrantCreate, GrantLasts, GrantList, GrantNarrow, GrantPause, GrantReply, GrantResume, GrantRevoke, GrantRow, GrantState, GrantsReply},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ChangeId, DeviceId, GrantId, ProjectId, RequestId},
    policy::{Level, Reach},
    text::{HarnessId, Line, Wall},
};
use serde::{Deserialize, Serialize};

use super::{Change, Ledger, Row, change::wants, groups};
use crate::{
    engine::{Cx, Handle, On, Outcome},
    limits::{GRANT_TARGETS_MAX, GRANTS_MAX, PAIRED_LATELY},
    model::{Model, place::Place},
    policy,
};

/// What this domain asks of those that stand above it. One of `engine::above::Above::others`: whoever puts a core together says it.
pub struct Above {
    /// The harness of this agent and the folder of its account. `None` for that: it has the one that everybody has. No answer: nobody knows
    /// the agent, and then no grant is its own.
    pub whose: fn(&Model, &AgentId) -> Option<Whose>,
    /// The folder of an account that the user calls so.
    pub account: fn(&Model, &HarnessId, &Line) -> Option<Place>,
    /// Since when this browser is paired.
    pub paired: fn(&Model, &DeviceId) -> Option<Wall>,
}

/// A harness, and the folder of an account of the user's own there.
pub type Whose = (HarnessId, Option<Place>);

/// One thing in the library, as a grant names it: `skill:tidy`. Before the colon stands what may be done with it, in the protocol's word for
/// that, and behind it its name.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Item {
    act: GrantAction,
    name: String,
}
impl Item {
    pub fn new(act: GrantAction, name: &str) -> Result<Self, Refusal> {
        let is_plain = (1..=128).contains(&name.len()) && !name.contains(|c: char| c.is_whitespace() || c.is_control() || matches!(c, '"' | '\\' | '/'));
        if is_plain { Ok(Self { act, name: name.into() }) } else { Err(bad(format!("{} isn't the name of one thing.", Line::cleaned(name)))) }
    }
    fn read(text: &str) -> Result<Self, Refusal> {
        let (kind, name) = text.split_once(':').ok_or_else(|| bad(format!("{} doesn't say of which kind it is, as skill:tidy does.", Line::cleaned(text))))?;
        let act = GrantAction::ALL.iter().find(|act| word(act) == kind).ok_or_else(|| {
            let kinds: Vec<_> = GrantAction::ALL.iter().map(word).collect();
            bad(format!("{} is no kind of thing that a grant can name. There are project, {}.", Line::cleaned(kind), kinds.join(", ")))
        })?;
        Self::new(*act, name)
    }
    pub(super) fn told(&self) -> Line {
        Line::cleaned(&String::from(self.clone()))
    }
}
impl From<Item> for String {
    fn from(item: Item) -> Self {
        format!("{}:{}", word(&item.act), item.name)
    }
}
impl TryFrom<String> for Item {
    type Error = String;
    fn try_from(text: String) -> Result<Self, String> {
        Self::read(&text).map_err(|why| why.message().into())
    }
}
/// The protocol's word for it.
pub(super) fn word(it: &impl Serialize) -> String {
    serde_json::to_value(it).ok().and_then(|it| it.as_str().map(String::from)).expect("a word")
}
fn bad(why: String) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}

/// A grant, as it is stored.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Grant {
    harness: HarnessId,
    /// `None`: the one that everybody has who chose none.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    account: Option<Account>,
    items: BTreeSet<Item>,
    /// Only in these, if there are any.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    projects: BTreeSet<ProjectId>,
    lasts: GrantLasts,
    pub state: GrantState,
    created: Wall,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last_used: Option<Wall>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    ended: Option<Wall>,
    /// Of one for one time: the change that it was taken for, as long as nobody knows what became of that.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    taken: Option<ChangeId>,
    /// So many groups of changes were made under it since the user last let it go on, and of those so many are undone.
    #[serde(default)]
    pub groups: u32,
    #[serde(default)]
    pub undone: u32,
    /// So often was it held for that, and let go on. A group counts only as long as this is as it was when that began.
    #[serde(default)]
    pub round: u32,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Account {
    name: Line,
    folder: Place,
}
/// What everybody has who chose no account is called so, and no account of the user's own can be.
const DEFAULT: &str = "default";

/// A change was made under this grant, and is about this.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Under {
    pub grant: GrantId,
    pub item: Item,
}

impl Grant {
    fn is_over(&self) -> bool {
        matches!(self.state, GrantState::Used | GrantState::Expired | GrantState::Revoked)
    }
    fn ends(&mut self, how: GrantState, now: Wall) {
        (self.state, self.ended) = (how, Some(now));
    }
    /// Whether another one is for the same agent, the same things and the same time.
    fn is_same(&self, other: &Self) -> bool {
        let folder = |it: &Self| it.account.as_ref().map(|account| account.folder.clone());
        (&self.harness, folder(self), &self.items, &self.projects, self.lasts) == (&other.harness, folder(other), &other.items, &other.projects, other.lasts)
    }
}

// ---- whether one answers
/// Who asks, as the core knows them.
pub(super) struct Who {
    pub request: Option<RequestId>,
    pub harness: HarnessId,
    pub account: Option<Place>,
    pub project: Option<ProjectId>,
}
impl Who {
    fn of(cx: &Cx<'_>) -> Option<Self> {
        Self::by(cx.model, cx.caller, cx.request())
    }
    fn by(model: &Model, caller: &Caller, request: Option<RequestId>) -> Option<Self> {
        // (a grant is for the agents of this machine. What somebody elsewhere has their agent do here isn't among it)
        let Caller::Agent { agent, .. } = caller else { return None };
        if agent.machine.is_some() {
            return None;
        }
        let (harness, account) = (model.given::<Above>().whose)(model, agent)?;
        Some(Self { request, harness, account, project: policy::origin(model, agent)?.project })
    }
}
pub(super) fn facts(model: &Model, (id, grant): (&GrantId, &Grant), who: &Who, item: &Item) -> GrantFacts {
    let taker = model[Ledger].takers.get(id);
    GrantFacts {
        state: grant.state,
        taken: match taker {
            Some(_) if taker == who.request.as_ref() => GrantTaken::ByThisRequest,
            // (the core that began it has ended, and what it left goes back)
            None if grant.taken.is_none() => GrantTaken::Not,
            _ => GrantTaken::ByAnother,
        },
        same_account: grant.harness == who.harness && grant.account.as_ref().map(|it| &it.folder) == who.account.as_ref(),
        default_account: grant.account.is_none(),
        place: match who.project {
            _ if grant.projects.is_empty() => GrantPlace::Anywhere,
            Some(project) if grant.projects.contains(&project) => GrantPlace::Here,
            _ => GrantPlace::Elsewhere,
        },
        names_it: grant.items.contains(item),
    }
}
fn answering<'a>(cx: &'a Cx<'_>, item: &'a Item) -> impl Iterator<Item = (&'a GrantId, &'a Grant)> {
    let grants = &cx.model[Ledger].grants;
    let who = (!grants.is_empty()).then(|| Who::of(cx)).flatten();
    grants.iter().filter(move |grant| who.as_ref().is_some_and(|who| facts(cx.model, *grant, who, item).answers()))
}
/// **What every `about` of something in the library asks**, for `Is::LibraryItem { granted }`: whether a grant of the user's answers for
/// them, if whoever asks now wants to change this.
pub fn covers(cx: &Cx<'_>, item: &Item) -> bool {
    if let Some((change, under)) = cx.request().and_then(|request| cx.model[Ledger].bound.get(&request)) {
        let Some(under) = under else { return false };
        if &under.item != item {
            return false;
        }
        let ledger = &cx.model[Ledger];
        let row = ledger.changes.get(change).or_else(|| ledger.begun.get(change).and_then(|begun| begun.draft()).map(|draft| &*draft.row));
        return row.is_some_and(|row| answers_still(cx.model, *change, row).is_ok());
    }
    answering(cx, item).next().is_some()
}
/// Whether the very grant under which this change was begun answers for it now: another one was never asked, and stays as it is. (A change
/// without one needs none.) An error says that it doesn't.
pub(super) fn answers_still(model: &Model, change: ChangeId, row: &Row) -> Result<(), Refusal> {
    let (Some(under), Some(by)) = (&row.under, &row.by) else { return Ok(()) };
    let answers = |grant: &Grant| {
        let taker = model[Ledger].takers.get(&under.grant).filter(|_| grant.taken == Some(change)).copied();
        Who::by(model, by, taker).is_some_and(|who| facts(model, (&under.grant, grant), &who, &under.item).answers())
    };
    let is_let = model[Ledger].grants.get(&under.grant).is_some_and(answers);
    if is_let { Ok(()) } else { Err(Refusal::new(ErrorCode::Stale, "What the user had granted was taken back in the meantime.")) }
}
/// Begins a change of something in the library, as [`change`](super::change) does. If a grant has answered for the user ([`Cx::granted`]), the
/// change belongs to that grant's group. One for one time is taken with it, and until its request is over it answers for that alone.
pub fn change_item(cx: &mut Cx<'_>, item: &Item, change: Change) -> Result<On<ChangeId>, Refusal> {
    let under = under(cx, item)?;
    let (id, on) = wants(cx, change, under.clone())?;
    takes(cx, under.as_ref(), id);
    if let Some(request) = cx.request() {
        cx.model[Ledger].bound.insert(request, (id, under));
    }
    Ok(on)
}
/// The same for something in the library that was [`chosen`](super::chosen) in this unit: it was about this.
pub fn chosen_item(cx: &mut Cx<'_>, item: &Item, change: ChangeId) -> Result<(), Refusal> {
    let under = under(cx, item)?;
    takes(cx, under.as_ref(), change);
    cx.model[Ledger].changes.change(&change).expect("it was chosen just now").under = under;
    is_done(cx, change);
    Ok(())
}
/// The grant that has answered. `None`: nobody had to.
fn under(cx: &Cx<'_>, item: &Item) -> Result<Option<Under>, Refusal> {
    if !cx.granted() {
        return Ok(None);
    }
    // (one that lasts comes first. One that this very request has taken was for another change)
    let free = answering(cx, item).filter(|(id, _)| cx.model[Ledger].takers.get(id).is_none());
    let one = free.min_by_key(|(_, grant)| (grant.lasts == GrantLasts::Once, grant.created));
    let grant = one.map(|(id, _)| id.clone()).ok_or_else(|| Refusal::new(ErrorCode::Stale, "What the user had granted is used up."))?;
    Ok(Some(Under { grant, item: item.clone() }))
}
fn takes(cx: &mut Cx<'_>, under: Option<&Under>, change: ChangeId) {
    let Some((under, request)) = under.zip(cx.request()) else { return };
    let ledger = &mut cx.model[Ledger];
    let grant = ledger.grants.change(&under.grant).expect("it has just answered");
    if grant.lasts == GrantLasts::Once {
        grant.taken = Some(change);
        ledger.takers.insert(under.grant.clone(), request);
        // (else it could be used twice, by way of a power cut)
        cx.lasts();
    }
}
/// In the unit in which a change is done.
pub(super) fn is_done(cx: &mut Cx<'_>, change: ChangeId) {
    unbind(cx, change);
    let now = cx.now().wall;
    let Some(under) = cx.model[Ledger].changes.get(&change).and_then(|row| row.under.clone()) else { return };
    if let Some(grant) = cx.model[Ledger].grants.change(&under.grant) {
        grant.last_used = Some(now);
    }
    is_used(cx, change);
    groups::joins(cx, change, under);
}
/// Whoever took a grant for this change has had it.
pub(super) fn is_used(cx: &mut Cx<'_>, change: ChangeId) {
    let now = cx.now().wall;
    let id = taken_for(cx.model, change);
    if let Some(grant) = id.and_then(|id| cx.model[Ledger].grants.change(&id)) {
        grant.taken = None;
        if !grant.is_over() {
            grant.ends(GrantState::Used, now);
        }
    }
}
/// Nothing of this change is anywhere. So whoever took a grant for it hasn't used it.
pub(super) fn is_free(cx: &mut Cx<'_>, change: ChangeId) {
    unbind(cx, change);
    if let Some(id) = taken_for(cx.model, change) {
        cx.model[Ledger].grants.change(&id).expect("just found").taken = None;
        cx.model[Ledger].takers.remove(&id);
    }
}
/// This change is no longer under way for its request.
pub(super) fn unbind(cx: &mut Cx<'_>, change: ChangeId) {
    cx.model[Ledger].bound.remove_each(|_, (id, _)| *id == change);
}
fn taken_for(model: &Model, change: ChangeId) -> Option<GrantId> {
    model[Ledger].grants.iter().find(|(_, grant)| grant.taken == Some(change)).map(|(id, _)| id.clone())
}

/// What ended with the core before this one.
pub(super) fn start(cx: &mut Cx<'_>) {
    let now = cx.now().wall;
    let taken: Vec<_> = cx.model[Ledger].grants.iter().filter_map(|(_, grant)| grant.taken).collect();
    // (it had only looked. One that had begun goes back, and says so then)
    let never = |change: &ChangeId| cx.model[Ledger].changes.find(change).is_none();
    taken.into_iter().filter(never).collect::<Vec<_>>().into_iter().for_each(|change| is_free(cx, change));
    cx.model[Ledger].grants.change_each(|_, grant| {
        if grant.lasts == GrantLasts::Session && !grant.is_over() {
            grant.ends(GrantState::Expired, now);
        }
    });
}

// ---- what the user does with them
/// Whoever gives an agent more has to be the user, and in a browser has paired it just now: somebody else can have it by then.
fn gives_more(cx: &Cx<'_>) -> Target {
    let is_late = if let Caller::UserInBrowser { device } = cx.caller {
        let since = (cx.model.given::<Above>().paired)(cx.model, device).map(|at| cx.now().wall.ms() - at.ms());
        // (a clock that was set back says nothing)
        !since.is_some_and(|since| (0..=PAIRED_LATELY.as_millis() as i64).contains(&since))
    } else {
        false
    };
    Target::new(Reach::AllLocal, Is::Extent { wide: is_late })
}
fn no_grant(id: &GrantId) -> Refusal {
    Refusal::new(ErrorCode::NotFound, format!("There is no grant {id}, or not any more."))
}
fn over(grant: &Grant) -> Refusal {
    let how = match grant.state {
        GrantState::Used => "It was for one time, and is used.",
        GrantState::Expired => "It was for as long as Deckhand ran, and that is over.",
        _ => "It was taken back.",
    };
    Refusal::new(ErrorCode::AlreadyDone, format!("{how} To allow it again, make a new one."))
}
/// Its things and its projects, by what they are called.
fn targets(all: &[Line]) -> Result<(BTreeSet<Item>, BTreeSet<ProjectId>), Refusal> {
    let (mut items, mut projects) = (BTreeSet::new(), BTreeSet::new());
    for target in all {
        match target.as_str().strip_prefix("project:") {
            Some(project) => {
                let project: ProjectId = project.parse().map_err(|_| bad(format!("{target} names no project, as project:prj_1 does.")))?;
                if project.machine.is_some() {
                    return Err(bad("A grant is for agents on this machine, so it names projects of this one.".into()));
                }
                projects.insert(project);
            }
            None => drop(items.insert(Item::read(target.as_str())?)),
        }
    }
    if items.len() + projects.len() > GRANT_TARGETS_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("One grant names {GRANT_TARGETS_MAX} things at most.")));
    }
    Ok((items, projects))
}
fn acts(items: &BTreeSet<Item>) -> BTreeSet<GrantAction> {
    items.iter().map(|item| item.act).collect()
}

impl Handle<Ledger> for GrantCreate {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(gives_more(cx))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<GrantReply> {
        let Self { harness, profile, actions, targets: named, lasts } = self;
        let (items, projects) = targets(named.as_slice())?;
        let wanted: BTreeSet<_> = actions.as_slice().iter().copied().collect();
        if items.is_empty() {
            return Err(bad(format!("Name each thing that it is for, like {}:NAME. A project only says where it holds.", word(&actions.as_slice()[0]))));
        }
        // (else one of them would allow nothing, and nobody would see that)
        if let Some(act) = wanted.symmetric_difference(&acts(&items)).next() {
            let (has, lacks) = if wanted.contains(act) { ("action", "target") } else { ("target", "action") };
            return Err(bad(format!("There is the {has} {0}, and no {lacks} for it. Each target is of one kind, as in {0}:NAME, and the actions say the same kinds.", word(act))));
        }
        let account = if profile.as_str() == DEFAULT {
            None
        } else {
            let folder = (cx.model.given::<Above>().account)(cx.model, &harness, &profile);
            Some(Account { folder: folder.ok_or_else(|| Refusal::new(ErrorCode::NotFound, format!("{harness} has no account {profile} here.")))?, name: profile })
        };
        if account.is_none() && projects.is_empty() {
            return Err(bad("Every agent without an account of its own has the default one. So say in which project it holds, like project:prj_1.".into()));
        }
        let now = cx.now().wall;
        let state = GrantState::Active;
        let new = Grant { harness, account, items, projects, lasts, state, created: now, last_used: None, ended: None, taken: None, groups: 0, undone: 0, round: 0 };
        let grants = &cx.model[Ledger].grants;
        if let Some((id, _)) = grants.iter().find(|(_, grant)| grant.state == GrantState::Active && grant.taken.is_none() && grant.is_same(&new)) {
            return Ok(GrantReply { grant: id.clone() }.into());
        }
        if grants.len() >= GRANTS_MAX {
            let oldest = grants.iter().filter(|(_, grant)| grant.is_over() && grant.taken.is_none()).min_by_key(|(_, grant)| grant.created);
            let id = oldest.map(|(id, _)| id.clone()).ok_or_else(|| Refusal::new(ErrorCode::NoRoom, format!("There can be {GRANTS_MAX} grants. Take some back first.")))?;
            cx.model[Ledger].grants.remove(&id);
            cx.model[Ledger].takers.remove(&id);
        }
        let grant = GrantId::named(&cx.nonce()).expect("a short name");
        cx.model[Ledger].grants.insert(grant.clone(), new);
        Ok(GrantReply { grant }.into())
    }
}
/// The user decides anew about this grant, and what they take away stays away.
fn decides(cx: &mut Cx<'_>, id: &GrantId, does: impl FnOnce(&mut Grant, Wall) -> Result<(), Refusal>) -> Outcome<Done> {
    let now = cx.now().wall;
    let grant = cx.model[Ledger].grants.change(id).ok_or_else(|| no_grant(id))?;
    if grant.is_over() {
        return Err(over(grant));
    }
    does(grant, now)?;
    let (is_over, items) = (grant.is_over(), grant.items.clone());
    cx.lasts();
    cx.model[Ledger].open.remove_each(|(of, item), _| of == id && (is_over || !items.contains(item)));
    Ok(Done {}.into())
}
impl Handle<Ledger> for GrantPause {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        decides(cx, &self.grant, |grant, _| match grant.state {
            GrantState::Suspended => Err(Refusal::new(ErrorCode::NotNow, "It is held already, since too many of its changes were undone. Resume it, or take it back.")),
            _ => {
                grant.state = GrantState::Paused;
                Ok(())
            }
        })
    }
}
impl Handle<Ledger> for GrantResume {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(gives_more(cx))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        decides(cx, &self.grant, |grant, _| {
            if grant.state == GrantState::Suspended {
                (grant.groups, grant.undone, grant.round) = (0, 0, grant.round + 1);
            }
            grant.state = GrantState::Active;
            Ok(())
        })
    }
}
impl Handle<Ledger> for GrantRevoke {
    /// (Undoes nothing: `grant.undo_group` does that, also afterwards.)
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        decides(cx, &self.grant, |grant, now| {
            grant.ends(GrantState::Revoked, now);
            Ok(())
        })
    }
}
impl Handle<Ledger> for GrantNarrow {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let kept = self.targets.map(|named| targets(named.as_slice())).transpose()?;
        let wanted: Option<BTreeSet<_>> = self.actions.map(|actions| actions.as_slice().iter().copied().collect());
        decides(cx, &self.grant, |grant, _| {
            let (mut items, projects) = kept.unwrap_or_else(|| (grant.items.clone(), grant.projects.clone()));
            let is_less = items.is_subset(&grant.items) && projects.is_subset(&grant.projects) && wanted.as_ref().is_none_or(|wanted| wanted.is_subset(&acts(&grant.items)));
            if !is_less {
                return Err(bad("This names something that the grant doesn't allow now. To allow more, make a new one.".into()));
            }
            if projects.is_empty() && !grant.projects.is_empty() {
                return Err(bad("Keep one of its projects: without any it would hold everywhere. To end it, take it back.".into()));
            }
            items.retain(|item| wanted.as_ref().is_none_or(|wanted| wanted.contains(&item.act)));
            if items.is_empty() {
                return Err(bad("Then it would allow nothing. To end it, take it back.".into()));
            }
            (grant.items, grant.projects) = (items, projects);
            Ok(())
        })
    }
}
impl Handle<Ledger> for GrantList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<GrantsReply> {
        let (ledger, with_ended) = (&cx.model[Ledger], self.ended_too.unwrap_or(false));
        let mut grants: Vec<_> = ledger.grants.iter().filter(|(_, grant)| with_ended || !grant.is_over()).map(|(id, grant)| listed(id, grant)).collect();
        grants.sort_by_key(|row| row.created);
        // (one project on another level is enough: there they answer)
        let is_strict = cx.model[policy::Policy].levels().all(|level| level == Level::Strict);
        let cant = ledger.grants.has_unread() || ledger.groups.has_unread();
        Ok(GrantsReply {
            grants,
            groups: groups::listed(cx, with_ended),
            propose_only: is_strict.then(|| Line::cleaned("On Strict, agents change nothing by themselves, whatever was granted.")),
            problem: cant.then(|| Line::cleaned("A newer Deckhand wrote some grants that this one can't read. They are kept, and allow nothing here.")),
        }
        .into())
    }
}
fn listed(id: &GrantId, grant: &Grant) -> GrantRow {
    let projects = grant.projects.iter().map(|project| Line::cleaned(&format!("project:{project}")));
    GrantRow {
        grant: id.clone(),
        harness: grant.harness.clone(),
        profile: grant.account.as_ref().map_or_else(|| Line::cleaned(DEFAULT), |account| account.name.clone()),
        actions: acts(&grant.items).into_iter().collect(),
        targets: grant.items.iter().map(Item::told).chain(projects).collect(),
        lasts: grant.lasts,
        // (somebody is at the one change that it was for)
        state: if grant.taken.is_some() && grant.state == GrantState::Active { GrantState::Used } else { grant.state },
        created: grant.created,
        last_used: grant.last_used,
        ended: grant.ended,
    }
}

/// What always holds.
pub(super) fn check(model: &Model) {
    let ledger = &model[Ledger];
    assert!(ledger.grants.len() <= GRANTS_MAX, "more grants than are kept");
    for (id, grant) in ledger.grants.iter() {
        assert!(!grant.items.is_empty() && grant.items.len() + grant.projects.len() <= GRANT_TARGETS_MAX, "{id} is for nothing, or for too much");
        assert!(grant.account.is_some() || !grant.projects.is_empty(), "{id} is for everybody without an account, everywhere");
        assert_eq!(grant.is_over(), grant.ended.is_some(), "{id} doesn't say when it ended, or that it did");
        assert!(grant.undone <= grant.groups, "{id} has more groups undone than there were");
        let Some(change) = grant.taken else { continue };
        let is_under_way = ledger.begun.get(&change).is_some() || matches!(ledger.changes.find(&change), Some(Ok(row)) if row.is_under_way()) || ledger.changes.has_unread();
        assert!(grant.lasts == GrantLasts::Once && is_under_way, "{id} is taken for {change}, which nobody is at");
    }
}
