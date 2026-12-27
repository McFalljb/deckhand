//! From what somebody wishes to a program that runs. **Whoever wants an agent, the user, another agent, a job or Atlas, says it with a
//! `Wish`, and nobody else makes a `LaunchPlan` of one.**
//!
//! ```text
//! let looks = harness::looks(cx, &wish)?;          // refuses what can be known now
//! cx.wait(on::work(looks), Step { … })             // a worker finds the program and the conversation
//! let begun = harness::start(cx, &wish, &saw)?;    // in the step: asks everything again, and does it in one unit
//! ```
//!
//! | Refused, in this order | |
//! |---|---|
//! | no adapter; a sandbox | `unsupported`, `no_sandbox` |
//! | the harness can't do it | `unsupported`, in its adapter's words |
//! | a flag that is Deckhand's to give | `bad_arguments` |
//! | the account isn't there | `not_found` |
//! | a newer Deckhand has written a record of this agent | `core_outdated` |
//! | somebody else has the conversation, or may have it: `started` | `still_running`, `busy` |
//! | what was looked for was something else: its conversation, or its own last program, is another one by now | `stale` |
//! | its program isn't there, or too old | `not_installed`. If it couldn't be looked for everywhere, `busy` |
//! | the conversation isn't on the disk | `gone`. If it couldn't be looked for everywhere, why |
//! | it may not be there | as `policy` says it |
//! | it can't be kept to what its starter gives it | `cant_narrow` |
//! | it doesn't have a tool that it needs | `missing_tools` |
//! | the holder can't now | as `launch` says it |
//!
//! **One agent starts again** in the same way, with `restarts` in the step: its old program is ended first, as two would write into one
//! conversation. So nothing is ended before all of that was asked.

use std::{fmt, time::Duration};

use deckhand_holder_wire::{
    ChildKey,
    launch::{Role, Size},
};
use deckhand_protocol::{
    agent::Confinement,
    caller::{AgentRole, Placement},
    catalogue::tools::{self, Profile, Tool},
    error::{Detail, ErrorCode, HeldDetail, Refusal},
    id::{AgentId, ConversationId, ProjectId, SessionId, TabId},
    policy::Bounds,
    text::{AccountName, HarnessId, Line, Text, Wall},
    version::Release,
};
use serde::{Deserialize, Serialize};

use super::{
    Harnesses, Picked,
    adapter::{self, Can, Facts, Found, Harness, Own, Ready, Way, Which},
    composer,
    started::{self, Doubt, Others, Row, Started},
};
use crate::{
    activity::{self, Account, Known, Title},
    engine::{
        Cx, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Files, Id, Kind, Last},
        },
    },
    launch::{self, Env, For, LaunchPlan, Launches, Owner, Speaker, Speaks, Spec, not_now},
    model::{Model, place::Place, rows::Unread},
    policy::{self, Origin, StartedBy},
    views::See,
    workspace::WorksIn,
};

#[derive(Clone, PartialEq)]
pub struct Wish {
    pub agent: AgentId,
    /// Whose program it will be. An agent in a tab goes on; every other one is started for a result.
    pub owner: Owner,
    pub session: Option<SessionId>,
    pub harness: HarnessId,
    pub by: StartedBy,
    /// The user wants it, just now, and sees what comes of it.
    pub by_hand: bool,
    /// Whoever begins it gives its flags themselves, and may give those that weaken it: the user, or their script.
    pub gives_flags: bool,
    /// It goes on, and it isn't the user who does it. Then flags that weaken it stay written down, and it is started without any, but
    /// kept from all that it was kept from with them.
    pub unwatched: bool,
    /// The programs that the user has agreed to go on beside, whatever becomes of that. **Only `agreed` says which.** Nobody can be asked
    /// for a job: none.
    pub warned: Vec<ChildKey>,
    pub project: Option<ProjectId>,
    pub folder: Place,
    pub placement: Placement,
    /// `None`: that of one that goes on stays.
    pub title: Option<Title>,
    pub talk: Talk,
    /// It is there, and does everything once more in a new conversation: then that one is its starter's as well.
    pub anew: bool,
    pub chosen: Chosen,
    /// What its profile makes of that: `pick::on`.
    pub picked: Option<Picked>,
    pub prompt: Option<Text>,
    /// Without these it isn't started.
    pub tools: Vec<Line>,
    /// `None`: it has no terminal.
    pub size: Option<Size>,
}
#[derive(Clone, PartialEq)]
pub enum Talk {
    New,
    /// `began`: when that was, if somebody knows. `or_new`: it never talked, so its harness may not have written it down. Then it begins a
    /// new one, if this one surely isn't there.
    GoesOn {
        conversation: ConversationId,
        began: Option<Wall>,
        or_new: bool,
    },
    /// A new one that begins with all of this one. That may go on meanwhile.
    CopyOf(ConversationId),
}
/// What whoever wishes it said themselves, and nothing that follows from a setting.
#[derive(Clone, PartialEq, Default, Serialize, Deserialize)]
pub struct Chosen {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub profile: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub thinking: Option<Line>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<AccountName>,
    /// Word by word. There can be a secret in them: **what stands behind a flag is for the user at this machine alone.**
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub flags: Vec<String>,
    /// No more than this, whatever its profile says.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rights: Option<Box<Bounds>>,
}
/// (Neither tells its prompt or its flags: this ends in logs.)
impl fmt::Debug for Wish {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Wish({} for {})", self.harness, self.agent)
    }
}
impl fmt::Debug for Chosen {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Chosen({} flags)", self.flags.len())
    }
}
impl Wish {
    fn tab(&self) -> Option<TabId> {
        if let Owner::Tab(tab) = self.owner { Some(tab) } else { None }
    }
    /// The conversation that it wants to write into.
    pub(super) fn goes_on(&self) -> Option<(&ConversationId, Option<Wall>)> {
        if let Talk::GoesOn { conversation, began, .. } = &self.talk { Some((conversation, *began)) } else { None }
    }
}

/// The very file that is started.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Program {
    pub at: Place,
    pub is: Id,
    /// `None`: nobody could tell.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub version: Option<Release>,
}
/// What a worker saw. A later step looks once more instead of keeping it.
#[derive(Debug, Clone, PartialEq)]
pub struct Saw {
    /// What for: it counts for nothing else.
    pub looked: Looks,
    pub program: Sought,
    /// If it is to go on with one, or with a copy.
    pub conversation: Option<Found>,
    /// The checkout that its folder is in.
    pub works_in: WorksIn,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Sought {
    There(Program),
    NotThere,
    /// It wasn't found, and something couldn't be looked at.
    Unsure(Refusal),
}
/// It runs, or will.
#[derive(Debug, PartialEq)]
pub struct Begun {
    pub child: ChildKey,
    /// For whoever wished it.
    pub warnings: Vec<Line>,
    /// It couldn't be given this with its start, and is to get it once `can` says so.
    pub prompt: Option<Text>,
}

/// Looks for the program and for the conversation: `cx.wait(on::work(looks), …)`.
#[derive(Debug, Clone, PartialEq)]
pub struct Looks {
    pub(super) harness: HarnessId,
    /// The folder of the account.
    pub(super) home: Place,
    pub(super) conversation: Option<ConversationId>,
    pub(super) folder: Place,
    /// As in the wish. If it has talked since, this was looked for as something else.
    pub(super) or_new: bool,
    /// The folders on the user's `PATH`.
    pub(super) path: Vec<Place>,
    /// The agent's own last program, and the conversation that it was in.
    pub(super) own: Option<(ChildKey, Option<ConversationId>)>,
}
impl Looks {
    fn of(model: &Model, wish: &Wish, Asked { adapter, account, .. }: &Asked) -> Result<Self, Refusal> {
        let home = account.as_ref().map(|it| it.folder.clone()).or_else(|| model.engine.home()?.inside(adapter.facts().home));
        let home = home.ok_or_else(|| not_now("Deckhand doesn't know your home folder."))?;
        let path = launch::users_have(model, "PATH").ok_or_else(|| not_now("Deckhand doesn't know the environment of your shell yet."))?;
        let path = path.split(':').filter_map(|folder| Place::new(folder).ok()).collect();
        let conversation = if let Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) = &wish.talk { Some(conversation.clone()) } else { None };
        let own = model[Harnesses].started.get(&wish.agent).and_then(Row::last).map(|its| (its.child, its.conversation.clone()));
        let or_new = matches!(wish.talk, Talk::GoesOn { or_new: true, .. });
        Ok(Self { harness: wish.harness.clone(), home, conversation, folder: wish.folder.clone(), or_new, path, own })
    }
}
impl Work for Looks {
    type Made = Saw;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Saw, Refusal> {
        let adapter = adapter::of(&self.harness)?;
        let program = find_program(outside.files(), &self.path, adapter.facts());
        let conversation = self.conversation.as_ref().map(|it| adapter.find(outside, &self.home, Which::One(it)));
        let works_in = WorksIn::look(outside.files(), &self.folder);
        Ok(Saw { looked: self, program, conversation, works_in })
    }
}
/// The first on the user's `PATH`, as in their shell. (H2 looks where version managers keep it, too, and finds out which release it is.)
fn find_program(files: &mut dyn Files, path: &[Place], facts: &Facts) -> Sought {
    let mut trouble = None;
    for at in path.iter().filter_map(|folder| folder.inside(facts.program)) {
        match files.at(&at, Last::Followed) {
            Ok(found) => {
                if let Some(it) = found.is.filter(|it| it.kind == Kind::File && it.mode & 0o111 != 0) {
                    return Sought::There(Program { at, is: it.id, version: None });
                }
            }
            // (something else is where a folder should be)
            Err(why) if matches!(why.code(), ErrorCode::NotFound | ErrorCode::WrongKind) => {}
            Err(why) => trouble = Some(why),
        }
    }
    let unsure = |why: Refusal| Sought::Unsure(not_now(&format!("Deckhand couldn't look everywhere for {}. {}", facts.name, why.message())));
    trouble.map_or(Sought::NotThere, unsure)
}

// ---- what whoever starts one calls

/// Refuses what can be known already.
pub fn looks(cx: &Cx<'_>, wish: &Wish) -> Result<Looks, Refusal> {
    Looks::of(cx.model, wish, &asks(&cx.see(), wish, None)?)
}
/// What nobody can tell for certain and the user has to agree to: whoever has a command that starts an agent says it in its
/// `Handle::warns`. Each doubt is about one program, by its key: a yes about one is none about the next.
pub fn warns(model: &Model, wish: &Wish) -> Option<Warning> {
    Warning::all(doubts(model, wish).map(|(child, doubt)| Warning::new(&child.get(), doubt.words())))
}
/// What they have agreed to with that, for `Wish::warned`. **Only for the `run` of a command that has `warns`:** right before that it was
/// compared with what they read. What comes up later isn't among it, and is refused.
pub fn agreed(model: &Model, wish: &Wish) -> Vec<ChildKey> {
    doubts(model, wish).map(|(child, _)| child).collect()
}
fn doubts(model: &Model, wish: &Wish) -> impl Iterator<Item = (ChildKey, Doubt)> {
    let Others { has_it, doubts, .. } = started::others(model, wish, account(wish).ok().flatten().as_ref(), None);
    let by_hand = wish.by_hand;
    doubts.into_iter().filter(move |(_, doubt)| has_it.is_none() && !is_enough_to_say(by_hand, *doubt))
}
/// Somebody who sits at it needn't agree to go on beside a program of which only the conversation isn't known. They hear of it.
fn is_enough_to_say(by_hand: bool, doubt: Doubt) -> bool {
    by_hand && doubt == Doubt::Silent
}

/// The agent begins, or goes on: its rights, its record, its program and what that was started with, all in this unit or nothing.
/// `launch` says what becomes of the program.
pub fn start(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw) -> Result<Begun, Refusal> {
    let agent = wish.agent;
    let fresh = fresh(cx);
    let Planned { plan, way, program, own, asked: Asked { account, others, warnings, .. } } = plan(&cx.see(), wish, saw, &fresh)?;
    if others.own.is_some() {
        return Err(still_ending());
    }
    // (whoever agreed to go on beside somebody else's program agreed to nothing else)
    for (child, doubt) in others.doubts {
        if doubt == Doubt::Own || launch::is_lost(cx.model, child) {
            launch::given_up(cx, child);
        }
    }
    policy::begins(cx, agent, Origin::new(wish.by.clone(), wish.project, own.confinement, own.shell))?;
    let mut title = wish.title.clone();
    activity::known(cx, agent, |its| title = title.take().or(its.title.clone()));
    let known = Known { tab: wish.tab(), session: wish.session, placement: wish.placement, account: account.clone(), folder: Some(wish.folder.clone()), title, result_file: None };
    if activity::does(cx.model, agent).is_some() {
        activity::again(cx, agent, known, wish.anew);
    } else {
        let role = policy::rights_of(cx.model, &agent).expect("they have just begun").role;
        let parent = if let StartedBy::Agent { agent, .. } = wish.by { Some(agent) } else { None };
        activity::comes(cx, agent, activity::New { role, harness: wish.harness.clone(), parent, reporter: way.reporter, answers: wish.tab().is_none(), known });
    }
    let child = launch::start(cx, wish.owner.clone(), plan)?;
    activity::began(cx, agent, child);
    let is_given = way.can.first_prompt == Can::Yes;
    if is_given && wish.prompt.is_some() {
        activity::prompted(cx, agent);
    }
    let its = Started {
        child,
        harness: wish.harness.clone(),
        began: cx.now().wall,
        terminal: wish.size.is_some(),
        program,
        account,
        folder: wish.folder.clone(),
        works_in: Some(saw.works_in.clone()),
        conversation: own.conversation,
        reported: false,
        epoch: cx.model.engine.epoch(),
        confinement: own.confinement,
        chosen: wish.chosen.clone(),
    };
    if its.terminal {
        composer::is_new(cx, agent, child, &its.harness);
    }
    let runs = started::started(cx.model, agent).cloned();
    cx.model[Harnesses].started.insert(agent, Row { runs, begins: Some(its) });
    Ok(Begun { child, warnings, prompt: wish.prompt.clone().filter(|_| !is_given) })
}
/// **Ends the agent's program so that it can start again like this,** and only if it could: everything is asked that `start` asks.
/// It is for the program that was there when it was looked for, in the conversation that it was in: if either is another one by now, it
/// is `stale`. `Some`: this one ends. **Once it is gone (`launch::News::Gone`), look anew,** and then `start`. `None`: none runs, and
/// `start` can do it now.
pub fn restarts(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw) -> Result<Option<ChildKey>, Refusal> {
    let fresh = fresh(cx);
    let Planned { plan, asked, .. } = plan(&cx.see(), wish, saw, &fresh)?;
    launch::could(cx, plan)?;
    if let Some(child) = asked.others.own {
        activity::stops(cx, wish.agent, cx.caller.clone(), None);
        launch::end(cx, child);
    }
    Ok(asked.others.own)
}
/// (As `Ready::fresh` has it: a UUID that was drawn.)
fn fresh(cx: &mut Cx<'_>) -> String {
    let it = cx.nonce() + &cx.nonce();
    let variant = ["8", "9", "a", "b"][usize::from_str_radix(&it[16..17], 16).expect("hex") % 4];
    format!("{}-{}-4{}-{variant}{}-{}", &it[..8], &it[8..12], &it[13..16], &it[17..20], &it[20..])
}
fn still_ending() -> Refusal {
    not_now("Its last program is still ending.")
}

// ---- what comes before a start

/// What was asked before anybody looked at the disk.
struct Asked {
    adapter: &'static dyn Harness,
    account: Option<Account>,
    /// Nobody has the conversation for certain, and each doubt was agreed to or is in `warnings`.
    others: Others,
    warnings: Vec<Line>,
}
/// `began`: when the conversation did, as the disk says it.
fn asks(see: &See<'_>, wish: &Wish, began: Option<Wall>) -> Result<Asked, Refusal> {
    let adapter = adapter::of(&wish.harness)?;
    if let Placement::Sandbox(_) = wish.placement {
        return Err(Refusal::new(ErrorCode::NoSandbox, "Deckhand can't start anything in a sandbox yet."));
    }
    let facts = adapter.facts();
    if !ways(facts, wish.size.is_some()).any(|way| does(way, wish).is_ok()) {
        let none = || Refusal::new(ErrorCode::Unsupported, format!("{} runs only {} a terminal.", facts.name, if wish.size.is_some() { "without" } else { "in" }));
        return Err(ways(facts, wish.size.is_some()).next().map_or_else(none, |way| does(way, wish).expect_err("just seen")));
    }
    // (what an agent had stays its own: H3 knows who chose it)
    let (model, is_there) = (see.model, activity::is_there(see.model, wish.agent));
    facts.takes(&wish.chosen.flags, wish.by_hand || wish.gives_flags || is_there)?;
    let account = account(wish)?;
    if model[Harnesses].started.find(&wish.agent) == Some(Err(Unread)) || is_there && activity::does(model, wish.agent).is_none() {
        return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written what this agent is, and this one can't read it."));
    }
    let others = started::others(model, wish, account.as_ref(), began);
    if let Some((agent, child)) = others.has_it {
        return Err(is_taken(see, agent, child));
    }
    let new = others.doubts.iter().filter(|(child, _)| !wish.warned.contains(child));
    let (told, open): (Vec<_>, Vec<_>) = new.map(|(_, doubt)| *doubt).partition(|doubt| is_enough_to_say(wish.by_hand, *doubt));
    if let Some(doubt) = open.first() {
        return Err(not_now(&format!("{} The user can start it by hand and go on all the same.", doubt.words())));
    }
    let warnings = told.into_iter().map(|doubt| Line::cleaned(doubt.words())).collect();
    Ok(Asked { adapter, account, others, warnings })
}
/// Another agent has the conversation. Its tab is named to whoever may see it.
fn is_taken(see: &See<'_>, agent: AgentId, child: ChildKey) -> Refusal {
    let Some(launch::Start { owner, .. }) = see.model[Launches].get(child) else { return still_ending() };
    let tab = if let Owner::Tab(tab) = owner { Some(*tab) } else { None };
    let taken = Refusal::new(ErrorCode::StillRunning, if tab.is_some() { "It is open in another tab." } else { "Another agent is at it." });
    if activity::is_shown(see, agent) { taken.with(Detail::Held(HeldDetail { agent, tab })) } else { taken }
}
/// (H3 has the user's accounts, and what their projects chose. Until then there are none.)
fn account(wish: &Wish) -> Result<Option<Account>, Refusal> {
    let none = |name: &AccountName| Refusal::new(ErrorCode::NotFound, format!("There is no account {name} of {}.", wish.harness));
    wish.chosen.account.as_ref().map_or(Ok(None), |name| Err(none(name)))
}
fn ways(facts: &Facts, terminal: bool) -> impl Iterator<Item = &'static Way> + use<> {
    facts.ways.iter().filter(move |way| way.terminal == terminal)
}
/// The way in which this release runs. One that nobody could tell counts as a new one.
pub(super) fn way(facts: &Facts, terminal: bool, version: Option<Release>) -> Option<&'static Way> {
    ways(facts, terminal).find(|way| version.is_none_or(|version| way.from <= version))
}
/// Whether that way has all that is wished.
fn does(way: &Way, wish: &Wish) -> Result<(), Refusal> {
    let (can, chosen) = (&way.can, &wish.chosen);
    let talk = match wish.talk {
        Talk::New => Can::Yes,
        Talk::GoesOn { .. } => can.goes_on,
        Talk::CopyOf(_) => can.copies,
    };
    // (a prompt that it takes only later is kept for it)
    let prompt = if let Can::NotYet(_) = can.first_prompt { Can::Yes } else { can.first_prompt };
    let wants = [(true, talk), (wish.prompt.is_some(), prompt), (chosen.model.is_some(), can.model), (chosen.thinking.is_some(), can.thinking)];
    wants.into_iter().filter(|(is_wanted, _)| *is_wanted).try_for_each(|(_, can)| can.or_refused())
}

struct Planned {
    plan: LaunchPlan,
    way: &'static Way,
    program: Program,
    /// (What it is started with is in the plan by now.)
    own: Own,
    asked: Asked,
}
/// **What a wish comes to, by what is so now.** It changes nothing.
fn plan(see: &See<'_>, wish: &Wish, saw: &Saw, fresh: &str) -> Result<Planned, Refusal> {
    let on_disk = saw.conversation.as_ref();
    let began = on_disk.and_then(|found| found.them.first()?.began);
    let mut asked = asks(see, wish, began)?;
    if Looks::of(see.model, wish, &asked)? != saw.looked {
        return Err(Refusal::new(ErrorCode::Stale, "Meanwhile it is to start with something else than what was looked for."));
    }
    let (adapter, facts) = (asked.adapter, asked.adapter.facts());
    let program = match &saw.program {
        Sought::There(program) => program,
        Sought::NotThere => return Err(Refusal::new(ErrorCode::NotInstalled, format!("{} isn't installed.", facts.name))),
        Sought::Unsure(why) => return Err(why.clone()),
    };
    let terminal = wish.size.is_some();
    let way = way(facts, terminal, program.version).ok_or_else(|| {
        let oldest = ways(facts, terminal).map(|way| way.from).min().expect("one has been found that does it");
        let has = program.version.expect("one that nobody can tell counts as new");
        Refusal::new(ErrorCode::NotInstalled, format!("{} {} is too old: Deckhand can start {} and later.", facts.name, said(has), said(oldest)))
    })?;
    does(way, wish)?;
    if program.version.is_none() {
        asked.warnings.push(Line::cleaned(&format!("Deckhand can't tell which release of {} this is.", facts.name)));
    }
    let mut now = wish.clone();
    if let Some(picked) = &wish.picked {
        asked.warnings.extend(picked.warnings.iter().cloned());
        // (what somebody said themselves was asked above. What only the profile says it does without, if it has to)
        let can = |can: Can, is: &Option<Line>, said: &Option<Line>, warnings: &mut Vec<Line>| {
            let is = is.clone().filter(|_| can == Can::Yes);
            if let (None, None, Can::No(words)) = (&is, said, can) {
                warnings.push(Line::cleaned(words));
            }
            is
        };
        now.chosen.model = can(way.can.model, &picked.model, &wish.chosen.model, &mut asked.warnings);
        now.chosen.thinking = can(way.can.thinking, &picked.thinking, &wish.chosen.thinking, &mut asked.warnings);
    }
    if !matches!(wish.talk, Talk::New) {
        let found = on_disk.expect("a worker has looked for it");
        if found.them.is_empty() {
            found.whole.clone()?;
            if !saw.looked.or_new {
                return Err(Refusal::new(ErrorCode::Gone, "This conversation isn't there any more."));
            }
            now.talk = Talk::New;
        }
    }
    // What it may have, whoever has it go on: as `policy` will say it once this agent has begun.
    let may = policy::would(see.model, &wish.agent, &Origin::new(wish.by.clone(), wish.project, Confinement::None, true))?;
    let (mut confine, mut shell) = (may.all().confinement, may.all().shell);
    let prompt = wish.prompt.as_ref().filter(|_| way.can.first_prompt == Can::Yes);
    if wish.unwatched && facts.takes(&wish.chosen.flags, false).is_err() {
        now.chosen.flags.clear();
        if let Some(before) = policy::origin(see.model, &wish.agent) {
            (confine, shell) = (confine.max(before.confinement).min(Confinement::ReadOnly), shell && before.shell);
        }
    }
    let wish = &now;
    let mut own = adapter.plan(&Ready { wish, way, program, account: asked.account.as_ref(), prompt, confine, shell, tools: wish.picked.as_ref().map(|it| &it.tools), fresh })?;
    if !keeps(own.confinement, confine) || own.shell && !shell {
        return Err(Refusal::new(ErrorCode::CantNarrow, format!("{} can't be kept to less than it has, and this one was to have less.", facts.name)));
    }
    let lacks = lacks(wish, own.shell);
    if !lacks.is_empty() {
        return Err(Refusal::new(ErrorCode::MissingTools, format!("{} doesn't have {}.", facts.name, lacks.join(", "))));
    }
    let speaks = Speaks { speaker: Speaker::Agent(wish.agent), tab: wish.tab(), session: wish.session };
    let is_for = if may.role == AgentRole::Job { For::Nobody { path: None, passes: vec![] } } else { For::User };
    let env = Env { is_for, sets: std::mem::take(&mut own.sets) };
    let spec = Spec { program: program.at.clone(), args: std::mem::take(&mut own.args), folder: wish.folder.clone(), env };
    let plan = LaunchPlan { spec, role: wish.size.map_or(Role::Stdio, Role::Terminal), placement: wish.placement, speaks: Some(speaks) };
    own.conversation = wish.goes_on().map(|(conversation, _)| conversation.clone()).or(own.conversation);
    Ok(Planned { plan, way, program: program.clone(), own, asked })
}
fn said(Release { major, minor, patch }: Release) -> String {
    format!("{major}.{minor}.{patch}")
}
/// Whether a program that is confined like `is` can do no more than one that was to be confined like `to`. If nobody knows what
/// whoever starts it is kept from, that counts as read-only. If nobody knows it of the program, that keeps it from nothing.
pub(super) fn keeps(is: Confinement, to: Confinement) -> bool {
    to == Confinement::None || is != Confinement::NotKnown && is >= to.min(Confinement::ReadOnly)
}
/// Those of Deckhand's own tools that this harness isn't given. (Which ones really came, and what the harness has itself, only its
/// integration can say: H7.)
fn lacks(wish: &Wish, shell: bool) -> Vec<String> {
    let has = Profile { harness: tools::Harness::of(&wish.harness), shell }.tools();
    let lacks = Tool::all().into_iter().filter(|tool| !has.contains(tool)).map(Tool::name);
    lacks.filter(|name| wish.tools.iter().any(|wants| wants.as_str() == name)).collect()
}
