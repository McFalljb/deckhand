//! Who sees and changes what is as plan §3.16 C says it, for every kind of row and everybody who can ask; a query with the same sets
//! finds the same; nobody gets more by having less; and what the user set lasts.

mod asks;
mod edges;
mod notes;
mod orders;
mod timelines;

use std::{
    collections::{BTreeMap, BTreeSet},
    time::Duration,
};

use deckhand_files::{
    sqlite::{self, memory as db, query::QueryLimits},
    transcript::{Clean, Harness, Piece, Said, Work},
};
use deckhand_protocol::{
    agent::Confinement,
    caller::AgentRole,
    command::{
        Command,
        desk::{ConfirmAccept, PolicySet},
        library::{MemoryLinkProjects, MemorySetEnabled, MemorySetRetention},
    },
    error::{ErrorCode, Refusal},
    id::ProjectId,
    plugin::PluginCapability,
    policy::{AgentRights, Bounds, Capability, Control, Decision, Level, Policies, Policy, PolicyAct, PolicyCapability, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, Reach},
    text::{HarnessId, Sha256, Wall},
    view::{MemoryLink, ViewName},
    which,
};
use serde_json::{Value, json};

use super::*;
use crate::{
    engine::{
        testing::{
            Desk, Ends,
            Heard::{self, *},
            Someone, always,
            disk::Disk,
            finished,
        },
        tokens::{self, Gets, Token},
    },
    policy::{Origin, StartedBy},
    probe::Probe,
    workspace::Workspace,
    workspace::testing::{adds, files, looks, projects, repository},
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

/// What `harness` tells again to every core.
fn tells(cx: &mut Cx<'_>) {
    signs_in(cx, [sign_in("claude", Some("/acc/chosen")), sign_in("codex", Some("/acc/codex")), sign_in("pi", None)]);
}
/// Everything is looked at again.
fn looks_again(desk: &mut Desk) {
    desk.later(Duration::from_secs(2));
    desk.does(|cx| workspace::seen(cx, vec![]).unwrap());
    looks(desk);
}
/// An agent that runs with an account of its own, which isn't the one that the user has chosen.
fn begins(cx: &mut Cx<'_>, agent: AgentId, role: AgentRole, at: Option<u64>, confinement: Confinement) -> Caller {
    // (it goes on after a restart, and nobody has to say anything of its rights then)
    if policy::rights_of(cx.model, &agent).is_none() {
        policy::begins(cx, agent, Origin::new(StartedBy::User { role, asked: None }, at.map(project), confinement, true)).unwrap();
    }
    runs(cx, agent);
    Caller::Agent { agent, role }
}
/// The same for one of this machine that may all but what is set for all, in a core that is there.
fn an_agent(desk: &mut Desk, agent: AgentId, role: AgentRole, at: Option<u64>) -> Caller {
    desk.does(|cx| drop(begins(cx, agent, role, at, Confinement::None)));
    Caller::Agent { agent, role }
}
fn runs(cx: &mut Cx<'_>, agent: AgentId) {
    works_as(cx, agent, Some(RunsAs { sign_in: sign_in("claude", Some("/acc/own")), conversation: Some(conversation("mine")) }));
}
/// Each folder is there, and a project.
fn a_world() -> Desk {
    let mut desk = Desk::new();
    repository(&files(&desk), "/w/mono", &["/w/mono-fix"]);
    assert_eq!(projects(&mut desk, FOLDERS.map(|(_, folder)| folder)), FOLDERS.map(|(n, _)| project(n)));
    desk.does(tells);
    desk
}
/// A core with all of that, *Agent memory* on, and two links.
fn a_desk() -> (Desk, Someone) {
    let mut desk = a_world();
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
    for (n, (name, owner)) in owners().into_iter().enumerate() {
        let mut thing = |what: &str, is| all.push(Thing { name: format!("{what}: {name}"), owner: owner.clone(), is });
        thing("note", Is::Note { locked: false });
        thing("locked note", Is::Note { locked: true });
        thing("skill", Is::Skill);
        // (a chat is one owner's, so each has a name of its own; that of nobody's is one that an agent can say is its own)
        let its = if owner == Owner::Unknown { "another".into() } else { format!("c{n}") };
        for (with, sign_in) in sign_ins() {
            let chat = Chat { sign_in, conversation: conversation(&its) };
            thing(&format!("speech with {with}"), Is::Speech(chat.clone()));
            thing(&format!("call with {with}"), Is::Call(chat));
        }
    }
    // What somebody says is its own chat is only a word: one that is another project's stays that one's.
    for (name, owner) in owners().into_iter().filter(|(name, _)| ["a linked one", "another project"].contains(name)) {
        let chat = Chat { sign_in: sign_in("claude", Some("/acc/own")), conversation: conversation("mine") };
        all.push(Thing { name: format!("speech with own: {name}"), owner: owner.clone(), is: Is::Speech(chat.clone()) });
        all.push(Thing { name: format!("call with own: {name}"), owner, is: Is::Call(chat) });
    }
    for (name, folder) in [("own chat", "/acc/own"), ("another account's chat with its id", "/acc/chosen")] {
        let chat = Chat { sign_in: sign_in("claude", Some(folder)), conversation: conversation("mine") };
        all.push(Thing { name: format!("speech in {name}"), owner: Owner::Unknown, is: Is::Speech(chat.clone()) });
        all.push(Thing { name: format!("call in {name}"), owner: Owner::Unknown, is: Is::Call(chat) });
    }
    all
}

/// Of every project, and Atlas's. (That one of nobody's isn't Atlas's is said by `*` alone having it.)
fn timelines() -> Vec<(&'static str, Whose)> {
    let all = owners().into_iter().filter(|(_, owner)| matches!(owner, Owner::Project(_) | Owner::Unknown)).map(|(name, owner)| (name, Whose::Of(owner)));
    all.chain([("Atlas", Whose::Atlas)]).collect()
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
    timelines: &'static str,
    logs: &'static str,
    naps: &'static str,
    curates: &'static str,
}
fn has(list: &str, it: &str) -> bool {
    list == "*" || list.split(", ").any(|one| one == it)
}
/// All that somebody can do with a timeline, and with which of them they do it.
fn of_timelines(sees: &Sees) -> [(&'static str, &Those<Whose>); 4] {
    [("reads", &sees.timelines), ("adds to", &sees.logs), ("sums up", &sees.naps), ("curates", &sees.curates)]
}
impl May {
    /// By the names alone, and by nothing that the code has.
    fn says(&self, act: Act, name: &str) -> bool {
        let Some((what, owner)) = name.split_once(": ") else {
            let (is_own, whose) = (name.ends_with("in own chat"), if name.starts_with("speech") { self.speech } else { self.calls });
            // (whoever sees everything sees nobody's chats, too)
            return act == Act::See && (is_own && self.own_chat || whose == "*" && (self.with == "*" || !is_own && has(self.with, "claude")));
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
        let acts = [Act::See, Act::Change];
        let cells = things().into_iter().flat_map(|thing| acts.map(|act| (act, sees.may(act, &thing.row()), self.says(act, &thing.name), thing.name.clone())));
        let wrong = cells.filter(|(_, is, should, _)| is != should).map(|(act, is, _, name)| format!("{act:?} {name}: {is}"));
        let its = of_timelines(sees).into_iter().zip([self.timelines, self.logs, self.naps, self.curates]);
        let its = its.flat_map(|((does, those), should)| timelines().into_iter().map(move |(name, whose)| (does, those.has(&whose), has(should, name), name)));
        wrong.chain(its.filter(|(_, is, should, _)| is != should).map(|(does, is, _, name)| format!("{does} the timeline of {name}: {is}"))).collect()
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
    timelines: "its project, a linked one",
    logs: "its project",
    naps: "its project",
    curates: "its project",
};
/// `SameProject` "leaves linked projects out", and so does the start-up text.
const WITHOUT_LINKS: May = May { notes: "everyone, a folder around it, the folder above, its project", speech: "its project", timelines: "its project", ..IN_A_PROJECT };
/// "Everything on this machine", and it changes "everything that isn't locked".
const ATLAS: May = May { notes: "*", skills: "*", speech: "*", calls: "*", with: "*", own_chat: true, changes: "*", changes_locked: "", timelines: "*", logs: "*", naps: "*", curates: "*" };
/// "Everything", and it changes "everything, locks included".
const USER: May = May { changes_locked: "*", ..ATLAS };
/// "What is said in chats of the accounts that the user has chosen, and nothing of tools; notes and skills of which somebody knows whose
/// they are." The same of what they change, but for what is locked.
const ELSEWHERE: May = May { notes: KNOWN, skills: KNOWN, speech: "*", calls: "", with: "claude, codex, pi", own_chat: false, changes: KNOWN, changes_locked: "", ..NOTHING };
const KNOWN: &str =
    "everyone, a folder around it, the folder above, another folder, the worktree's folder, its project, the whole repository, the worktree itself, a linked one, one linked to that, another project";
const NOTHING: May = May { notes: "", skills: "", speech: "", calls: "", with: "", own_chat: false, changes: "", changes_locked: "", timelines: "", logs: "", naps: "", curates: "" };
/// "Nothing, unless the matrix gives it memory, and then notes for everyone", and "whoever sees notes for everyone sees skills for
/// everyone, too". The same for a job without a project.
const OUTSIDE: May = May { notes: "everyone", skills: "everyone", ..NOTHING };
/// The chat that it is in is in no project, either.
const AGENT_NOWHERE: May = May { own_chat: true, ..OUTSIDE };
/// "Each project has one, and so has Atlas": also where Atlas doesn't see all there is.
const ATLAS_NEAR: May = May { timelines: "Atlas", logs: "Atlas", naps: "Atlas", curates: "Atlas", ..AGENT_NOWHERE };
/// It is in a project and may change nothing.
const READS: May = May { changes: "", logs: "", naps: "", curates: "", ..IN_A_PROJECT };

struct Case {
    name: &'static str,
    /// What the user has chosen for all.
    set: Vec<PolicyChange>,
    who: Box<dyn Fn(&mut Cx<'_>) -> Caller>,
    asked: May,
    unasked: May,
    at_start: May,
}
impl Case {
    fn begins(&self, desk: &mut Desk) -> Caller {
        let mut who = None;
        desk.does(|cx| {
            self.set.iter().for_each(|change| drop(PolicySet { change: change.clone(), place: which::Place::Default(which::Yes) }.run(cx).unwrap()));
            who = Some((self.who)(cx));
        });
        who.unwrap()
    }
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
        let rights = there.rights(None, role, Confinement::None, true).unwrap();
        let agent: AgentId = "agt_1@0707070707070707".parse().unwrap();
        policy::begins(cx, agent, Origin::new(StartedBy::Elsewhere(policy::AtHome::default()), None, Confinement::None, true)).unwrap();
        policy::visits(cx, &agent, rights);
        runs(cx, agent);
        Caller::Agent { agent, role }
    })
}
fn plugin(may: Vec<PluginCapability>) -> Box<dyn Fn(&mut Cx<'_>) -> Caller> {
    Box::new(move |cx| {
        let caller = Caller::Plugin { plugin: "keel".parse().unwrap() };
        let gets = Gets::Plugin { package: Sha256([1; 32]), may: may.clone() };
        tokens::give(cx, Token { caller: caller.clone(), gets, tab: None, session: None, good: always() });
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
    let (free, in_site, only_reads) = (Confinement::None, Some(SITE), [READS, READS, May { changes: "", logs: "", naps: "", curates: "", ..WITHOUT_LINKS }]);
    let near = [IN_A_PROJECT, IN_A_PROJECT, WITHOUT_LINKS];
    agent("an agent in a project", TabAgent, in_site, free, vec![], near);
    agent("an agent in a worktree of it", TabAgent, Some(SITE_FIX), free, vec![], near);
    agent("a sandboxed agent", TabAgent, in_site, Confinement::Sandboxed, vec![], near);
    agent("an agent that only reads", TabAgent, in_site, Confinement::ReadOnly, vec![], only_reads);
    agent("an agent in no project", TabAgent, None, free, vec![], [AGENT_NOWHERE; 3]);
    agent("Atlas", Atlas, None, free, vec![], [ATLAS, ATLAS, ATLAS_NEAR]);
    agent("a job in a project", Job, in_site, free, vec![], near);
    agent("a job in a worktree of it", Job, Some(SITE_FIX), free, vec![], near);
    agent("a job in no project", Job, None, free, vec![], [OUTSIDE; 3]);
    agent("a job that only reads", Job, in_site, Confinement::ReadOnly, vec![], only_reads);
    agent("a job of which nobody knows whether it only reads", Job, in_site, Confinement::NotKnown, vec![], only_reads);
    // The capability
    agent("an agent without memory", TabAgent, in_site, free, vec![memory(TabAgent, Decision::Deny)], [NOTHING; 3]);
    agent("Atlas without memory", Atlas, None, free, vec![memory(Atlas, Decision::Deny)], [NOTHING; 3]);
    agent("an agent that asks first", TabAgent, in_site, free, vec![memory(TabAgent, Decision::Ask)], [IN_A_PROJECT, NOTHING, NOTHING]);
    agent("Atlas that asks first", Atlas, None, free, vec![memory(Atlas, Decision::Ask)], [ATLAS, NOTHING, NOTHING]);
    agent("a job that would have to ask", Job, in_site, free, vec![memory(Job, Decision::Ask)], [NOTHING; 3]);
    agent("an agent on Strict", TabAgent, in_site, free, strict(), only_reads);
    // (it may have notes and entries forgotten once the user says yes: §3.13. That adds nothing to a timeline, and sums nothing up)
    let reads = |may| May { logs: "", naps: "", ..may };
    agent("Atlas on Strict", Atlas, None, free, strict(), [reads(ATLAS), reads(ATLAS), reads(ATLAS_NEAR)]);
    let writes = PolicyChange::Act(PolicyAct { role: TabAgent, act: deckhand_protocol::policy::Act::WriteNote, decision: Decision::Allow });
    let [asked, unasked, at_start] = near.map(|may| May { naps: "", curates: "", ..may });
    agent("an agent on Strict that may write", TabAgent, in_site, free, strict().into_iter().chain([writes]).collect(), [asked, unasked, at_start]);
    // The reach, and what somebody may handle
    agent("an agent that gets to its session", TabAgent, in_site, free, vec![reach(TabAgent, Reach::OwnSession)], [AGENT_NOWHERE; 3]);
    agent("an agent that gets to its project", TabAgent, in_site, free, vec![reach(TabAgent, Reach::SameProject)], [WITHOUT_LINKS; 3]);
    agent("an agent that gets everywhere", TabAgent, in_site, free, vec![reach(TabAgent, Reach::PairedMachines)], near);
    agent("Atlas that gets to linked projects", Atlas, None, free, vec![reach(Atlas, Reach::LinkedProjects)], [ATLAS_NEAR; 3]);
    let control = PolicyChange::Control(deckhand_protocol::policy::PolicyControl { role: Atlas, control: Control::Workspace });
    agent("Atlas that doesn't look after Deckhand", Atlas, None, free, vec![control], [ATLAS_NEAR; 3]);

    // One of another machine is a guest, whatever it is at home, where everything is allowed but for this. Here it has to get to all of
    // this machine, and nobody can be asked on its behalf if nobody asked.
    let mut visits = |name, role, there, set, [asked, by_itself]: [May; 2]| all.push(Case { name, set, who: guest(role, there), asked, unasked: by_itself, at_start: by_itself });
    let gets_here = || vec![reach(TabAgent, Reach::AllLocal)];
    visits("an agent of another machine", TabAgent, vec![], gets_here(), [OUTSIDE; 2]);
    visits("Atlas of another machine", Atlas, vec![], vec![], [OUTSIDE; 2]);
    visits("one that asks first there", TabAgent, vec![memory(TabAgent, Decision::Ask)], gets_here(), [OUTSIDE, NOTHING]);
    visits("one without memory there", TabAgent, vec![memory(TabAgent, Decision::Deny)], gets_here(), [NOTHING; 2]);
    visits("one that doesn't get here", TabAgent, vec![], vec![], [NOTHING; 2]);

    // Everybody else. However it gets to them, it is the same.
    let mut other = |name, who, may| all.push(Case { name, set: vec![], who, asked: may, unasked: may, at_start: may });
    other("the user here", Box::new(|_| Caller::UserHere {}), USER);
    other("a browser", Box::new(|_| Caller::UserInBrowser { device: "dev_a1".parse().unwrap() }), ELSEWHERE);
    other("the user of another machine", Box::new(|_| Caller::UserElsewhere { machine: "0707070707070707".parse().unwrap() }), ELSEWHERE);
    other("a plugin that reads", plugin(vec![PluginCapability::ReadState]), OUTSIDE);
    other("a plugin that doesn't", plugin(vec![PluginCapability::SendText]), NOTHING);
    other("a script", Box::new(|_| Caller::Script {}), OUTSIDE);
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

/// One fixed query over the notes and skills of `things`, until M3 puts them into the index. It takes the sets of `Sees` as they are, and
/// `NULL` for all there are. What it doesn't know is nobody's.
const SEES: &str = "SELECT id FROM thing WHERE CASE kind
    WHEN 'note' THEN (?1 IS NULL OR owner IN (SELECT value FROM json_each(?1))) AND (?3 OR owner <> 'unknown')
    WHEN 'skill' THEN (?2 IS NULL OR owner IN (SELECT value FROM json_each(?2))) AND (?3 OR owner <> 'unknown')
    ELSE FALSE END";
const CHANGES: &str = "SELECT id FROM thing WHERE kind = 'note' AND (?1 IS NULL OR owner IN (SELECT value FROM json_each(?1))) AND (?2 OR NOT locked) AND (?3 OR owner <> 'unknown')";

fn text_of(owner: &Owner) -> String {
    match owner {
        Owner::Everyone => "everyone".into(),
        Owner::Folder(it) => format!("folder {}", it.path().display()),
        Owner::Project(it) => format!("project {}", it.path().display()),
        Owner::Unknown => "unknown".into(),
    }
}
fn listed(those: &Those<Owner>) -> Option<String> {
    if let Those::These(these) = those { Some(json!(these.iter().map(text_of).collect::<Vec<_>>()).to_string()) } else { None }
}

/// The chats of `things` in the index as it is, and by its names for them which places in `things` their speech and their calls have. A chat
/// is one owner's: where two things say otherwise, each is in an index of its own.
struct Chats {
    index: db::Index,
    are: BTreeMap<(db::SignIn, String), (db::Owner, [i64; 2])>,
}
impl Chats {
    fn of(things: &[Thing]) -> Vec<Self> {
        let mut all: Vec<Self> = vec![];
        for (id, thing) in things.iter().enumerate() {
            let (chat, is_call) = match &thing.is {
                Is::Speech(chat) => (chat, false),
                Is::Call(chat) => (chat, true),
                Is::Note { .. } | Is::Skill => continue,
            };
            let folder = chat.sign_in.folder.clone().map(String::from);
            let sign_in = db::SignIn { harness: Harness::named(chat.sign_in.harness.as_str()).unwrap(), folder };
            let (name, owner) = ((sign_in, chat.conversation.local.to_string()), index::in_index(&thing.owner));
            let has_room = |it: &Self| it.are.get(&name).is_none_or(|(known, _)| *known == owner);
            let at = all.iter().position(has_room).unwrap_or_else(|| {
                all.push(Self { index: db::Index::in_memory(), are: BTreeMap::new() });
                all.len() - 1
            });
            all[at].are.entry(name).or_insert((owner, [-1; 2])).1[usize::from(is_call)] = id as i64;
        }
        all.iter_mut().for_each(Self::fill);
        all
    }
    /// Each with a helper of the same owner; and one with each sign-in that nobody has proved to be a chat, so it has no name.
    fn fill(&mut self) {
        let mut puts = |(sign_in, name): (&db::SignIn, &str), owner: Option<&db::Owner>, parent: Option<String>| {
            let folder = format!("/chats/{}{}", sign_in.harness.name(), sign_in.folder.as_deref().unwrap_or_default());
            let root = self.index.root(&db::Root { sign_in: sign_in.clone(), folder: folder.clone() }, &folder).unwrap().unwrap();
            let (stamp, path) = (db::Stamp { disk: 1, file: 1, size: 1, written: 1 }, format!("{folder}/{name}"));
            let file = db::Listed { path: path.clone(), stamp, conversation: name.into(), parent };
            let work = Work { failed_calls: Some(1), ..Work::default() };
            let clean = Clean::default;
            let chat = owner.map(|it| db::Chat {
                conversation: name.into(),
                owner: Some(it.clone()),
                folder: None,
                title: None,
                model: clean(),
                role: clean(),
                started: 1,
                ended: 1,
                turns: 1,
                work: work.clone(),
            });
            let pieces = [(Said::ByUser, "speech"), (Said::Call, "call")].map(|(what, text)| Piece { turn: 1, what, at: 1, text: Clean::of(text), is_open: false });
            let so_far = db::SoFar { stamp, at: 1, ends: vec![], reader: String::new() };
            assert!(self.index.takes(&[db::Step { root, file, begins: true, is_end: true, so_far, chat, pieces: pieces.into() }], 0).unwrap());
            path
        };
        for ((sign_in, name), (owner, _)) in &self.are {
            let path = puts((sign_in, name), Some(owner), None);
            puts((sign_in, &format!("{name}-helper")), Some(owner), Some(path));
            puts((sign_in, "unproved"), None, None);
        }
        self.index.check().unwrap();
    }
    /// What a search finds, and **every other question says the same**.
    fn seen(&self, sees: &db::Sees) -> BTreeSet<i64> {
        let (all, index) = (db::Filter::default(), &self.index);
        let [speech, calls] = ["speech", "call"].map(|word| index.search(sees, &[word], &all, 0, 1000).unwrap().into_iter().map(|hit| hit.chat.unwrap()).collect::<Vec<_>>());
        let names = |chats: &[db::Listing]| chats.iter().map(|it| (it.sign_in.clone(), it.conversation.clone())).collect::<BTreeSet<_>>();
        let its = |chats: &[db::Listing], at: usize| {
            chats.iter().map(|it| (it, &self.are[&(it.sign_in.clone(), it.conversation.clone())])).map(|(it, (owner, ids))| (assert_eq!(it.owner.as_ref(), Some(owner)), ids[at]).1).collect::<Vec<_>>()
        };
        let found = its(&speech, 0).into_iter().chain(its(&calls, 1)).collect();
        let (speech, calls) = (names(&speech), names(&calls));

        let nowhere: Vec<_> = [("speech", &speech), ("call", &calls)].into_iter().filter(|(_, found)| found.is_empty()).map(|(word, _)| word).collect();
        assert_eq!(index.nowhere(sees, &["speech", "call"]).unwrap(), nowhere);
        let chats = index.chats(sees, &all, 0, 1000).unwrap();
        assert_eq!(names(&chats), speech);
        assert_eq!(names(&index.chats(sees, &db::Filter { errors: true, ..all }, 0, 1000).unwrap()), calls);
        let knows_calls: Vec<_> = chats.into_iter().filter(|it| it.work.is_some()).collect();
        assert_eq!(names(&knows_calls), calls);
        let conversations: BTreeSet<(Harness, &str)> = self.are.keys().map(|(sign_in, name)| (sign_in.harness, &**name)).chain([(Harness::Pi, "unproved"), (Harness::Pi, "")]).collect();
        let (mut files, mut helpers) = (BTreeSet::new(), BTreeSet::new());
        for (harness, name) in conversations {
            let of = index.files_of(sees, name).unwrap();
            files.extend(of.into_iter().map(|it| (it.sign_in, it.is.conversation)));
            helpers.extend(names(&index.helpers(sees, harness, name).unwrap()));
        }
        assert_eq!(files, speech);
        // (what an agent says is its own chat opens no other one of nobody's, and so not its helpers')
        assert!(helpers.iter().all(|(sign_in, name)| speech.contains(&(sign_in.clone(), name.strip_suffix("-helper").unwrap().into()))));
        let (mut copy, is_cut) = index.snapshot(sees, None, db::Most { chats: 1000, entries: 0 }, &[], LIMITS).unwrap();
        let mut count = |sql: &str| copy.query(sql, || false).unwrap().rows.len();
        let is = [count("SELECT 1 FROM sessions"), count("SELECT 1 FROM events WHERE role = 'user'"), count("SELECT 1 FROM events WHERE role = 'tool'")];
        assert_eq!((is, is_cut), ([speech.len(), speech.len(), calls.len()], false));
        found
    }
}
const LIMITS: QueryLimits = QueryLimits { sql_bytes: 4096, value_bytes: 8192, columns: 32, depth: 24, selects: 4, steps: 50_000_000, rows: 100_000, bytes: 1 << 26, memory: 256 << 20 };

/// Asks the databases what somebody sees, and what they change, as places in `$things`. The table is made here, since `deckhand-files` offers
/// no database without a schema of its own. One row, the -1, is of a kind that nobody knows. (Who sees the same is answered the same, and
/// the databases are asked once for that.)
macro_rules! asks {
    ($things:expr) => {{
        let folder = tempfile::tempdir().unwrap();
        let database = sqlite::open_cache(&folder.path().join("things.db"), &db::INDEX, Duration::from_secs(5)).unwrap();
        database.execute_batch("CREATE TEMP TABLE thing (id INTEGER PRIMARY KEY, kind TEXT, owner TEXT, locked INTEGER)").unwrap();
        database.execute("INSERT INTO thing VALUES (-1, 'future', 'unknown', 0)", ()).unwrap();
        for (id, thing) in $things.iter().enumerate() {
            let (kind, locked) = match &thing.is {
                Is::Note { locked } => ("note", *locked),
                Is::Skill => ("skill", false),
                Is::Speech(_) | Is::Call(_) => continue,
            };
            database.execute("INSERT INTO thing VALUES (?1, ?2, ?3, ?4)", (id as i64, kind, text_of(&thing.owner), locked)).unwrap();
        }
        let (chats, desk) = (Chats::of(&$things), Desk::new());
        let ask = move |it: &Sees| -> [BTreeSet<i64>; 2] {
            let _ = &folder;
            let sees = (listed(&it.notes), listed(&it.skills), it.nobodys);
            let changes = (listed(&it.changes), it.changes_locked, it.nobodys);
            let mut seen: BTreeSet<i64> = database.prepare_cached(SEES).unwrap().query_map(sees, |row| row.get(0)).unwrap().map(Result::unwrap).collect();
            // (these chats are as old as chats can be, and nobody has said for how long they are kept)
            let of_chats = db::Sees { since: 0, ..finds(desk.model(), Now { mono: Moment(0), wall: Wall::at(0) }, it) };
            chats.iter().for_each(|chats| seen.extend(chats.seen(&of_chats)));
            [seen, database.prepare_cached(CHANGES).unwrap().query_map(changes, |row| row.get(0)).unwrap().map(Result::unwrap).collect()]
        };
        let mut asked = BTreeMap::new();
        move |it: &Sees| asked.entry(format!("{it:?}")).or_insert_with(|| ask(it)).clone()
    }};
}

/// Every cell of the table, before and after a restart, and with *Agent memory* off. A database finds the same, by names alone on both sides.
#[test]
fn everybody_sees_and_changes_what_the_plan_says() {
    let (mut wrong, things) = (vec![], things());
    let mut asks = asks!(things);
    assert_eq!(asks(&sees(Desk::new().model(), &Caller::Core {}, Route::Asked)), [BTreeSet::new(), BTreeSet::new()], "a kind that nobody knows is nobody's own");
    for case in cases() {
        let (mut desk, _) = a_desk();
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
            let who = case.begins(&mut desk);
            for (route, may) in [(Route::Asked, case.asked), (Route::Unasked, case.unasked), (Route::AtStart, case.at_start)] {
                let may = if when == "without agent memory" && !who.is_user() { NOTHING } else { may };
                let sees = sees(desk.model(), &who, route);
                wrong.extend(may.wrong(&sees).into_iter().map(|cell| format!("{when}, {}, {route:?}: {cell}", case.name)));
                let should = [Act::See, Act::Change].map(|act| things.iter().enumerate().filter(|(_, thing)| may.says(act, &thing.name)).map(|(id, _)| id as i64).collect());
                assert_eq!(asks(&sees), should, "{when}, {}, {route:?}", case.name);
            }
        }
    }
    assert!(wrong.is_empty(), "{} cells are wrong:\n{}", wrong.len(), wrong.join("\n"));
}

#[test]
fn less_is_never_more_and_a_query_finds_what_may_says() {
    less_is_never_more(2_000);
}
#[test]
#[ignore = "the same for long: six times as many agents"]
fn less_is_never_more_for_long() {
    less_is_never_more(12_000);
}
fn less_is_never_more(rounds: usize) {
    let things = things();
    let mut asks = asks!(things);
    let mut dice = Dice(0x5ee5);
    // How often it was really less, or the same; and how often there was something to see, or to change.
    let mut happened = [0; 4];
    for round in 0..rounds {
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
        let its = |sees: &Sees| of_timelines(sees).map(|(_, those)| timelines().into_iter().filter(|(_, whose)| those.has(whose)).map(|(name, _)| name).collect::<BTreeSet<_>>());
        let (all_its, some_its) = (its(&all), its(&some));
        assert!(some_its.iter().zip(&all_its).all(|(some, all)| some.is_subset(all)), "round {round}: with less it has more of a timeline\n{agent:?}\n{less:?}");
        assert!(all.covers(&some), "round {round}: what is less isn't covered\n{agent:?}\n{less:?}");
        let is_gone = some_its != all_its || [Act::See, Act::Change].iter().any(|act| may(&some, *act) != may(&all, *act));
        assert!(!is_gone || !some.covers(&all), "round {round}: something is gone, and nobody says so");

        if round % 64 == 0 {
            assert_eq!(asks(&all), [Act::See, Act::Change].map(|act| may(&all, act)), "round {round}: a query finds something else\n{all:?}");
        }
    }
    assert!(happened.iter().all(|times| *times > rounds / 6), "the test itself hardly looks at some of it: {happened:?}");
}

// ---- which project a folder is

/// One folder of a repository stays that folder in a worktree, and nobody becomes another project by what stands in their own `.git`.
#[test]
fn a_worktree_is_its_main_project_with_the_folder_inside_kept() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/mono", &["/w/mono-fix"]);
    repository(&disk, "/w/tools", &["/w/tools-fix"]);
    disk.rename("/w/tools/.git", "/w/tools.git");
    disk.put("/w/tools-fix/.git", "gitdir: /w/tools.git/worktrees/tools-fix\n");
    disk.put("/w/forged/.git", "gitdir: /w/mono/.git/worktrees/mono-fix\n");
    disk.put("/w/mono/lib/.git", "gitdir: ../.git/modules/lib\n");
    disk.put("/w/mono/.git/modules/lib/config", "[core]\n\tworktree = ../../../lib\n");
    ["/w/mono-fix/services/a", "/w/mono/services/a", "/w/plain", "/w/mono/lib/src", "/w/tools-fix/cli"].iter().for_each(|folder| disk.folder(folder));
    for (what, folder, is) in [
        ("a worktree", "/w/mono-fix", Some("/w/mono")),
        ("a folder in it", "/w/mono-fix/services/a", Some("/w/mono/services/a")),
        ("one in the main checkout", "/w/mono/services/a", Some("/w/mono/services/a")),
        ("a folder that names a repository which doesn't know it", "/w/forged", Some("/w/forged")),
        ("a folder in no repository", "/w/plain", Some("/w/plain")),
        ("a submodule", "/w/mono/lib/src", Some("/w/mono/lib/src")),
        ("a worktree of a repository without a main checkout", "/w/tools-fix/cli", Some("/w/tools.git/cli")),
        ("a folder that isn't there", "/w/gone", None),
    ] {
        assert_eq!(owner_of(desk.model(), &place(folder)), Owner::Unknown, "{what}: nobody has looked");
        desk.does(|cx| workspace::opened_alone(cx, &place(folder)));
        looks(&mut desk);
        assert_eq!(owner_of(desk.model(), &place(folder)), is.map_or(Owner::Unknown, |is| Owner::Project(place(is))), "{what}");
        // (and a worker who looks itself says the same)
        let itself = workspace::mains_for_a_worker(Desk::new().model()).at(&mut disk.files(), &place(folder));
        assert_eq!(itself, is.map(place), "{what}: a worker");
    }
}

/// Between a restart and the first look at the disk, and when its worktree is gone or can't be read, an agent is where it was. As soon as
/// somebody saw another folder in that place, that counts, and as long as nobody can tell what that one is, it is nobody's: neither the
/// notes nor the links of the one before are its own.
#[test]
fn a_project_keeps_what_was_known_of_its_folder_and_another_folder_has_nothing_of_it() {
    let (mut desk, _) = a_desk();
    let who = an_agent(&mut desk, me(), AgentRole::TabAgent, Some(SITE_FIX));
    let wrong = |desk: &Desk, may: May| may.wrong(&sees(desk.model(), &who, Route::Asked));
    assert_eq!(wrong(&desk, IN_A_PROJECT), Vec::<String>::new());
    desk.restart(Ends::Killed);
    desk.does(tells);
    let before_told = May { own_chat: false, with: "", ..IN_A_PROJECT };
    assert_eq!(wrong(&desk, before_told), Vec::<String>::new(), "nobody has said yet with which account it runs");
    desk.does(|cx| runs(cx, me()));
    assert_eq!(wrong(&desk, IN_A_PROJECT), Vec::<String>::new());
    let (disk, folder) = (files(&desk), place("/w/mono-fix/site"));
    let changes: [(&str, &dyn Fn()); 2] = [("it can't be read", &|| disk.mode("/w/mono-fix", 0)), ("it is gone", &|| disk.delete("/w/mono-fix"))];
    for (what, change) in changes {
        change();
        looks_again(&mut desk);
        assert_eq!((wrong(&desk, IN_A_PROJECT), owner_of(desk.model(), &folder)), (vec![], Owner::Project(place("/w/mono/site"))), "{what}");
    }
    // It is let go of, and another folder comes. Who adds it can't be told which repository that is in.
    desk.does(|cx| assert_eq!(workspace::forget_missing(cx, None), [project(SITE_FIX)]));
    assert_eq!(wrong(&desk, IN_A_PROJECT), Vec::<String>::new());
    disk.folder("/w/mono-fix/site");
    disk.put("/w/mono-fix/.git", "gitdir: /srv/another\n");
    disk.mode("/w/mono-fix/.git", 0);
    let mut window = desk.window();
    let new = adds(&mut desk, &mut window, "/w/mono-fix/site").unwrap();
    let another = an_agent(&mut desk, AgentId::here(2), AgentRole::TabAgent, Some(new.local.get()));
    for who in [&who, &another] {
        assert_eq!(AGENT_NOWHERE.wrong(&sees(desk.model(), who, Route::Asked)), Vec::<String>::new());
    }
    assert_eq!(owner_of(desk.model(), &folder), Owner::Unknown);
    disk.delete("/w/mono-fix/.git");
    looks_again(&mut desk);
    assert_eq!(owner_of(desk.model(), &folder), Owner::Project(folder));
}

// ---- links

/// What the window shows of links: in Settings, and in each project's row.
type Shown = (Vec<(u64, u64)>, BTreeMap<u64, Vec<u64>>);
fn shown(desk: &mut Desk, window: &mut Someone) -> Shown {
    desk.hears(window);
    let (views, number) = (window.views.views(), |project: &ProjectId| project.local.get());
    let settings = views.settings.as_ref().unwrap().memory_links.iter().map(|MemoryLink { project, other }| (number(project), number(other)));
    let rows = views.projects.as_ref().unwrap().0.iter().filter_map(|(project, row)| Some((number(project), row.linked.as_ref()?.iter().map(number).collect())));
    (settings.collect(), rows.collect())
}
fn told(desk: &Desk) -> Vec<String> {
    desk.model()[Probe].live("memory").map_or(vec![], |all| all.lines().map(String::from).collect())
}

/// Both ways, once however it is said, only between two projects that are here, and it stays with their folders: when one of them gets
/// another id, and when it goes elsewhere.
#[test]
fn a_link_is_between_two_projects_that_are_here() {
    let mut desk = a_world();
    let disk = files(&desk);
    let mut window = desk.window();
    disk.folder("/w/gone");
    let gone = adds(&mut desk, &mut window, "/w/gone").unwrap().local.get();
    disk.delete("/w/gone");
    looks_again(&mut desk);
    desk.watch(&mut window, &[ViewName::Settings, ViewName::Projects]);
    for (what, one, other, code) in [
        ("itself", SITE, SITE, ErrorCode::BadArguments),
        ("its own worktree", SITE, SITE_FIX, ErrorCode::BadArguments),
        ("one that nobody knows", SITE, 99, ErrorCode::NotFound),
        ("one whose folder isn't there", SITE, gone, ErrorCode::NotNow),
    ] {
        assert_eq!(links(&mut desk, &mut window, one, other, true), Refused(code), "{what}");
        assert_eq!(links(&mut desk, &mut window, other, one, true), Refused(code), "{what}, the other way round");
    }
    desk.asks(&mut window, MemoryLinkProjects { project: project(SITE), other: "prj_3@0707070707070707".parse().unwrap(), linked: true });
    assert!(matches!(desk.answer(&mut window), Refused(_)), "one of another machine");
    assert_eq!((shown(&mut desk, &mut window), told(&desk)), (Default::default(), vec![]));

    // By its worktree, and then again from the other end: that is the same link.
    let link = |shop| (vec![(shop, SITE)], [(SITE, vec![shop]), (SITE_FIX, vec![shop]), (shop, vec![SITE, SITE_FIX])].into());
    for (one, other) in [(SITE_FIX, SHOP), (SHOP, SITE), (SITE, SHOP)] {
        assert_eq!(links(&mut desk, &mut window, one, other, true), Done);
        assert_eq!((shown(&mut desk, &mut window), told(&desk)), (link(SHOP), vec!["Links".into()]));
    }
    desk.does(|cx| cx.model[Workspace].forbid(&place("/w/mono/shop")));
    assert_eq!(shown(&mut desk, &mut window), Default::default());
    let shop = adds(&mut desk, &mut window, "/w/mono/shop").unwrap().local.get();
    assert!(shop != SHOP);
    assert_eq!(shown(&mut desk, &mut window), link(shop));
    // It goes elsewhere, and another folder has its place.
    disk.rename("/w/mono/shop", "/w/mono/store");
    disk.folder("/w/mono/shop");
    let opened = workspace::OpenIn { folder: place("/w/mono/store"), project: None, alone: true };
    desk.does(|cx| workspace::works_in(cx, "ses_1".parse().unwrap(), Some(opened)));
    looks_again(&mut desk);
    assert_eq!(workspace::folder_of(desk.model(), project(shop)), Ok(&place("/w/mono/store")));
    let new = adds(&mut desk, &mut window, "/w/mono/shop").unwrap().local.get();
    assert_eq!(shown(&mut desk, &mut window), (vec![(SITE, shop)], link(shop).1));
    assert_eq!(links(&mut desk, &mut window, SITE, new, false), Refused(ErrorCode::NotFound));
    assert_eq!(links(&mut desk, &mut window, SITE, shop, false), Done);
    assert_eq!((shown(&mut desk, &mut window), told(&desk)), (Default::default(), vec!["Links".into(), "Links".into()]));
}
/// The site is only there in its worktree, and the shop's folder goes to where it was: that is one project then, and no link.
#[test]
fn a_folder_that_goes_to_where_its_linked_one_was_is_that_one() {
    let mut desk = Desk::new();
    let disk = files(&desk);
    repository(&disk, "/w/mono", &["/w/mono-fix"]);
    let [fix, shop] = projects(&mut desk, ["/w/mono-fix/site", "/w/mono/shop"]).map(|it| it.local.get());
    let mut window = desk.window();
    assert_eq!(links(&mut desk, &mut window, fix, shop, true), Done);
    disk.rename("/w/mono/shop", "/w/mono/site");
    disk.folder("/w/mono/shop");
    let opened = workspace::OpenIn { folder: place("/w/mono/site"), project: None, alone: true };
    desk.does(|cx| workspace::works_in(cx, "ses_1".parse().unwrap(), Some(opened)));
    looks_again(&mut desk);
    assert_eq!(workspace::folder_of(desk.model(), project(shop)), Ok(&place("/w/mono/site")));
    assert!(desk.model()[Memory].links.is_empty());
}
/// Whoever takes a link away takes that one away, also if a disk is, or hears that there is none.
#[test]
fn a_link_is_taken_away_by_what_was_known_of_its_folders() {
    let replaced = |disk: &Disk| {
        disk.delete("/w/mono-fix");
        disk.folder("/w/mono-fix/site");
    };
    type Meanwhile<'a> = &'a dyn Fn(&Disk);
    let cases: [(&str, Meanwhile<'_>, Heard); 4] = [
        ("nothing", &|_| {}, Done),
        ("its worktree can't be read", &|disk| disk.mode("/w/mono-fix", 0), Done),
        ("it is gone", &|disk| disk.delete("/w/mono-fix"), Done),
        ("another folder is there", &replaced, Refused(ErrorCode::NotFound)),
    ];
    for (what, meanwhile, answer) in cases {
        let (mut desk, mut window) = a_desk();
        assert_eq!(links(&mut desk, &mut window, SITE_FIX, OTHER, true), Done);
        meanwhile(&files(&desk));
        looks_again(&mut desk);
        let stays = answer != Done;
        assert_eq!(links(&mut desk, &mut window, SITE_FIX, OTHER, false), answer, "{what}");
        assert_eq!(desk.model()[Memory].linked_to(&place("/w/mono/site")).contains(&place("/srv/other")), stays, "{what}");
        assert_eq!(links(&mut desk, &mut window, SITE_FIX, OTHER, false), Refused(ErrorCode::NotFound), "{what}, a second time");
    }
}

fn an_atlas(desk: &mut Desk) -> Someone {
    let caller = an_agent(desk, AgentId::here(9), AgentRole::Atlas, None);
    desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() })
}
/// The question says all that the user agrees to: both folders and what becomes of them, or the days. A yes to that is none to another
/// folder in the place of one.
#[test]
fn agreeing_to_a_link_does_not_link_a_replacement_folder() {
    let (mut desk, mut window) = a_desk();
    let mut atlas = an_atlas(&mut desk);
    let link = |linked| Command::from(MemoryLinkProjects { project: project(SITE_FIX), other: project(OTHER), linked });
    let others = |desk: &Desk| desk.model()[Memory].linked_to(&place("/srv/other"));
    let (site, linked) = (place("/w/mono/site"), "Let /srv/other and /w/mono/site find each other's chats and notes.");
    for (command, words, is_linked) in [
        (MemorySetRetention { days: 30 }.into(), "Let old chats be searched for 30 days.", false),
        (MemorySetRetention { days: 0 }.into(), "Let old chats be searched for ever.", false),
        (link(true), linked, true),
        (link(false), "Let /srv/other and /w/mono/site no longer find each other's chats and notes.", false),
    ] {
        desk.asks(&mut atlas, command);
        assert!(matches!(desk.answer(&mut atlas), Asks(..)));
        let (ask, asked, token) = desk.question(&mut window).unwrap();
        assert_eq!(asked, words);
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!((desk.answer(&mut window), desk.answer(&mut atlas)), (Done, finished(Done)));
        assert_eq!(others(&desk).contains(&site), is_linked);
    }
    desk.asks(&mut atlas, link(false));
    assert_eq!((desk.answer(&mut atlas), desk.question(&mut window)), (Refused(ErrorCode::NotFound), None), "nobody is asked about nothing");

    desk.asks(&mut atlas, link(true));
    let (ask, asked, token) = desk.question(&mut window).unwrap();
    assert_eq!(asked, linked);
    files(&desk).delete("/w/mono-fix");
    files(&desk).folder("/w/mono-fix/site");
    looks_again(&mut desk);
    desk.asks(&mut window, ConfirmAccept { ask, token });
    desk.hears(&mut window);
    assert_eq!(others(&desk), BTreeSet::new());
}

/// *Agent memory* is the user's alone, at this machine. Atlas may set the rest, once the user says yes; and nobody else.
#[test]
fn nobody_else_sets_any_of_it() {
    let (mut desk, mut window) = a_desk();
    let (mut atlas, mut browser, mut agent) = (an_atlas(&mut desk), desk.browser(), desk.agent(1, Level::Free));
    let set = |desk: &Desk| (desk.model()[Memory].is_on(), desk.model()[Memory].days(), desk.model()[Memory].links.len());
    let before = set(&desk);
    let commands = || -> [deckhand_protocol::command::Command; 4] {
        let link = MemoryLinkProjects { project: project(SITE), other: project(OTHER), linked: true };
        [MemorySetEnabled { on: false }.into(), MemorySetEnabled { on: true }.into(), MemorySetRetention { days: 1 }.into(), link.into()]
    };
    for (who, may_ask) in [(&mut browser, [false; 4]), (&mut agent, [false; 4]), (&mut atlas, [false, false, true, true])] {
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

    // (for ever isn't what it is by itself)
    for days in [20, 0] {
        assert_eq!(sets(&mut desk, &mut window, days), Done);
        desk.restart(Ends::Killed);
        window = desk.window();
        desk.watch(&mut window, &[ViewName::Settings]);
        assert_eq!((shows(&mut desk, &mut window), told(&desk)), ((true, days), vec![]), "nothing is told again");
    }
}

/// Where a row can't be read, less is allowed and never more, and what the user says anew counts. One that says what nobody here would have
/// written can't be read, either.
#[test]
fn what_cant_be_read_is_off() {
    let (mut desk, mut window) = a_desk();
    assert_eq!(links(&mut desk, &mut window, SITE, OTHER, true), Done);
    let link = |one: &str, other: &str| json!([one, other]);
    let turned_round = link("/w/mono/site", "/srv/api");
    let linked = [(link("/w/mono/shop", "/w/mono/site"), json!(1)), (turned_round.clone(), json!({})), (link("/w/mono/site", "/w/mono/site"), json!({}))];
    for set in [json!({ "on": "always" }), json!({ "on": true, "days": 36_501 })] {
        for (table, key, row) in linked.iter().map(|(key, row)| ("memory_links", key, row)).chain([("memory", &json!(null), &set)]) {
            desk.there.0.borrow_mut().store.insert((table.into(), key.to_string()), row.to_string());
        }
        desk.restart(Ends::Killed);
        let memory = &desk.model()[Memory];
        assert_eq!((memory.is_on(), memory.days()), (false, 365));
        assert_eq!(memory.linked_to(&place("/w/mono/site")), [place("/srv/other")].into(), "the other link is there");
    }
    desk.does(tells);
    let mut window = desk.window();
    desk.asks(&mut window, MemorySetEnabled { on: true });
    assert_eq!(desk.answer(&mut window), Done);
    // (gone is gone, also for the Deckhand that could have read it)
    looks_again(&mut desk);
    assert_eq!(links(&mut desk, &mut window, SITE, SHOP, false), Done);
    desk.restart(Ends::Killed);
    let has = |key: &Value| desk.there.0.borrow().store.contains_key(&("memory_links".into(), key.to_string()));
    assert!(desk.model()[Memory].is_on() && !desk.model()[Memory].set.has_unread() && !has(&linked[0].0) && has(&turned_round));
}

// ---- while a search is at work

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
        let who = an_agent(&mut desk, me(), AgentRole::TabAgent, Some(SITE));
        let before = sees(desk.model(), &who, Route::Asked);
        meanwhile(&mut desk, &mut window);
        assert_eq!(sees(desk.model(), &who, Route::Asked).covers(&before), is_shown, "{what}");
    }
}

// ---- what the first review found, beside what is above

/// Wherever a child was put by a link, it has nothing there as soon as whoever started it doesn't get to it any more; and again when they
/// do. One in a worktree is in the same project.
#[test]
fn a_child_does_not_keep_a_projects_notes_after_its_starter_loses_the_link() {
    let (mut desk, mut window) = a_desk();
    let role = AgentRole::TabAgent;
    let parent = an_agent(&mut desk, me(), role, Some(SITE));
    let [shops, fixes] = [(2, SHOP), (3, SITE_FIX)].map(|(n, at)| {
        let by = StartedBy::Agent { agent: me(), place: Reach::LinkedProjects, beside: true, for_job: false, asked: None };
        desk.does(|cx| policy::begins(cx, AgentId::here(n), Origin::new(by, Some(project(at)), Confinement::None, true)).unwrap());
        an_agent(&mut desk, AgentId::here(n), role, Some(at))
    });
    let shop = Owner::Project(place("/w/mono/shop"));
    let row = Row { owner: &shop, what: What::Note { locked: false } };
    let may = |desk: &Desk, who| [Act::See, Act::Change].map(|act| sees(desk.model(), who, Route::Asked).may(act, &row));
    let before = sees(desk.model(), &shops, Route::Asked);
    for is_linked in [true, false, true] {
        assert_eq!(links(&mut desk, &mut window, SITE, SHOP, is_linked), Done);
        assert_eq!([&parent, &shops, &fixes].map(|who| may(&desk, who)), [[is_linked, false], [is_linked; 2], [is_linked, false]]);
        assert_eq!(sees(desk.model(), &shops, Route::Asked).covers(&before), is_linked);
        assert!(policy::rights_of(desk.model(), &AgentId::here(3)).is_some());
    }
}

/// Another folder stands where a child works that was started over a link, and nobody can tell what it is: it is near to nothing then.
#[test]
fn a_replaced_folder_that_nobody_can_read_is_near_to_nothing() {
    let (mut desk, mut window) = a_desk();
    an_agent(&mut desk, me(), AgentRole::TabAgent, Some(SHOP));
    let child = AgentId::here(2);
    let by = StartedBy::Agent { agent: me(), place: Reach::LinkedProjects, beside: true, for_job: false, asked: None };
    desk.does(|cx| policy::begins(cx, child, Origin::new(by, Some(project(SITE_FIX)), Confinement::None, true)).unwrap());
    assert!(policy::rights_of(desk.model(), &child).is_some());
    desk.watch(&mut window, &[ViewName::Settings, ViewName::Projects]);

    let disk = files(&desk);
    disk.delete("/w/mono-fix");
    disk.folder("/w/mono-fix/site");
    disk.put("/w/mono-fix/.git", "gitdir: /srv/another\n");
    disk.mode("/w/mono-fix/.git", 0);
    looks_again(&mut desk);

    assert_eq!(workspace::main_of(desk.model(), project(SITE_FIX)), None);
    assert_eq!([SITE, SHOP].map(|it| policy::between(desk.model(), Some(project(it)), Some(project(SITE_FIX)))), [Reach::AllLocal; 2]);
    assert!(policy::rights_of(desk.model(), &child).is_none());
    assert!(!shown(&mut desk, &mut window).1.contains_key(&SITE_FIX));
}

/// A link is between the main folders, also of a project that was one itself and goes into a worktree.
#[test]
fn a_linked_folder_that_goes_into_a_worktree_is_linked_by_its_main_one() {
    let (mut desk, mut window) = a_desk();
    assert_eq!(links(&mut desk, &mut window, SITE, OTHER, true), Done);
    let disk = files(&desk);
    disk.rename("/srv/other", "/w/mono-fix/moved");
    disk.folder("/srv/other");
    let opened = workspace::OpenIn { folder: place("/w/mono-fix/moved"), project: None, alone: true };
    desk.does(|cx| workspace::works_in(cx, "ses_1".parse().unwrap(), Some(opened)));
    looks_again(&mut desk);

    assert_eq!(workspace::main_of(desk.model(), project(OTHER)), Some(&place("/w/mono/moved")));
    assert_eq!(desk.model()[Memory].linked_to(&place("/w/mono/site")), ["/w/mono/shop", "/w/mono/moved"].map(place).into());
    assert_eq!(links(&mut desk, &mut window, SITE, OTHER, false), Done);
}

/// And it stays at its place if another folder is there since: that is a worktree of a repository that nobody linked, which goes elsewhere
/// later without it.
#[test]
fn a_worktree_in_the_place_of_a_linked_folder_takes_no_link_along() {
    let (mut desk, mut window) = a_desk();
    assert_eq!(links(&mut desk, &mut window, SITE, OTHER, true), Done);
    let disk = files(&desk);
    let is = |desk: &Desk| (workspace::folder_of(desk.model(), project(OTHER)).cloned(), workspace::main_of(desk.model(), project(OTHER)).cloned());
    let linked = |desk: &Desk| desk.model()[Memory].linked_to(&place("/w/mono/site"));

    disk.delete("/srv/other");
    repository(&disk, "/w/mono", &["/srv/other"]);
    // (it alone is looked at)
    assert_eq!(adds(&mut desk, &mut window, "/srv/other"), Ok(project(OTHER)));
    assert_eq!(is(&desk), (Ok(place("/srv/other")), Some(place("/w/mono"))));
    assert_eq!(linked(&desk), ["/w/mono/shop", "/srv/other"].map(place).into());

    looks_again(&mut desk);
    // (as `git worktree move` does)
    disk.rename("/srv/other", "/srv/elsewhere");
    disk.put("/w/mono/.git/worktrees/other/gitdir", "/srv/elsewhere/.git\n");
    disk.folder("/srv/other");
    let opened = workspace::OpenIn { folder: place("/srv/elsewhere"), project: None, alone: true };
    desk.does(|cx| workspace::works_in(cx, "ses_1".parse().unwrap(), Some(opened)));
    looks_again(&mut desk);
    assert_eq!(is(&desk), (Ok(place("/srv/elsewhere")), Some(place("/w/mono"))));
    assert_eq!(linked(&desk), ["/w/mono/shop", "/srv/other"].map(place).into());
}

/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::NOTES_MAX | W::NOTES_OF_ONE_MAX => notes::there_are_so_many_notes_at_most,
        W::PINNED_CHARS_MAX => notes::all_pinned_notes_of_an_agent_fit_at_its_start,
        W::NOTES_A_DAY_STRICT | W::NOTES_A_DAY_BALANCED => notes::agents_change_notes_so_many_times_a_day,
        W::PAGE_BYTES_MAX => asks::a_page_is_so_long_and_all_of_a_huge_turn_is_read,
        W::ENTRIES_MAX => timelines::a_timeline_takes_so_many_entries,
        W::ENTRIES_A_DAY_STRICT | W::ENTRIES_A_DAY => timelines::agents_add_so_many_entries_a_day,
    }
};
