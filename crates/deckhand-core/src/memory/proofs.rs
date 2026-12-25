//! Who sees and changes what is as plan §3.16 C says it, for every kind of row and everybody who can ask; a query with the same sets
//! finds the same; nobody gets more by having less; and what the user set lasts.

use std::{collections::BTreeMap, time::Duration};

use deckhand_files::sqlite;
use deckhand_protocol::{
    agent::Confinement,
    caller::AgentRole,
    command::{
        desk::PolicySet,
        library::{MemoryLinkProjects, MemorySetEnabled, MemorySetRetention},
    },
    error::ErrorCode,
    plugin::PluginCapability,
    policy::{AgentRights, Bounds, Capability, Control, Decision, Level, Policies, Policy, PolicyCapability, PolicyChange, PolicyPreset, PolicyReach, Reach},
    text::{HarnessId, Sha256},
    view::{MemoryLink, ViewName},
    which,
};
use serde_json::{Value, json};

use super::{joins::Looked, *};
use crate::{
    engine::{
        Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        on,
        testing::{
            Desk, Ends,
            Heard::{self, *},
            Someone,
        },
        tokens::{self, Gets, Good, Token},
    },
    policy::{self, Origin, StartedBy},
};

fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}
fn project(n: u64) -> ProjectId {
    ProjectId::here(n)
}
fn sign_in(harness: &str, folder: Option<&str>) -> SignIn {
    SignIn { harness: HarnessId::new(harness).unwrap(), folder: folder.map(place) }
}
fn conversation(name: &str) -> ConversationId {
    ConversationId::named(name).unwrap()
}

// ---- the world that they are in

const SITE: u64 = 1;
/// The same folder in a worktree of the repository.
const SITE_FIX: u64 = 2;
/// Beside it in the same repository, and linked to it.
const SHOP: u64 = 3;
/// Linked to the shop, and not to the site.
const API: u64 = 4;
const OTHER: u64 = 5;
const MONO: u64 = 6;
const FOLDERS: [(u64, &str); 6] = [(SITE, "/w/mono/site"), (SITE_FIX, "/w/mono-fix/site"), (SHOP, "/w/mono/shop"), (API, "/srv/api"), (OTHER, "/srv/other"), (MONO, "/w/mono")];

/// The world changes, and memory is told.
fn finds(desk: &mut Desk, change: impl Fn(&mut joins::World)) {
    desk.does(|cx| {
        let mut world = cx.model.memory.world.get(&()).unwrap().clone();
        change(&mut world);
        cx.model.memory.world.insert((), world);
    });
}
/// What is told again to every core, and what a worker finds.
fn tells(cx: &mut Cx<'_>) {
    let checkouts = || vec![(place("/w/mono"), true), (place("/w/mono-fix"), false)];
    let in_repository = |top: &str| Looked { checkout: Some((place(top), place("/w/mono/.git"))), on_record: checkouts() };
    let looked = FOLDERS.map(|(_, folder)| {
        let top = ["/w/mono-fix", "/w/mono"].into_iter().find(|top| place(top).way_to(&place(folder)).is_some());
        (place(folder), top.map_or(Looked::default(), in_repository))
    });
    let world = joins::World { projects: FOLDERS.map(|(n, folder)| (project(n), place(folder))).into(), agents: agents(cx), looked: looked.into() };
    cx.model.memory.world.insert((), world);
    signs_in(cx, [sign_in("claude", Some("/acc/chosen")), sign_in("codex", Some("/acc/codex")), sign_in("pi", None)]);
}
/// Where this test has put agents.
fn agents(cx: &Cx<'_>) -> BTreeMap<AgentId, ProjectId> {
    cx.model.memory.world.get(&()).map(|world| world.agents.clone()).unwrap_or_default()
}
/// An agent that runs with an account of its own, which isn't the one that the user has chosen.
fn begins(cx: &mut Cx<'_>, agent: AgentId, role: AgentRole, at: Option<u64>, confinement: Confinement) -> Caller {
    // (it goes on after a restart, and nobody has to say anything of its rights then)
    if policy::rights_of(cx.model, &agent).is_none() {
        policy::begins(cx, agent, Origin::new(StartedBy::User { role }, at.map(project), confinement, true)).unwrap();
    }
    let mut world = cx.model.memory.world.get(&()).unwrap().clone();
    world.agents.extend(at.map(|at| (agent, project(at))));
    cx.model.memory.world.insert((), world);
    runs(cx, agent);
    Caller::Agent { agent, role }
}
fn runs(cx: &mut Cx<'_>, agent: AgentId) {
    works_as(cx, agent, Some(RunsAs { sign_in: sign_in("claude", Some("/acc/own")), conversation: Some(conversation("mine")) }));
}
/// A core with all of that, *Agent memory* on, and two links.
fn a_desk() -> (Desk, Someone) {
    let mut desk = Desk::new();
    desk.does(tells);
    let mut window = desk.window();
    desk.asks(&mut window, MemorySetEnabled { on: true });
    assert_eq!(desk.answer(&mut window), Done);
    for (one, other) in [(SITE, SHOP), (SHOP, API)] {
        assert_eq!(links(&mut desk, &mut window, one, other, true), Done);
    }
    (desk, window)
}
fn links(desk: &mut Desk, window: &mut Someone, one: u64, other: u64, linked: bool) -> Heard {
    desk.asks(window, MemoryLinkProjects { project: project(one), other: project(other), linked });
    desk.answer(window)
}

// ---- the table

struct Thing {
    name: String,
    owner: Owner,
    is: Is,
}
enum Is {
    Note { locked: bool },
    Skill,
    Speech(Chat),
    Call(Chat),
}
impl Thing {
    fn row(&self) -> Row<'_> {
        let what = match &self.is {
            Is::Note { locked } => What::Note { locked: *locked },
            Is::Skill => What::Skill,
            Is::Speech(chat) => What::Speech(chat),
            Is::Call(chat) => What::Call(chat),
        };
        Row { owner: &self.owner, what }
    }
}
/// As an agent sees them that is in the site, or in its worktree.
fn owners() -> [(&'static str, Owner); 12] {
    let (folder, project) = (|path: &str| Owner::Folder(place(path)), |path: &str| Owner::Project(place(path)));
    [
        ("everyone", Owner::Everyone),
        ("a folder around it", folder("/w")),
        ("the folder above", folder("/w/mono")),
        ("another folder", folder("/srv")),
        ("the worktree's folder", folder("/w/mono-fix")),
        ("its project", project("/w/mono/site")),
        ("the whole repository", project("/w/mono")),
        ("the worktree itself", project("/w/mono-fix/site")),
        ("a linked one", project("/w/mono/shop")),
        ("one linked to that", project("/srv/api")),
        ("another project", project("/srv/other")),
        ("nobody", Owner::Unknown),
    ]
}
fn sign_ins() -> [(&'static str, SignIn); 6] {
    [
        ("own", sign_in("claude", Some("/acc/own"))),
        ("claude", sign_in("claude", Some("/acc/chosen"))),
        ("codex", sign_in("codex", Some("/acc/codex"))),
        ("codex not chosen", sign_in("codex", Some("/acc/codex-2"))),
        ("pi", sign_in("pi", None)),
        ("not told", sign_in("copilot", None)),
    ]
}
/// Every kind of row, of every owner and with every sign-in. The chat that the agent is in itself is nobody's, so that it is seen for no
/// other reason; and one with its id is another account's.
fn things() -> Vec<Thing> {
    let mut all = vec![];
    for (name, owner) in owners() {
        let mut thing = |what: &str, is| all.push(Thing { name: format!("{what}: {name}"), owner: owner.clone(), is });
        thing("note", Is::Note { locked: false });
        thing("locked note", Is::Note { locked: true });
        thing("skill", Is::Skill);
        for (with, sign_in) in sign_ins() {
            let chat = Chat { sign_in, conversation: conversation("another") };
            thing(&format!("speech with {with}"), Is::Speech(chat.clone()));
            thing(&format!("call with {with}"), Is::Call(chat));
        }
    }
    for (name, folder) in [("own chat", "/acc/own"), ("another account's chat with its id", "/acc/chosen")] {
        let chat = Chat { sign_in: sign_in("claude", Some(folder)), conversation: conversation("mine") };
        all.push(Thing { name: format!("speech in {name}"), owner: Owner::Unknown, is: Is::Speech(chat.clone()) });
        all.push(Thing { name: format!("call in {name}"), owner: Owner::Unknown, is: Is::Call(chat) });
    }
    all
}

/// What somebody may, in the plan's words: names of owners and sign-ins, or `*` for all there are.
#[derive(Clone, Copy, Default)]
struct May {
    notes: &'static str,
    skills: &'static str,
    speech: &'static str,
    calls: &'static str,
    with: &'static str,
    own_chat: bool,
    changes: &'static str,
    changes_locked: &'static str,
}
impl May {
    /// By the names alone, and by nothing that the code has.
    fn says(&self, act: Act, name: &str) -> bool {
        let has = |list: &str, it: &str| list == "*" || list.split(", ").any(|one| one == it);
        let Some((what, owner)) = name.split_once(": ") else {
            let is_own = name.ends_with("in own chat");
            // (whoever sees everything sees nobody's chats, too)
            return act == Act::See && (is_own && self.own_chat || self.speech == "*" && (self.with == "*" || !is_own && has(self.with, "claude")));
        };
        match (act, what) {
            (Act::See, "note" | "locked note") => has(self.notes, owner),
            (Act::See, "skill") => has(self.skills, owner),
            (Act::Change, "note") => has(self.changes, owner),
            (Act::Change, "locked note") => has(self.changes_locked, owner),
            (Act::Change, _) => false,
            (Act::See, _) => {
                let (kind, with) = what.split_once(" with ").unwrap();
                has(if kind == "speech" { self.speech } else { self.calls }, owner) && has(self.with, with)
            }
        }
    }
    /// Each cell that is wrong, by its name.
    fn wrong(&self, sees: &Sees) -> Vec<String> {
        let cells = things().into_iter().flat_map(|thing| [Act::See, Act::Change].map(|act| (act, sees.may(act, &thing.row()), self.says(act, &thing.name), thing.name.clone())));
        cells.filter(|(_, is, should, _)| is != should).map(|(act, is, _, name)| format!("{act:?} {name}: {is}")).collect()
    }
}

/// "Chats and notes of its project and of projects linked directly to it; notes for everyone; notes of a folder that holds its project.
/// From a linked project's chats only what was said, never tool output." It changes "notes of its own project that aren't locked".
const IN_A_PROJECT: May = May {
    notes: "everyone, a folder around it, the folder above, its project, a linked one",
    skills: "everyone, a folder around it, the folder above, its project",
    speech: "its project, a linked one",
    calls: "its project",
    with: "own, codex, pi",
    own_chat: true,
    changes: "its project",
    changes_locked: "",
};
/// `SameProject` "leaves linked projects out", and so does the start-up text.
const WITHOUT_LINKS: May = May { notes: "everyone, a folder around it, the folder above, its project", speech: "its project", ..IN_A_PROJECT };
/// "Everything on this machine", and it changes "everything that isn't locked".
const ATLAS: May = May { notes: "*", skills: "*", speech: "*", calls: "*", with: "*", own_chat: true, changes: "*", changes_locked: "" };
/// "Everything", and it changes "everything, locks included".
const USER: May = May { changes_locked: "*", ..ATLAS };
/// "What its permissions allow, never more than the user." Of chats those of the accounts that the user has chosen, as in v1.
const ELSEWHERE: May = May { with: "claude, codex, pi", own_chat: false, ..ATLAS };
const NOTHING: May = May { notes: "", skills: "", speech: "", calls: "", with: "", own_chat: false, changes: "", changes_locked: "" };
/// "Nothing, unless the matrix gives it memory, and then notes for everyone."
const OUTSIDE: May = May { notes: "everyone", ..NOTHING };
/// "Without a project: notes for everyone." (Skills for everyone are none of any project's, either.)
const JOB_NOWHERE: May = May { skills: "everyone", ..OUTSIDE };
const AGENT_NOWHERE: May = May { own_chat: true, ..JOB_NOWHERE };
/// It is in a project and may change nothing.
const READS: May = May { changes: "", ..IN_A_PROJECT };

struct Case {
    name: &'static str,
    /// What the user has chosen for all.
    set: Vec<PolicyChange>,
    who: Box<dyn Fn(&mut Cx<'_>) -> Caller>,
    asked: May,
    unasked: May,
    at_start: May,
}
fn me() -> AgentId {
    AgentId::here(1)
}
/// Of another machine, where everything is allowed, to get here too, but for what `changes` say.
fn guest(role: AgentRole, changes: Vec<PolicyChange>) -> Box<dyn Fn(&mut Cx<'_>) -> Caller> {
    Box::new(move |cx| {
        let mut there = Policies::new(Policy::preset(Level::Free));
        let gets_here = PolicyChange::Reach(PolicyReach { role, reach: Reach::PairedMachines });
        [&gets_here].into_iter().chain(&changes).for_each(|change| there.change(None, change.clone()).unwrap());
        let rights = Box::new(there.rights(None, role, Confinement::None, true).unwrap());
        let agent: AgentId = "agt_1@0707070707070707".parse().unwrap();
        policy::begins(cx, agent, Origin::new(StartedBy::Elsewhere { rights }, None, Confinement::None, true)).unwrap();
        // (also if somebody took it for one of this machine)
        let mut world = cx.model.memory.world.get(&()).unwrap().clone();
        world.agents.insert(agent, project(SITE));
        cx.model.memory.world.insert((), world);
        runs(cx, agent);
        Caller::Agent { agent, role }
    })
}
fn plugin(may: Vec<PluginCapability>) -> Box<dyn Fn(&mut Cx<'_>) -> Caller> {
    Box::new(move |cx| {
        let caller = Caller::Plugin { plugin: "keel".parse().unwrap() };
        let gets = Gets::Plugin { package: Sha256([1; 32]), may: may.clone() };
        tokens::give(cx, Token { caller: caller.clone(), gets, tab: None, session: None, good: Good::Anywhere });
        caller
    })
}
fn cases() -> Vec<Case> {
    use AgentRole::*;
    let mut all = vec![];
    let memory = |role, decision| PolicyChange::Capability(PolicyCapability { role, capability: Capability::Memory, decision });
    let reach = |role, reach| PolicyChange::Reach(PolicyReach { role, reach });
    let strict = || vec![PolicyChange::Preset(PolicyPreset { preset: Level::Strict, role: None })];

    // Agents of this machine. What differs when nobody asked: `unasked`, and at the start: `at_start`.
    let mut agent = |name, role, at: Option<u64>, confinement, set: Vec<PolicyChange>, [asked, unasked, at_start]: [May; 3]| {
        all.push(Case { name, set, who: Box::new(move |cx| begins(cx, me(), role, at, confinement)), asked, unasked, at_start });
    };
    let (free, in_site, only_reads) = (Confinement::None, Some(SITE), [READS, READS, May { changes: "", ..WITHOUT_LINKS }]);
    let near = [IN_A_PROJECT, IN_A_PROJECT, WITHOUT_LINKS];
    agent("an agent in a project", TabAgent, in_site, free, vec![], near);
    agent("an agent in a worktree of it", TabAgent, Some(SITE_FIX), free, vec![], near);
    agent("a sandboxed agent", TabAgent, in_site, Confinement::Sandboxed, vec![], near);
    agent("an agent that only reads", TabAgent, in_site, Confinement::ReadOnly, vec![], only_reads);
    agent("an agent in no project", TabAgent, None, free, vec![], [AGENT_NOWHERE; 3]);
    agent("Atlas", Atlas, None, free, vec![], [ATLAS, ATLAS, AGENT_NOWHERE]);
    agent("a job in a project", Job, in_site, free, vec![], near);
    agent("a job in a worktree of it", Job, Some(SITE_FIX), free, vec![], near);
    agent("a job in no project", Job, None, free, vec![], [JOB_NOWHERE; 3]);
    agent("a job that only reads", Job, in_site, Confinement::ReadOnly, vec![], only_reads);
    agent("a job of which nobody knows whether it only reads", Job, in_site, Confinement::NotKnown, vec![], only_reads);
    // The capability
    agent("an agent without memory", TabAgent, in_site, free, vec![memory(TabAgent, Decision::Deny)], [NOTHING; 3]);
    agent("Atlas without memory", Atlas, None, free, vec![memory(Atlas, Decision::Deny)], [NOTHING; 3]);
    agent("an agent that asks first", TabAgent, in_site, free, vec![memory(TabAgent, Decision::Ask)], [IN_A_PROJECT, NOTHING, NOTHING]);
    agent("Atlas that asks first", Atlas, None, free, vec![memory(Atlas, Decision::Ask)], [ATLAS, NOTHING, NOTHING]);
    agent("a job that would have to ask", Job, in_site, free, vec![memory(Job, Decision::Ask)], [NOTHING; 3]);
    agent("an agent on Strict", TabAgent, in_site, free, strict(), only_reads);
    agent("Atlas on Strict", Atlas, None, free, strict(), [May { changes: "", ..ATLAS }, May { changes: "", ..ATLAS }, AGENT_NOWHERE]);
    // The reach, and what somebody may handle
    agent("an agent that gets to its session", TabAgent, in_site, free, vec![reach(TabAgent, Reach::OwnSession)], [AGENT_NOWHERE; 3]);
    agent("an agent that gets to its project", TabAgent, in_site, free, vec![reach(TabAgent, Reach::SameProject)], [WITHOUT_LINKS; 3]);
    agent("an agent that gets everywhere", TabAgent, in_site, free, vec![reach(TabAgent, Reach::PairedMachines)], near);
    agent("Atlas that gets to linked projects", Atlas, None, free, vec![reach(Atlas, Reach::LinkedProjects)], [AGENT_NOWHERE; 3]);
    let control = PolicyChange::Control(deckhand_protocol::policy::PolicyControl { role: Atlas, control: Control::Workspace });
    agent("Atlas that doesn't look after Deckhand", Atlas, None, free, vec![control], [AGENT_NOWHERE; 3]);

    // Everybody else. However it gets to them, it is the same.
    let mut other = |name, who, may| all.push(Case { name, set: vec![], who, asked: may, unasked: may, at_start: may });
    other("the user here", Box::new(|_| Caller::UserHere {}), USER);
    other("a browser", Box::new(|_| Caller::UserInBrowser { device: "dev_a1".parse().unwrap() }), ELSEWHERE);
    other("the user of another machine", Box::new(|_| Caller::UserElsewhere { machine: "0707070707070707".parse().unwrap() }), ELSEWHERE);
    other("a plugin that reads", plugin(vec![PluginCapability::ReadState]), OUTSIDE);
    other("a plugin that doesn't", plugin(vec![PluginCapability::SendText]), NOTHING);
    other("a script", Box::new(|_| Caller::Script {}), OUTSIDE);
    other("an agent of another machine", guest(TabAgent, vec![]), OUTSIDE);
    other("Atlas of another machine", guest(Atlas, vec![]), OUTSIDE);
    other("one without memory there", guest(TabAgent, vec![memory(TabAgent, Decision::Deny)]), NOTHING);
    let goes = |cx: &mut Cx<'_>| {
        let who = begins(cx, me(), TabAgent, Some(SITE), Confinement::None);
        policy::forgotten(cx, &me());
        who
    };
    other("an agent that is over", Box::new(goes), NOTHING);
    let lies = |cx: &mut Cx<'_>| {
        begins(cx, me(), TabAgent, Some(SITE), Confinement::None);
        Caller::Agent { agent: me(), role: Atlas }
    };
    other("an agent with Atlas's name", Box::new(lies), NOTHING);
    other("one in a sandbox", Box::new(|_| Caller::Sandboxed { sandbox: "box_1".parse().unwrap(), session: "ses_1".parse().unwrap() }), NOTHING);
    other("an app", Box::new(|_| Caller::App { tab: "tab_1".parse().unwrap() }), NOTHING);
    other("a page", Box::new(|_| Caller::TabHost { tab: "tab_1".parse().unwrap() }), NOTHING);
    other("the core, for nobody", Box::new(|_| Caller::Core {}), NOTHING);
    all
}

/// Every cell of the table, before and after a restart, and with *Agent memory* off.
#[test]
fn everybody_sees_and_changes_what_the_plan_says() {
    let mut wrong = vec![];
    for case in cases() {
        let (mut desk, _) = a_desk();
        desk.does(|cx| case.set.iter().for_each(|change| drop(PolicySet { change: change.clone(), place: which::Place::Default(which::Yes) }.run(cx).unwrap())));
        for when in ["at first", "after a restart", "without agent memory"] {
            match when {
                "after a restart" => {
                    desk.restart(Ends::Killed);
                    desk.does(tells);
                }
                "without agent memory" => {
                    let mut window = desk.window();
                    desk.asks(&mut window, MemorySetEnabled { on: false });
                    assert_eq!(desk.answer(&mut window), Done);
                }
                _ => {}
            }
            let mut who = None;
            desk.does(|cx| who = Some((case.who)(cx)));
            let who = who.unwrap();
            for (route, may) in [(Route::Asked, case.asked), (Route::Unasked, case.unasked), (Route::AtStart, case.at_start)] {
                let may = if when == "without agent memory" && !who.is_user() { NOTHING } else { may };
                wrong.extend(may.wrong(&sees(desk.model(), &who, route)).into_iter().map(|cell| format!("{when}, {}, {route:?}: {cell}", case.name)));
            }
        }
    }
    assert!(wrong.is_empty(), "{} cells are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

// ---- less is never more, and a query says the same

/// (splitmix64)
struct Dice(u64);
impl Dice {
    fn below(&mut self, n: usize) -> usize {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let z = (self.0 ^ (self.0 >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        let z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        ((z ^ (z >> 31)) % n as u64) as usize
    }
    fn of<T: Clone>(&mut self, all: &[T]) -> T {
        all[self.below(all.len())].clone()
    }
    fn is(&mut self, of_four: usize) -> bool {
        self.below(4) < of_four
    }
    fn some<T: Clone + Ord>(&mut self, all: &BTreeSet<T>) -> BTreeSet<T> {
        all.iter().filter(|_| self.is(2)).cloned().collect()
    }
}
/// An agent, with all that says what it may.
#[derive(Debug, Clone)]
struct Agent {
    rights: AgentRights,
    route: Route,
    is_on: bool,
    chosen: BTreeSet<SignIn>,
    place: At,
}
impl Agent {
    fn any(dice: &mut Dice) -> Self {
        // (mostly much, or nearly everybody would see nothing)
        let decision = |dice: &mut Dice| if dice.is(3) { Decision::Allow } else { dice.of(Decision::ALL) };
        let bounds = Bounds {
            level: dice.of(Level::ALL),
            control: if dice.is(3) { Control::Deckhand } else { dice.of(Control::ALL) },
            reach: if dice.is(2) { Reach::PairedMachines } else { dice.of(Reach::ALL) },
            capabilities: Capability::ALL.iter().map(|it| (*it, decision(dice))).collect(),
            acts: deckhand_protocol::policy::Act::ALL.iter().map(|it| (*it, decision(dice))).collect(),
            confinement: if dice.is(3) { Confinement::None } else { dice.of(Confinement::ALL) },
            shell: dice.is(2),
        };
        let projects = ["/w/mono/site", "/w/mono/shop", "/srv/api", "/srv/other", "/w/mono"].map(place);
        let project = dice.is(3).then(|| dice.of(&projects));
        let linked = dice.some(&projects.iter().filter(|it| Some(*it) != project.as_ref()).cloned().collect());
        let sign_ins = sign_ins().map(|(_, it)| it);
        Self {
            rights: AgentRights { role: dice.of(AgentRole::ALL), opens_tabs: dice.is(2), bounds, set: vec![] },
            route: dice.of(&[Route::Asked, Route::Asked, Route::Unasked, Route::AtStart]),
            is_on: dice.below(16) > 0,
            chosen: dice.some(&sign_ins.iter().cloned().collect()),
            place: At { project, linked, sign_in: dice.is(3).then(|| dice.of(&sign_ins)), conversation: dice.is(3).then(|| conversation(dice.of(&["mine", "another"]))) },
        }
    }
    /// The same with one or more things less.
    fn with_less(&self, dice: &mut Dice) -> Self {
        let (mut less, other) = (self.clone(), Self::any(dice));
        for _ in 0..=dice.below(3) {
            let (own, others) = (&mut less.rights.bounds, &other.rights.bounds);
            match dice.below(12) {
                0 => own.reach = own.reach.min(others.reach),
                1 => own.control = own.control.min(others.control),
                2 => own.level = own.level.min(others.level),
                3 => own.capabilities.iter_mut().for_each(|(it, decision)| *decision = (*decision).min(others.capabilities[it])),
                4 => own.acts.iter_mut().for_each(|(it, decision)| *decision = (*decision).min(others.acts[it])),
                5 => own.confinement = own.confinement.max(others.confinement),
                6 => less.rights.role = less.rights.role.max(other.rights.role),
                7 => less.is_on &= other.is_on,
                8 => less.chosen = dice.some(&less.chosen),
                9 => less.place.linked = dice.some(&less.place.linked),
                10 => match dice.below(3) {
                    0 => less.place.project = None,
                    1 => less.place.sign_in = None,
                    _ => less.place.conversation = None,
                },
                _ => less.route = if less.route == Route::Asked { other.route } else { Route::AtStart },
            }
        }
        less
    }
    fn sees(&self) -> Sees {
        let caller = Caller::Agent { agent: me(), role: self.rights.role };
        let asker = deckhand_protocol::authority::Asker::Agent(&self.rights);
        Sees::of(&Who { caller: &caller, asker, route: self.route, is_on: self.is_on, chosen: self.chosen.clone(), place: self.place.clone() })
    }
}

/// The rows of `things` in a real database, and one fixed query over them. It takes the sets of `Sees` as they are, and `NULL` for all
/// there are.
struct Rows<C> {
    database: C,
    _folder: tempfile::TempDir,
}
const SEES: &str = "SELECT id FROM thing WHERE CASE kind
    WHEN 'note' THEN ?1 IS NULL OR owner IN (SELECT value FROM json_each(?1))
    WHEN 'skill' THEN ?2 IS NULL OR owner IN (SELECT value FROM json_each(?2))
    ELSE (sign_in, conversation) IS (?6, ?7) OR (?5 IS NULL OR sign_in IN (SELECT value FROM json_each(?5))) AND CASE kind
        WHEN 'speech' THEN ?3 IS NULL OR owner IN (SELECT value FROM json_each(?3))
        ELSE ?4 IS NULL OR owner IN (SELECT value FROM json_each(?4)) END
    END";
const CHANGES: &str = "SELECT id FROM thing WHERE kind = 'note' AND (?1 IS NULL OR owner IN (SELECT value FROM json_each(?1))) AND (?2 OR NOT locked)";

fn text_of(owner: &Owner) -> String {
    match owner {
        Owner::Everyone => "everyone".into(),
        Owner::Folder(it) => format!("folder {}", it.path().display()),
        Owner::Project(it) => format!("project {}", it.path().display()),
        Owner::Unknown => "unknown".into(),
    }
}
fn text_of_sign_in(it: &SignIn) -> String {
    format!("{} {}", it.harness, it.folder.as_ref().map_or(String::new(), |it| it.path().display().to_string()))
}
fn listed<T>(those: &Those<T>, text: impl Fn(&T) -> String) -> Option<String> {
    if let Those::These(these) = those { Some(json!(these.iter().map(text).collect::<Vec<_>>()).to_string()) } else { None }
}

/// The table is made here, since `deckhand-files` offers no database without a schema of its own.
macro_rules! rows {
    ($things:expr) => {{
        let folder = tempfile::tempdir().unwrap();
        let database = sqlite::open_cache(&folder.path().join("things.db"), &sqlite::memory::INDEX, Duration::from_secs(5)).unwrap();
        database.execute_batch("CREATE TEMP TABLE thing (id INTEGER PRIMARY KEY, kind TEXT, owner TEXT, locked INTEGER, sign_in TEXT, conversation TEXT)").unwrap();
        for (id, thing) in $things.iter().enumerate() {
            let (kind, locked, chat) = match &thing.is {
                Is::Note { locked } => ("note", *locked, None),
                Is::Skill => ("skill", false, None),
                Is::Speech(chat) => ("speech", false, Some(chat)),
                Is::Call(chat) => ("call", false, Some(chat)),
            };
            let (sign_in, conversation) = chat.map(|it| (text_of_sign_in(&it.sign_in), it.conversation.to_string())).unzip();
            let row = (id as i64, kind, text_of(&thing.owner), locked, sign_in, conversation);
            database.execute("INSERT INTO thing VALUES (?1, ?2, ?3, ?4, ?5, ?6)", row).unwrap();
        }
        Rows { database, _folder: folder }
    }};
}

#[test]
fn less_is_never_more_and_a_query_finds_what_may_says() {
    let things = things();
    let rows = rows!(things);
    let (mut sees_by, mut changes_by) = (rows.database.prepare(SEES).unwrap(), rows.database.prepare(CHANGES).unwrap());
    let mut dice = Dice(0x5ee5);
    // How often it was really less, or the same; and how often there was something to see, or to change.
    let mut happened = [0; 4];
    for round in 0..12_000 {
        let agent = Agent::any(&mut dice);
        let less = agent.with_less(&mut dice);
        assert!(less.rights.is_within(&agent.rights), "the test itself: {less:?}");
        let (all, some) = (agent.sees(), less.sees());
        let may = |sees: &Sees, act| things.iter().enumerate().filter(|(_, thing)| sees.may(act, &thing.row())).map(|(id, _)| id as i64).collect::<BTreeSet<_>>();
        for act in [Act::See, Act::Change] {
            let (all, some) = (may(&all, act), may(&some, act));
            assert!(some.is_subset(&all), "round {round}, {act:?}: with less it has {:?} more\n{agent:?}\n{less:?}", some.difference(&all));
            happened[usize::from(some == all)] += 1;
            happened[2 + act as usize] += usize::from(!all.is_empty());
        }
        assert!(all.covers(&some), "round {round}: what is less isn't covered\n{agent:?}\n{less:?}");
        assert!(may(&some, Act::See) == may(&all, Act::See) || !some.covers(&all), "round {round}: something is gone, and nobody says so");

        if round % 4 != 0 {
            continue;
        }
        let owners = |those| listed(those, text_of);
        let own = all.own.as_ref().map(|it| (text_of_sign_in(&it.sign_in), it.conversation.to_string())).unzip();
        // (no chat is without an id, so for whoever is in none nothing is their own)
        let sets = (owners(&all.notes), owners(&all.skills), owners(&all.speech), owners(&all.calls), listed(&all.sign_ins, text_of_sign_in), own.0, own.1);
        let found: BTreeSet<i64> = sees_by.query_map(sets, |row| row.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(found, may(&all, Act::See), "round {round}: a query finds something else\n{all:?}");
        let found: BTreeSet<i64> = changes_by.query_map((owners(&all.changes), all.changes_locked), |row| row.get(0)).unwrap().map(Result::unwrap).collect();
        assert_eq!(found, may(&all, Act::Change), "round {round}: a query changes something else\n{all:?}");
    }
    assert!(happened.iter().all(|times| *times > 2_000), "the test itself hardly looks at some of it: {happened:?}");
}

// ---- which project a folder is

/// One folder of a repository stays that folder in a worktree, and nobody becomes another project by what stands in their own `.git`.
#[test]
fn a_worktree_is_its_main_project_with_the_folder_inside_kept() {
    let git = || place("/w/mono/.git");
    let in_mono = |top: &str| Looked { checkout: Some((place(top), git())), on_record: vec![(place("/w/mono"), true), (place("/w/mono-fix"), false)] };
    let bare = || Looked { checkout: Some((place("/w/tools-fix"), place("/w/tools.git"))), on_record: vec![(place("/w/tools-fix"), false)] };
    let submodule = || Looked { checkout: Some((place("/w/mono/lib"), place("/w/mono/.git/modules/lib"))), on_record: vec![(place("/w/mono/lib"), true)] };
    let mut desk = Desk::new();
    for (what, folder, looked, is) in [
        ("a worktree", "/w/mono-fix", Some(in_mono("/w/mono-fix")), Some("/w/mono")),
        ("a folder in it", "/w/mono-fix/services/a", Some(in_mono("/w/mono-fix")), Some("/w/mono/services/a")),
        ("one in the main checkout", "/w/mono/services/a", Some(in_mono("/w/mono")), Some("/w/mono/services/a")),
        ("a folder that names a repository which doesn't know it", "/w/forged", Some(in_mono("/w/forged")), Some("/w/forged")),
        ("a folder in no repository", "/w/plain", Some(Looked::default()), Some("/w/plain")),
        ("a submodule", "/w/mono/lib/src", Some(submodule()), Some("/w/mono/lib/src")),
        ("a worktree of a repository without a main checkout", "/w/tools-fix/cli", Some(bare()), Some("/w/tools.git/cli")),
        ("a folder that isn't there, or where nobody has looked", "/w/gone", None, None),
    ] {
        desk.does(|cx| drop(cx.model.memory.world.insert((), joins::World { looked: looked.into_iter().map(|it| (place(folder), it)).collect(), ..Default::default() })));
        assert_eq!(owner_of(desk.model(), &place(folder)), is.map_or(Owner::Unknown, |is| Owner::Project(place(is))), "{what}");
    }
}

/// Between a restart and the first look at the disk, and when its worktree is gone, an agent is where it was. As soon as somebody has
/// looked, that counts.
#[test]
fn an_agent_keeps_its_project_when_nobody_can_look() {
    let (mut desk, _) = a_desk();
    let mut who = None;
    desk.does(|cx| who = Some(begins(cx, me(), AgentRole::TabAgent, Some(SITE_FIX), Confinement::None)));
    let who = who.unwrap();
    let wrong = |desk: &Desk, may: May| may.wrong(&sees(desk.model(), &who, Route::Asked));
    assert_eq!(wrong(&desk, IN_A_PROJECT), Vec::<String>::new());
    desk.restart(Ends::Killed);
    desk.does(tells);
    finds(&mut desk, |world| {
        world.agents.insert(me(), project(SITE_FIX));
        world.looked.clear();
    });
    let before_told = May { own_chat: false, with: "", ..IN_A_PROJECT };
    assert_eq!(wrong(&desk, before_told), Vec::<String>::new(), "nobody has said yet with which account it runs");
    desk.does(|cx| runs(cx, me()));
    assert_eq!(wrong(&desk, IN_A_PROJECT), Vec::<String>::new());
    // Another repository is at its folder now, and it was never in any project that this one is linked to.
    finds(&mut desk, |world| drop(world.looked.insert(place("/w/mono-fix/site"), Looked::default())));
    assert_eq!(owner_of(desk.model(), &place("/w/mono-fix/site")), Owner::Project(place("/w/mono-fix/site")));
    // One that was never looked at is in none.
    finds(&mut desk, |world| world.agents.extend([(AgentId::here(2), project(OTHER))]));
    desk.does(|cx| {
        let origin = Origin::new(StartedBy::User { role: AgentRole::TabAgent }, Some(project(OTHER)), Confinement::None, true);
        policy::begins(cx, AgentId::here(2), origin).unwrap();
    });
    let nowhere = sees(desk.model(), &Caller::Agent { agent: AgentId::here(2), role: AgentRole::TabAgent }, Route::Asked);
    assert_eq!(May { own_chat: false, ..AGENT_NOWHERE }.wrong(&nowhere), Vec::<String>::new());
}

// ---- links

/// What the window shows of links: in Settings, and in each project's row.
type Shown = (Vec<(u64, u64)>, BTreeMap<u64, Vec<u64>>);
fn shown(desk: &mut Desk, window: &mut Someone) -> Shown {
    desk.hears(window);
    let settings = window.views.views().settings.clone().unwrap();
    let number = |project: ProjectId| project.local.get();
    let rows = joins::projects(desk.model()).map(|project| {
        let row = json!({ "project": project, "name": "a", "folder": "/a", "repository": false, "mark": "quiet", "unseen": false, "missing": false, "temporary": false, "hidden": false });
        (project, serde_json::from_value(row).unwrap())
    });
    let mut rows = Table(rows.collect());
    in_projects(&See { model: desk.model(), who: &Caller::UserHere {} }, &mut rows);
    let linked = rows.0.into_iter().filter_map(|(project, row)| Some((number(project), row.linked?.into_iter().map(number).collect())));
    (settings.memory_links.iter().map(|MemoryLink { project, other }| (number(*project), number(*other))).collect(), linked.collect())
}
fn told(desk: &Desk) -> Vec<String> {
    desk.model().probe.live("memory").map_or(vec![], |all| all.lines().map(String::from).collect())
}

/// Both ways, once however it is said, only between two projects that are here, and it stays when one of them gets another id.
#[test]
fn a_link_is_between_two_projects_that_are_here() {
    let mut desk = Desk::new();
    desk.does(tells);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Settings]);
    let elsewhere: ProjectId = "prj_3@0707070707070707".parse().unwrap();
    finds(&mut desk, |world| {
        world.projects.extend([(project(7), place("/w/gone")), (project(8), place("/w/mono/site"))]);
    });
    for (what, one, other, code) in [
        ("itself", SITE, SITE, ErrorCode::BadArguments),
        ("its own worktree", SITE, SITE_FIX, ErrorCode::BadArguments),
        ("a second one at the same folder", SITE, 8, ErrorCode::BadArguments),
        ("one that nobody knows", SITE, 99, ErrorCode::NotFound),
        ("one whose folder isn't there", SITE, 7, ErrorCode::NotNow),
    ] {
        assert_eq!(links(&mut desk, &mut window, one, other, true), Refused(code), "{what}");
        assert_eq!(links(&mut desk, &mut window, other, one, true), Refused(code), "{what}, the other way round");
    }
    desk.asks(&mut window, MemoryLinkProjects { project: project(SITE), other: elsewhere, linked: true });
    assert!(matches!(desk.answer(&mut window), Refused(_)), "one of another machine");
    assert_eq!((shown(&mut desk, &mut window), told(&desk)), (Default::default(), vec![]));

    finds(&mut desk, |world| drop(world.projects.remove(&project(8))));
    // By its worktree, and then again from the other end: that is the same link.
    let link = (vec![(SHOP, SITE)], [(SITE, vec![SHOP]), (SITE_FIX, vec![SHOP]), (SHOP, vec![SITE, SITE_FIX])].into());
    for (one, other) in [(SITE_FIX, SHOP), (SHOP, SITE), (SITE, SHOP)] {
        assert_eq!(links(&mut desk, &mut window, one, other, true), Done);
        assert_eq!((shown(&mut desk, &mut window), told(&desk)), (link.clone(), vec!["Links".into()]));
    }
    // The project goes off the list and comes back.
    finds(&mut desk, |world| {
        world.projects.remove(&project(SHOP));
        world.projects.insert(project(20), place("/w/mono/shop"));
    });
    desk.watches(&window);
    assert_eq!(shown(&mut desk, &mut window), (vec![(20, SITE)], [(SITE, vec![20]), (SITE_FIX, vec![20]), (20, vec![SITE, SITE_FIX])].into()));
    // It can be taken away when nobody finds the folder any more. A second time there is nothing to do.
    finds(&mut desk, |world| drop(world.looked.remove(&place("/w/mono/shop"))));
    for _ in 0..2 {
        assert_eq!(links(&mut desk, &mut window, 20, SITE, false), Done);
        assert_eq!((shown(&mut desk, &mut window), told(&desk)), (Default::default(), vec!["Links".into(), "Links".into()]));
    }
}

/// *Agent memory* is the user's alone, at this machine. Atlas may set the rest, once the user says yes; and nobody else.
#[test]
fn nobody_else_sets_any_of_it() {
    let (mut desk, mut window) = a_desk();
    let atlas = AgentId::here(9);
    desk.does(|cx| drop(begins(cx, atlas, AgentRole::Atlas, None, Confinement::None)));
    let token = Token { caller: Caller::Agent { agent: atlas, role: AgentRole::Atlas }, gets: Gets::Nothing, tab: None, session: None, good: Good::Anywhere };
    let (mut atlas, mut browser, mut agent) = (desk.program(token), desk.browser(), desk.agent(1, Level::Free));
    let set = |desk: &Desk| (desk.model().memory.is_on(), desk.model().memory.days(), desk.model().memory.links.len());
    let before = set(&desk);
    let commands = || -> [deckhand_protocol::command::Command; 3] {
        let link = MemoryLinkProjects { project: project(SITE), other: project(OTHER), linked: true };
        [MemorySetEnabled { on: false }.into(), MemorySetRetention { days: 1 }.into(), link.into()]
    };
    for (who, may_ask) in [(&mut browser, [false; 3]), (&mut agent, [false; 3]), (&mut atlas, [false, true, true])] {
        for (command, may_ask) in commands().into_iter().zip(may_ask) {
            desk.asks(who, command);
            assert_eq!(matches!(desk.answer(who), Refused(_)), !may_ask);
            assert_eq!(desk.question(&mut window).is_some(), may_ask);
            assert_eq!(set(&desk), before);
        }
    }
}

// ---- the switch, and how long chats are kept

/// It is off, and a year, until the user says otherwise; what they say is there after a restart; and each change is told once, with
/// *wider* only if chats come in that were too old before.
#[test]
fn what_the_user_set_lasts_and_is_told_once() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Settings]);
    let shows = |desk: &mut Desk, window: &mut Someone| {
        desk.hears(window);
        let settings = window.views.views().settings.as_ref().unwrap();
        (settings.memory_on, settings.memory_days)
    };
    let sets = |desk: &mut Desk, window: &mut Someone, days| {
        desk.asks(window, MemorySetRetention { days });
        desk.answer(window)
    };
    assert_eq!(shows(&mut desk, &mut window), (false, 365));
    let mut news = vec![];
    for (days, keeps, wider) in [
        (365, 365, None),
        (30, 30, Some(false)),
        (30, 30, None),
        (90, 90, Some(true)),
        (0, 0, Some(true)),
        (0, 0, None),
        (400, 400, Some(false)),
        (u32::MAX, 36_500, Some(true)),
        (99_999, 36_500, None),
    ] {
        assert_eq!(sets(&mut desk, &mut window, days), Done);
        news.extend(wider.map(|wider| format!("Keeps {{ days: {keeps}, wider: {wider} }}")));
        assert_eq!((shows(&mut desk, &mut window), told(&desk)), ((false, keeps), news.clone()), "{days} days");
    }
    for on in [true, true, false, true] {
        desk.asks(&mut window, MemorySetEnabled { on });
        assert_eq!(desk.answer(&mut window), Done);
        assert_eq!(shows(&mut desk, &mut window), (on, 36_500));
    }
    news.extend(["On(true)", "On(false)", "On(true)"].map(String::from));
    assert_eq!(told(&desk), news);

    // What can't be stored wasn't said, and is said once when it can.
    assert_eq!(sets(&mut desk, &mut window, 10), Done);
    news.push("Keeps { days: 10, wider: false }".into());
    desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
    assert_eq!(sets(&mut desk, &mut window, 20), Refused(ErrorCode::DiskFull));
    assert_eq!((shows(&mut desk, &mut window), told(&desk)), ((true, 10), news.clone()));
    desk.there.0.borrow_mut().trouble = None;
    assert_eq!(sets(&mut desk, &mut window, 20), Done);
    news.push("Keeps { days: 20, wider: true }".into());
    assert_eq!(told(&desk), news);

    desk.restart(Ends::Killed);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Settings]);
    assert_eq!((shows(&mut desk, &mut window), told(&desk)), ((true, 20), vec![]), "nothing is told again");
}

/// Where a row can't be read, less is allowed and never more, and what the user says anew counts.
#[test]
fn what_cant_be_read_is_off() {
    let (mut desk, mut window) = a_desk();
    assert_eq!(links(&mut desk, &mut window, SITE, OTHER, true), Done);
    let rows: [(&str, Value, Value); 3] =
        [("memory", json!(null), json!({ "on": "always" })), ("memory_links", json!(["/w/mono/shop", "/w/mono/site"]), json!(1)), ("memory_homes", json!("/w/mono/site"), json!({ "new": 1 }))];
    for (table, key, row) in rows {
        let before = desk.there.0.borrow_mut().store.insert((table.into(), key.to_string()), row.to_string());
        assert_eq!(before.is_some(), table != "memory_homes", "{table}: the row that the test means");
    }
    desk.restart(Ends::Killed);
    desk.does(tells);
    let mut window = desk.window();
    let memory = &desk.model().memory;
    assert_eq!((memory.is_on(), memory.days()), (false, 365));
    assert_eq!(memory.linked_to(&place("/w/mono/site")), [place("/srv/other")].into(), "the other link is there");
    desk.asks(&mut window, MemorySetEnabled { on: true });
    assert_eq!(desk.answer(&mut window), Done);
    // (gone is gone, also for the Deckhand that could have read it)
    assert_eq!(links(&mut desk, &mut window, SITE, SHOP, false), Done);
    desk.does(|cx| drop(begins(cx, me(), AgentRole::TabAgent, Some(SITE), Confinement::None)));
    desk.restart(Ends::Killed);
    let memory = &desk.model().memory;
    assert!(memory.is_on() && !memory.set.has_unread() && !memory.links.has_unread() && !memory.homes.has_unread());
    assert_eq!(memory.homes.get(&place("/w/mono/site")), Some(&place("/w/mono/site")));
}

// ---- while a search is at work

/// Looks for all rows that its sender could see when it left, as a search does.
#[derive(Debug, PartialEq)]
struct Searches(BTreeSet<usize>);
impl Work for Searches {
    type Made = BTreeSet<usize>;
    const POOL: Pool = Pool::Index;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, _: &mut dyn Outside) -> Result<BTreeSet<usize>, Refusal> {
        Ok(self.0)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Shows {
    who: Caller,
    before: Sees,
}
impl Step for Shows {
    type Came = BTreeSet<usize>;
    type Reply = deckhand_protocol::command::desk::Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<BTreeSet<usize>, Refusal>) -> Outcome<Self::Reply> {
        let is_shown = sees(cx.model, &self.who, Route::Asked).covers(&self.before);
        cx.model.probe.set_live("found", &if is_shown { came?.len().to_string() } else { "less".into() });
        Ok(deckhand_protocol::command::desk::Done {}.into())
    }
}
impl Unasked for Shows {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
}

/// Whatever takes something away while it is at work, nothing is shown of what it found, not even how much. What gives more, or is
/// about somebody else, keeps nobody waiting.
#[test]
fn what_was_found_with_more_is_not_shown() {
    let policy = |capability, decision| PolicyChange::Capability(PolicyCapability { role: AgentRole::TabAgent, capability, decision });
    let set = |change: PolicyChange| PolicySet { change, place: which::Place::Default(which::Yes) };
    let link = |one, other, linked| MemoryLinkProjects { project: project(one), other: project(other), linked };
    let of_another_account = |cx: &mut Cx<'_>| works_as(cx, me(), Some(RunsAs { sign_in: sign_in("claude", Some("/acc/chosen")), conversation: Some(conversation("mine")) }));
    type Meanwhile = Box<dyn Fn(&mut Desk, &mut Someone)>;
    let sent = |command: deckhand_protocol::command::Command| -> Meanwhile {
        Box::new(move |desk, window| {
            desk.asks(window, command.clone());
            assert_eq!(desk.answer(window), Done);
        })
    };
    let cases: [(&str, Meanwhile, bool); 10] = [
        ("nothing", Box::new(|_, _| {}), true),
        ("its link is taken away", sent(link(SITE, SHOP, false).into()), false),
        ("the link of others is", sent(link(API, SHOP, false).into()), true),
        ("it gets another link", sent(link(SITE, OTHER, true).into()), true),
        ("memory is switched off", sent(MemorySetEnabled { on: false }.into()), false),
        ("the user denies it to agents", sent(set(policy(Capability::Memory, Decision::Deny)).into()), false),
        ("the user denies them something else", sent(set(policy(Capability::Git, Decision::Deny)).into()), true),
        ("it goes on with another account", Box::new(move |desk, _| desk.does(of_another_account)), false),
        ("the user chooses another account for others", Box::new(|desk, _| desk.does(|cx| signs_in(cx, [sign_in("pi", None)]))), false),
        ("it is over", Box::new(|desk, _| desk.does(|cx| policy::forgotten(cx, &me()))), false),
    ];
    for (what, meanwhile, is_shown) in cases {
        let (mut desk, mut window) = a_desk();
        let mut many = 0;
        desk.does(|cx| {
            let who = begins(cx, me(), AgentRole::TabAgent, Some(SITE), Confinement::None);
            let before = sees(cx.model, &who, Route::Asked);
            let found: BTreeSet<_> = things().iter().enumerate().filter(|(_, thing)| before.may(Act::See, &thing.row())).map(|(id, _)| id).collect();
            many = found.len();
            cx.begin(on::work(Searches(found)), Shows { who, before }).unwrap();
        });
        assert!(desk.is_at_work("Searches") && many > 0);
        meanwhile(&mut desk, &mut window);
        desk.works("Searches");
        let shown = if is_shown { many.to_string() } else { "less".into() };
        assert_eq!(desk.model().probe.live("found"), Some(&*shown), "{what}");
    }
}
