//! A starts B, and B starts C. Meanwhile the user changes what they chose, one of them goes on in another project, is forgotten or
//! left behind, and a choice can't be read any more: everything that can happen, in every order, each core beginning where the
//! last one ended. A can be from another machine, which says anew what it may there.
//!
//! **What the plan promises (§3.13), and all that is held here: whatever an agent starts may at no moment do more than the agent
//! could itself at that moment.** That is said of what it is allowed and of how far it gets, and so it is looked at twice: *equally
//! far from itself* no agent may more than its starter, and *no place* is in reach of it that isn't in its starter's.
//!
//! What isn't promised:
//! - That the agent could do it *when it started the other*. A setting that the user changes holds for both from the next turn on,
//!   in either direction.
//! - That what is one's own work stays the same. Whoever is sent to a linked project works there: what its agents share, like their
//!   notes, is its own then, and still not its starter's.
//!
//! If the starter is forgotten, what counts is what it could if it came back.

use std::collections::{HashMap, VecDeque};

use deckhand_protocol::{
    authority::{About, Agents, Is, row},
    policy::{Act, Bounds, Capability, Control, Decision, Level, Policies, PolicyAct, PolicyCapability, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, Reach},
    which::{Place, Yes},
};

use super::{
    super::{forgotten, stands},
    *,
};

const ALL: [u64; 3] = [1, 2, 3];
/// Where somebody from another machine is: in no project, and equally far from all.
const NOWHERE: u64 = 9;
/// 1 and 2 are linked, and 2 and 3 are. So 3 isn't linked to 1.
const fn apart(one: u64, other: u64) -> Reach {
    match one.abs_diff(other) {
        0 => Reach::SameProject,
        1 => Reach::LinkedProjects,
        _ => Reach::AllLocal,
    }
}

// ---- what can happen
#[derive(Debug, Clone, Copy, PartialEq)]
enum It {
    /// The one before it starts it, in this project.
    Starts(u64, How, u64),
    /// The user has it go on in this project. (One from another machine: that says anew what it may, more or less than before.)
    GoesOn(u64, u64),
    Forgotten(u64),
    Chooses(Choice),
    /// What the user chose for project 2.
    CantBeRead,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// In its own session, with all that it has.
    AsItIs,
    Beside,
    ForAJob,
    /// Confined, and with less than it has.
    WithLess,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Choice {
    Strict,
    Free,
    /// No agent of a tab works on files, in project 1. Nor does Atlas, anywhere.
    NoFiles,
    /// They delete nothing and get no farther than their session, in project 2.
    Little,
    /// Everybody looks after all of Deckhand, everywhere.
    Much,
}
fn events() -> Vec<It> {
    let starts = [(2, How::AsItIs, 1), (2, How::Beside, 2), (2, How::WithLess, 3), (3, How::Beside, 1), (3, How::AsItIs, 2), (3, How::ForAJob, 3)];
    let chooses = [Choice::Strict, Choice::Free, Choice::NoFiles, Choice::Little, Choice::Much];
    let others = [It::GoesOn(1, 2), It::GoesOn(2, 3), It::GoesOn(3, 1), It::Forgotten(1), It::Forgotten(2), It::CantBeRead];
    starts.map(|(n, how, at)| It::Starts(n, how, at)).into_iter().chain(chooses.map(It::Chooses)).chain(others).collect()
}
impl Choice {
    fn sets(self) -> Vec<PolicySet> {
        const TAB: AgentRole = AgentRole::TabAgent;
        let everywhere = |change| PolicySet { change, place: Place::Default(Yes) };
        let within = |n, change| PolicySet { change, place: Place::Project(project(n)) };
        match self {
            Self::Strict => vec![everywhere(PolicyChange::Preset(PolicyPreset { preset: Level::Strict, role: None }))],
            Self::Free => vec![everywhere(PolicyChange::Preset(PolicyPreset { preset: Level::Free, role: None }))],
            Self::NoFiles => {
                let deny = |role| PolicyChange::Capability(PolicyCapability { role, capability: Capability::Files, decision: Decision::Deny });
                vec![within(1, deny(TAB)), everywhere(deny(AgentRole::Atlas))]
            }
            Self::Little => vec![
                within(2, PolicyChange::Act(PolicyAct { role: TAB, act: Act::Delete, decision: Decision::Deny })),
                within(2, PolicyChange::Reach(PolicyReach { role: TAB, reach: Reach::OwnSession })),
            ],
            Self::Much => {
                let each = |role| [PolicyChange::Control(PolicyControl { role, control: Control::Deckhand }), PolicyChange::Reach(PolicyReach { role, reach: Reach::PairedMachines })];
                AgentRole::ALL.iter().flat_map(|role| each(*role)).map(everywhere).collect()
            }
        }
    }
}

/// All that a core leaves for the next one.
type Store = BTreeMap<(String, String), String>;
/// The first one of them, on another machine.
fn visitor() -> AgentId {
    "agt_1@0707070707070707".parse().unwrap()
}
fn id(store: &Store, n: u64) -> AgentId {
    if n == 1 && store.contains_key(&key(&visitor())) { visitor() } else { agent(n) }
}
fn key(agent: &AgentId) -> (String, String) {
    ("agent_origins".into(), serde_json::json!(agent).to_string())
}
/// It has this preset on its own machine, and is let out.
fn visits(role: AgentRole, level: Level) -> StartedBy {
    let mut home = Policy::preset(level);
    home.roles.get_mut(&role).unwrap().reach = Reach::PairedMachines;
    StartedBy::Elsewhere { rights: Box::new(Policies::new(home).rights(None, role, Confinement::None, true).unwrap()) }
}
/// Where each of them is, as the store has it. `None`: it isn't there, or for good.
fn lives(store: &Store, n: u64) -> Option<u64> {
    let row = origin(store, n)?;
    (row.get("forgotten").is_none()).then(|| row.get("project").map_or(NOWHERE, |it| serde_json::from_value::<ProjectId>(it.clone()).unwrap().local.get()))
}
fn origin(store: &Store, n: u64) -> Option<serde_json::Value> {
    let row = store.get(&key(&id(store, n)))?;
    Some(serde_json::from_str(row).unwrap())
}
fn changes(store: &Store) -> Vec<Change> {
    // (what else there is, each core writes anew)
    let ours = ["policy", "agent_origins"].map(|table| store.iter().filter(move |((of, _), _)| of == table).map(move |((_, key), row)| Change { table, key: key.clone(), row: Some(row.clone()) }));
    ours.into_iter().flatten().collect()
}
fn left(room: &Room) -> Store {
    room.desk.there.0.borrow().store.iter().filter(|((table, _), _)| ["policy", "agent_origins"].contains(&&**table)).map(|(key, row)| (key.clone(), row.clone())).collect()
}

/// What is there after it. `None`: it can't happen now, or the core refused it.
fn after(store: &Store, it: It, met: &mut BTreeMap<&'static str, usize>) -> Option<Store> {
    let room = || Room::new(&changes(store));
    // As in a command: refused, nothing of it stays. (What is left of that room isn't looked at.)
    let mut begins = |n: u64, origin: Origin, [well, badly]: [&'static str; 2]| {
        let (mut room, mut result) = (room(), None);
        room.desk.does(|cx| result = Some(super::begins(cx, id(store, n), origin)));
        let has_begun = result.expect("it was tried").is_ok();
        *met.entry(if has_begun { well } else { badly }).or_default() += 1;
        has_begun.then(|| left(&room))
    };
    match it {
        It::Starts(n, how, at) => {
            let from = lives(store, n - 1).filter(|_| origin(store, n).is_none())?;
            let place = if how != How::Beside && from == at { Reach::OwnSession } else { apart(from, at) };
            let some = BTreeMap::from([(Capability::Files, Decision::Ask), (Capability::Workspace, Decision::Allow)]);
            let less = Bounds { level: Level::Balanced, control: Control::OwnWork, capabilities: some, ..Bounds::none() };
            let asked = (how == How::WithLess).then(|| Box::new(less));
            let by = StartedBy::Agent { agent: id(store, n - 1), place, beside: how == How::Beside, for_job: how == How::ForAJob, asked };
            let confinement = if how == How::WithLess { Confinement::Sandboxed } else { Confinement::None };
            begins(n, Origin::new(by, Some(project(at)), confinement, true), ["a start", "a start that is refused"])
        }
        It::GoesOn(n, at) => {
            let from = lives(store, n).filter(|there| *there != at)?;
            if from == NOWHERE {
                let before = serde_json::from_value::<Origin>(origin(store, n)?).unwrap().by;
                let StartedBy::Elsewhere { rights } = &before else { panic!("it is from elsewhere") };
                let now = visits(rights.role, if before == visits(rights.role, Level::Free) { Level::Strict } else { Level::Free });
                return begins(n, Origin::new(now, None, Confinement::None, true), ["may something else at home", "may nothing any more"]);
            }
            let by = StartedBy::User { role: AgentRole::Atlas };
            begins(n, Origin::new(by, Some(project(at)), Confinement::None, true), ["goes on elsewhere", "can't go on there"])
        }
        It::Forgotten(n) => {
            lives(store, n)?;
            let mut room = room();
            room.desk.does(|cx| forgotten(cx, &id(store, n)));
            Some(left(&room))
        }
        It::Chooses(choice) => {
            let mut room = room();
            choice.sets().into_iter().for_each(|set| room.sets(set));
            Some(left(&room))
        }
        It::CantBeRead => {
            let mut store = store.clone();
            store.insert(("policy".into(), serde_json::json!(project(2)).to_string()), "7".into());
            Some(store)
        }
    }
}

// ---- what each may
/// What is tried at each distance: a command of each area with each kind of change, about what is the user's, and one that opens
/// a tab.
struct Tries(Vec<(Command, Is)>);
impl Tries {
    fn new() -> Self {
        let commands = commands::one_of_each();
        let mut seen = BTreeSet::new();
        let is_new = |command: &CommandName| {
            let row = row(*command);
            let Agents::May { capability, .. } = row.agents else { return false };
            matches!(row.about, About::Thing | About::Shared | About::NewAgent | About::JobText | About::Agent) && seen.insert((capability, row.act, row.about))
        };
        let is = |about| match about {
            About::Thing => Is::Thing { started: false, taken_over: false },
            About::Shared => Is::Shared,
            About::NewAgent => Is::NewAgent { beside: true, started: false, other_account: false },
            About::JobText => Is::JobText { beyond_author: true },
            _ => Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false },
        };
        Self(CommandName::ALL.iter().copied().filter(is_new).map(|command| (commands[&command].clone(), is(row(command).about))).collect())
    }
    /// In the order of `Answers`.
    fn each(&self) -> impl Iterator<Item = (&Command, Target)> {
        self.0.iter().flat_map(|(command, is)| Reach::ALL.iter().map(move |at| (command, Target::new(*at, *is))))
    }
}
/// 0: refused, 1: asked, 2: done.
fn how_far_it_gets(end: &End) -> u8 {
    match end {
        End::Refused(_) => 0,
        End::Asked => 1,
        End::Done => 2,
    }
}

/// The gate goes by how an agent stands. So whoever stands as somebody did before isn't asked everything once more, but something
/// else each time: the answer is the same.
#[derive(Default)]
struct Answers {
    of: HashMap<String, Vec<u8>>,
    turn: usize,
}
impl Answers {
    fn all(&mut self, room: &mut Room, tries: &Tries, agent: AgentId) -> Vec<u8> {
        let (role, stands) = match stands(room.desk.model(), &agent) {
            Ok(rights) => (rights.role, Some(format!("{rights:?}"))),
            Err(why) => (why.expect("somebody knows why").role(), None),
        };
        let who = room.comes(Caller::Agent { agent, role }, Gets::Nothing);
        let mut end = |(command, about): (&Command, Target)| {
            let end = room.sends(who, command, about);
            if end == End::Asked {
                room.says_no();
            }
            how_far_it_gets(&end)
        };
        // Whoever was left behind is told no, whatever they try.
        let there = stands.as_ref().map_or(Some(vec![0; tries.0.len() * Reach::ALL.len()]), |stands| self.of.get(stands).cloned());
        if let Some(there) = there {
            for _ in 0..3 {
                self.turn += 7;
                let at = self.turn % there.len();
                let tried = tries.each().nth(at).expect("one of them");
                assert_eq!(end(tried), there[at], "{:?} about {:?}: {agent} stands as {stands:?}", tried.0.name(), tried.1);
            }
            return there;
        }
        let there: Vec<u8> = tries.each().map(end).collect();
        self.of.insert(stands.expect("else it would be told no"), there.clone());
        there
    }
}

/// Nobody may more than whoever started them, now.
fn judge(store: &Store, tries: &Tries, answers: &mut Answers, met: &mut BTreeMap<&'static str, usize>, story: &[It]) {
    // Whoever is forgotten comes back, in a world that is the same but for that.
    let mut back = store.clone();
    let mut were_forgotten = false;
    for ((table, _), row) in &mut back {
        if table == "agent_origins" {
            let mut origin: serde_json::Value = serde_json::from_str(row).unwrap();
            were_forgotten |= origin.as_object_mut().unwrap().remove("forgotten").is_some();
            *row = origin.to_string();
        }
    }
    let mut room = Room::new(&changes(store));
    let mut with_all = were_forgotten.then(|| Room::new(&changes(&back)));
    let mut may = [None, None, None];
    for n in ALL {
        let Some(home) = lives(&back, n) else { continue };
        let now = lives(store, n).map(|_| answers.all(&mut room, tries, id(store, n)));
        let then = with_all.as_mut().map(|room| answers.all(room, tries, id(store, n)));
        if let (Some(now), Some(then)) = (&now, &then) {
            assert_eq!(now, then, "{n} has more or less because somebody is forgotten: {story:?}");
        }
        may[n as usize - 1] = now.or(then).map(|it| (home, it));
    }
    let mut meets = |what| *met.entry(what).or_default() += 1;
    for n in [2, 3] {
        let (Some((its_home, its)), Some((starters_home, starters))) = (&may[n - 1], &may[n - 2]) else { continue };
        for ((command, about), (its, starters)) in tries.each().zip(its.iter().zip(starters)) {
            assert!(its <= starters, "{n} may more than whoever started it: {} {about:?} ({its}, and {starters}) after {story:?}", command.name());
        }
        // Of what is no more an agent's own the nearer it is. (`None`: on another machine.)
        for (nth, (command, is)) in tries.0.iter().enumerate().filter(|(_, (_, is))| matches!(is, Is::Agent { .. } | Is::NewAgent { .. } | Is::JobText { .. })) {
            for place in [Some(1), Some(2), Some(3), None] {
                let from = |all: &[u8], home| all[nth * Reach::ALL.len() + place.map_or(Reach::PairedMachines, |place| apart(home, place)) as usize];
                let (its, starters) = (from(its, *its_home), from(starters, *starters_home));
                assert!(its <= starters, "{n} gets where whoever started it doesn't: {} about {is:?} in {place:?} ({its}, and {starters}) after {story:?}", command.name());
            }
        }
        meets(match (its.iter().any(|it| *it > 0), its == starters, lives(store, n as u64 - 1).is_some()) {
            (false, ..) => "left behind",
            (_, true, true) => "as much as its starter",
            (_, false, true) => "less than its starter",
            (.., false) => "its starter is forgotten",
        });
    }
}

/// All that can happen in so many steps after `begun`, each world once. `first`: where the first of them is from.
fn each_order(first: StartedBy, begun: &[It], steps: usize) -> BTreeMap<&'static str, usize> {
    let mut room = Room::new(&[]);
    let (one, place) = if matches!(first, StartedBy::Elsewhere { .. }) { (visitor(), None) } else { (agent(1), Some(project(1))) };
    room.desk.does(|cx| begins(cx, one, Origin::new(first, place, Confinement::None, true)).unwrap());
    let (tries, mut answers, mut met) = (Tries::new(), Answers::default(), BTreeMap::new());
    let first = begun.iter().fold(left(&room), |store, it| after(&store, *it, &mut met).expect("they start"));
    let mut seen = BTreeSet::from([first.clone()]);
    let mut next = VecDeque::from([(first, begun.to_vec())]);
    while let Some((store, story)) = next.pop_front() {
        judge(&store, &tries, &mut answers, &mut met, &story);
        if story.len() == begun.len() + steps {
            continue;
        }
        for it in events() {
            if let Some(then) = after(&store, it, &mut met).filter(|then| seen.insert(then.clone())) {
                next.push_back((then, [&story[..], &[it]].concat()));
            }
        }
    }
    println!("{one}, {begun:?} and {steps} steps: {} worlds, {} ways to stand, {} tries for each, {met:?}", seen.len(), answers.of.len(), tries.0.len() * Reach::ALL.len());
    met
}

const ATLAS: StartedBy = StartedBy::User { role: AgentRole::Atlas };
const TAB: StartedBy = StartedBy::User { role: AgentRole::TabAgent };
/// Three that are there already: the second where the first is, and the third in a project that is linked to that.
const THREE: &[It] = &[It::Starts(2, How::AsItIs, 1), It::Starts(3, How::AsItIs, 2)];
/// Two steps from there, and what came up on the way: so none of them is only thought to.
fn two_steps(first: StartedBy, begun: &[It], comes_up: &[&str]) {
    assert_eq!(each_order(first, begun, 2).into_keys().collect::<Vec<_>>(), comes_up);
}
#[test]
fn nobody_may_more_than_the_atlas_that_started_them() {
    two_steps(ATLAS, &[], &["a start", "a start that is refused", "as much as its starter", "goes on elsewhere", "its starter is forgotten", "less than its starter"]);
}
#[test]
fn nobody_may_more_than_the_agent_of_a_tab_that_started_them() {
    let all = ["a start", "a start that is refused", "as much as its starter", "can't go on there", "goes on elsewhere", "its starter is forgotten", "left behind", "less than its starter"];
    two_steps(TAB, &[], &all);
}
const OF_THREE: [&str; 7] = ["a start", "as much as its starter", "can't go on there", "goes on elsewhere", "its starter is forgotten", "left behind", "less than its starter"];
#[test]
fn nobody_of_three_may_more_whatever_happens_to_them() {
    two_steps(ATLAS, THREE, &OF_THREE);
}
#[test]
fn nobody_of_three_may_more_if_the_first_is_the_agent_of_a_tab() {
    two_steps(TAB, THREE, &OF_THREE);
}
/// Everything here is equally far from a visitor. So whoever it started can go on anywhere, or nowhere once a setting here lets
/// the visitor less far. (Each preset does that to the agent of a tab, and none to Atlas.)
#[test]
fn nobody_may_more_than_the_visitor_that_started_them() {
    let begun = [&[It::Chooses(Choice::Much)][..], THREE].concat();
    let of_a_tab = [&OF_THREE[..], &["may something else at home"]].concat();
    two_steps(visits(AgentRole::TabAgent, Level::Free), &begun, &of_a_tab);
    two_steps(visits(AgentRole::Atlas, Level::Free), &begun, &of_a_tab.into_iter().filter(|it| *it != "can't go on there").collect::<Vec<_>>());
}
#[test]
#[ignore = "some thousand worlds: minutes"]
fn nobody_may_more_after_four_steps() {
    each_order(ATLAS, &[], 4);
}
#[test]
#[ignore = "some thousand worlds: minutes"]
fn nor_from_a_visitor_after_four_steps() {
    each_order(visits(AgentRole::Atlas, Level::Free), &[], 4);
}
#[test]
#[ignore = "some thousand worlds: minutes"]
fn nor_from_the_agent_of_a_tab_after_four_steps() {
    each_order(TAB, &[], 4);
}
