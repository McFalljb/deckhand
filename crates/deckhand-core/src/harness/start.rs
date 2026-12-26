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
//! | somebody else has the conversation: `started` | `still_running`, `busy` |
//! | its program isn't there, or too old | `not_installed`. If it couldn't be looked for everywhere, `busy` |
//! | the conversation isn't on the disk | `gone`. If it couldn't be looked for everywhere, why |
//! | it may not be there | as `policy` says it |
//! | it can't be kept to what its starter gives it | `cant_narrow` |
//! | it doesn't have a tool that it needs | `missing_tools` |
//! | the holder can't now | as `launch` says it |
//!
//! **One agent starts again** in the same way: its old program is ended first, as two would write into one conversation. So nothing is
//! ended before `could` has said that the new one can start.

use std::{fmt, time::Duration};

use deckhand_holder_wire::{
    ChildKey,
    launch::{Role, Size},
};
use deckhand_protocol::{
    agent::Confinement,
    caller::Placement,
    catalogue::tools::{self, Profile, Tool},
    error::{Detail, ErrorCode, HeldDetail, Refusal},
    id::{AgentId, ConversationId, ProjectId, SessionId, TabId},
    text::{AccountName, HarnessId, Line, Text, Wall},
    version::Release,
};
use serde::{Deserialize, Serialize};

use super::{
    adapter::{self, Can, Facts, Found, Harness, Own, Ready, Way, Which},
    started::{self, Held, Started},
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
    launch::{self, Env, For, LaunchPlan, MayRun, Owner, Speaker, Speaks, Spec},
    model::{Model, place::Place},
    policy::{self, Origin, StartedBy},
    views::See,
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
    /// What `warns` says was in the question to the user, and they agreed. **So only a command says yes here, whose `Handle::warns` has
    /// it.** Nobody can be asked for a job: no.
    pub warned: bool,
    pub project: Option<ProjectId>,
    pub folder: Place,
    pub placement: Placement,
    pub is_for: For,
    /// `None`: that of one that goes on stays.
    pub title: Option<Title>,
    pub talk: Talk,
    pub chosen: Chosen,
    pub prompt: Option<Text>,
    /// Without these it isn't started.
    pub tools: Vec<Line>,
    /// `None`: it has no terminal.
    pub size: Option<Size>,
}
#[derive(Clone, PartialEq)]
pub enum Talk {
    New,
    /// `began`: when that was, if somebody knows.
    GoesOn {
        conversation: ConversationId,
        began: Option<Wall>,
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
        if let Talk::GoesOn { conversation, began } = &self.talk { Some((conversation, *began)) } else { None }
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
    pub program: Sought,
    /// If it is to go on with one, or with a copy.
    pub conversation: Option<Found>,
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
#[derive(Debug, PartialEq)]
pub struct Looks {
    harness: HarnessId,
    /// The folders on the user's `PATH`.
    path: Vec<Place>,
    home: Place,
    conversation: Option<ConversationId>,
}
impl Work for Looks {
    type Made = Saw;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Saw, Refusal> {
        let adapter = adapter::of(&self.harness)?;
        let program = find_program(outside.files(), &self.path, adapter.facts());
        let conversation = self.conversation.map(|it| adapter.find(outside, &self.home, Which::One(&it)));
        Ok(Saw { program, conversation })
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
    let unsure = |why: Refusal| Sought::Unsure(Refusal::new(ErrorCode::Busy, format!("Deckhand couldn't look everywhere for {}. {}", facts.name, why.message())));
    trouble.map_or(Sought::NotThere, unsure)
}

// ---- what whoever starts one calls

/// Refuses what can be known already.
pub fn looks(cx: &Cx<'_>, wish: &Wish) -> Result<Looks, Refusal> {
    let Asked { adapter, account, .. } = asks(&cx.see(), wish, None)?;
    let not_now = |why: &str| Refusal::new(ErrorCode::Busy, why);
    let path = launch::users_have(cx.model, "PATH").ok_or_else(|| not_now("Deckhand doesn't know the environment of your shell yet."))?;
    let home = account.map(|it| it.folder).or_else(|| cx.model.engine.home()?.inside(adapter.facts().home));
    Ok(Looks {
        harness: wish.harness.clone(),
        path: path.split(':').filter_map(|folder| Place::new(folder).ok()).collect(),
        home: home.ok_or_else(|| not_now("Deckhand doesn't know your home folder."))?,
        conversation: match &wish.talk {
            Talk::New => None,
            Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) => Some(conversation.clone()),
        },
    })
}
/// What nobody can tell for certain and the user has to agree to: whoever has a command that starts an agent says it in its
/// `Handle::warns`, and then `Wish::warned`. (Somebody who sits at it needn't be asked whether another agent has the conversation that
/// hasn't said which it has: they get that as a warning.)
pub fn warns(model: &Model, wish: &Wish) -> Option<Warning> {
    let account = account(wish).ok().flatten();
    let doubts = started::others(model, wish, account.as_ref(), None);
    Warning::all(doubts.into_iter().filter(|(_, held)| !is_enough_to_say(wish, held)).filter_map(|(agent, held)| {
        let programs: Vec<_> = if let Held::NobodyKnows(programs) = &held { programs.iter().map(|child| child.get()).collect() } else { vec![] };
        Some(Warning::new(&(agent, programs), held.doubt()?))
    }))
}
fn is_enough_to_say(wish: &Wish, held: &Held) -> bool {
    wish.by_hand && *held == Held::MayHaveIt
}

/// The agent begins, or goes on: its rights, its record, its program and what that was started with, all in this unit or nothing.
/// `launch` says what becomes of the program.
pub fn start(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw) -> Result<Begun, Refusal> {
    let agent = wish.agent;
    let fresh = fresh(cx);
    let Planned { plan, started, way, shell, warnings, gives_up } = plan(&cx.see(), wish, saw, &fresh)?;
    if started::may_run(cx.model, agent) == MayRun::Yes {
        return Err(still_ending());
    }
    gives_up.into_iter().for_each(|child| launch::given_up(cx, child));
    policy::begins(cx, agent, Origin::new(wish.by.clone(), wish.project, started.confinement, shell))?;
    let mut title = wish.title.clone();
    activity::known(cx, agent, |its| title = title.take().or(its.title.clone()));
    let known = Known { tab: wish.tab(), session: wish.session, placement: wish.placement, account: started.account.clone(), folder: Some(wish.folder.clone()), title };
    if activity::does(cx.model, agent).is_some() {
        activity::again(cx, agent, known);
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
    let began = cx.now().wall;
    cx.model.harness.started.insert(agent, Started { programs: vec![child], began, ..started });
    Ok(Begun { child, warnings, prompt: wish.prompt.clone().filter(|_| !is_given) })
}
/// Whether an agent that runs could start again like this, once it has ended: asked right before it is ended. Nothing has begun.
pub fn could(cx: &mut Cx<'_>, wish: &Wish, saw: &Saw) -> Result<(), Refusal> {
    let fresh = fresh(cx);
    let planned = plan(&cx.see(), wish, saw, &fresh)?;
    launch::could(cx, planned.plan)
}
/// (As `Ready::fresh` has it: a UUID that was drawn.)
fn fresh(cx: &mut Cx<'_>) -> String {
    let it = cx.nonce() + &cx.nonce();
    let variant = ["8", "9", "a", "b"][usize::from_str_radix(&it[16..17], 16).expect("hex") % 4];
    format!("{}-{}-4{}-{variant}{}-{}", &it[..8], &it[8..12], &it[13..16], &it[17..20], &it[20..])
}
fn still_ending() -> Refusal {
    Refusal::new(ErrorCode::Busy, "Its last program is still ending.")
}

// ---- what comes before a start

/// What was asked before anybody looked at the disk.
struct Asked {
    adapter: &'static dyn Harness,
    account: Option<Account>,
    warnings: Vec<Line>,
    /// The programs of which nobody knows whether they run, and the user has agreed to go on.
    gives_up: Vec<ChildKey>,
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
    facts.takes(&wish.chosen.flags)?;
    let account = account(wish)?;
    let (mut warnings, mut gives_up) = (vec![], vec![]);
    for (agent, held) in started::others(see.model, wish, account.as_ref(), began) {
        let is_agreed = wish.warned || is_enough_to_say(wish, &held);
        match (&held, held.doubt()) {
            (_, None) => return Err(is_taken(see, agent.expect("somebody has it"))),
            (_, Some(doubt)) if !is_agreed => return Err(Refusal::new(ErrorCode::Busy, format!("{doubt} The user can start it by hand and go on all the same."))),
            (Held::NobodyKnows(programs), _) => gives_up.extend(programs),
            (_, Some(doubt)) => warnings.push(Line::cleaned(doubt)),
        }
    }
    Ok(Asked { adapter, account, warnings, gives_up })
}
/// Another agent has the conversation. Its tab is named to whoever may see it.
fn is_taken(see: &See<'_>, agent: AgentId) -> Refusal {
    let Some(owner) = started::owner(see.model, agent) else { return still_ending() };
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
    /// All but its program.
    started: Started,
    way: &'static Way,
    shell: bool,
    warnings: Vec<Line>,
    gives_up: Vec<ChildKey>,
}
/// **What a wish comes to, by what is so now.** It changes nothing.
fn plan(see: &See<'_>, wish: &Wish, saw: &Saw, fresh: &str) -> Result<Planned, Refusal> {
    let on_disk = saw.conversation.as_ref();
    let began = on_disk.and_then(|found| found.them.first()?.began);
    let Asked { adapter, account, mut warnings, gives_up } = asks(see, wish, began)?;
    let facts = adapter.facts();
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
        warnings.push(Line::cleaned(&format!("Deckhand can't tell which release of {} this is.", facts.name)));
    }
    if !matches!(wish.talk, Talk::New) {
        let found = on_disk.expect("a worker has looked for it");
        if found.them.is_empty() {
            found.whole.clone()?;
            return Err(Refusal::new(ErrorCode::Gone, "This conversation isn't there any more."));
        }
    }
    // What it may have, whoever has it go on: as `policy` will say it once this agent has begun.
    let most = policy::would(see.model, &wish.agent, &Origin::new(wish.by.clone(), wish.project, Confinement::None, true))?.all();
    let (confine, shell) = (most.confinement, most.shell);
    let prompt = wish.prompt.as_ref().filter(|_| way.can.first_prompt == Can::Yes);
    let own = adapter.plan(&Ready { wish, way, program, account: account.as_ref(), prompt, confine, shell, fresh })?;
    let Own { args, sets, conversation, confinement, shell: has_shell } = own;
    if !keeps(confinement, confine) || has_shell && !shell {
        return Err(Refusal::new(ErrorCode::CantNarrow, format!("{} can't be kept to less than it has, and this one was to have less.", facts.name)));
    }
    let lacks = lacks(wish, has_shell);
    if !lacks.is_empty() {
        return Err(Refusal::new(ErrorCode::MissingTools, format!("{} doesn't have {}.", facts.name, lacks.join(", "))));
    }
    let speaks = Speaks { speaker: Speaker::Agent(wish.agent), tab: wish.tab(), session: wish.session };
    let spec = Spec { program: program.at.clone(), args, folder: wish.folder.clone(), env: Env { is_for: wish.is_for.clone(), sets } };
    let started = Started {
        harness: wish.harness.clone(),
        programs: vec![],
        began: Wall::at(0),
        terminal,
        program: program.clone(),
        account,
        folder: wish.folder.clone(),
        conversation: wish.goes_on().map(|(conversation, _)| conversation.clone()).or(conversation),
        confinement,
        chosen: wish.chosen.clone(),
    };
    let plan = LaunchPlan { spec, role: wish.size.map_or(Role::Stdio, Role::Terminal), placement: wish.placement, speaks: Some(speaks) };
    Ok(Planned { plan, started, way, shell: has_shell, warnings, gives_up })
}
fn said(Release { major, minor, patch }: Release) -> String {
    format!("{major}.{minor}.{patch}")
}
/// Whether a program that is confined like `is` can do no more than one that was to be confined like `to`. If nobody knows what
/// whoever starts it is kept from, that counts as read-only. If nobody knows it of the program, that keeps it from nothing.
fn keeps(is: Confinement, to: Confinement) -> bool {
    to == Confinement::None || is != Confinement::NotKnown && is >= to.min(Confinement::ReadOnly)
}
/// Those of Deckhand's own tools that this harness isn't given. (Which ones really came, and what the harness has itself, only its
/// integration can say: H7.)
fn lacks(wish: &Wish, shell: bool) -> Vec<String> {
    let has = Profile { harness: tools::Harness::of(&wish.harness), shell }.tools();
    let lacks = Tool::all().into_iter().filter(|tool| !has.contains(tool)).map(Tool::name);
    lacks.filter(|name| wish.tools.iter().any(|wants| wants.as_str() == name)).collect()
}
