//! A starts B, and B starts C. Meanwhile the user changes what they chose, one of them goes on in another project, is forgotten or
//! left behind, a link is taken away, and a choice can't be read any more: everything that can happen, in every order, each core beginning where the
//! last one ended. A can be from another machine, which gives it less there, or nothing, and more again.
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
    error::ErrorCode,
    policy::{Act, AgentRights, Bounds, Capability, Control, Decision, Level, Policies, PolicyAct, PolicyCapability, PolicyChange, PolicyControl, PolicyPreset, PolicyReach, Reach},
    which::{Place, Yes},
};

use super::{
    super::{forgotten, rights_of, stands, visits},
    *,
};

const ALL: [u64; 3] = [1, 2, 3];
/// Where somebody from another machine is: in no project, and equally far from all.
const NOWHERE: u64 = 9;
/// 1 and 2 are linked, and 2 and 3 are, until the user takes that away. So 3 isn't linked to 1.
fn apart(store: &Store, one: u64, other: u64) -> Reach {
    match one.abs_diff(other) {
        0 => Reach::SameProject,
        1 if !store.contains_key(&unlinked()) => Reach::LinkedProjects,
        _ => Reach::AllLocal,
    }
}
/// (No row of the core's: every core is told anew what is linked.)
fn unlinked() -> (String, String) {
    ("unlinked".into(), String::new())
}
fn room(store: &Store) -> Room {
    let mut room = Room::new(&changes(store));
    room.near([(1, 2, apart(store, 1, 2)), (2, 3, apart(store, 2, 3))]);
    room
}

// ---- what can happen
#[derive(Debug, Clone, Copy, PartialEq)]
enum It {
    /// The one before it starts it, in this project.
    Starts(u64, How, u64),
    /// The user has it go on in this project.
    GoesOn(u64, u64),
    /// The first one's own machine gives it this preset there now, or doesn't let it out any more (`None`).
    AtHome(Option<Level>),
    Forgotten(u64),
    /// The user links the projects, or takes both links away.
    Links(bool),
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
    let others = [It::GoesOn(1, 2), It::GoesOn(2, 3), It::GoesOn(3, 1), It::Forgotten(1), It::Forgotten(2), It::Links(false), It::Links(true), It::CantBeRead];
    let at_home = [Some(Level::Strict), Some(Level::Free), None].map(It::AtHome);
    starts.map(|(n, how, at)| It::Starts(n, how, at)).into_iter().chain(chooses.map(It::Chooses)).chain(others).chain(at_home).collect()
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
fn id(store: &Store, n: u64) -> AgentId {
    if n == 1 && store.contains_key(&key(&visitor())) { visitor() } else { agent(n) }
}
fn key(agent: &AgentId) -> (String, String) {
    ("agent_origins".into(), serde_json::json!(agent).to_string())
}
/// What somebody has on another machine with this preset, if that lets them out, and what else if it doesn't.
fn at_home(role: AgentRole, level: Option<Level>) -> AgentRights {
    let mut home = Policy::preset(level.unwrap_or(Level::Free));
    home.roles.get_mut(&role).unwrap().reach = if level.is_some() { Reach::PairedMachines } else { Reach::AllLocal };
    Policies::new(home).rights(None, role, Confinement::None, true).unwrap()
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
fn left(room: &Room, before: &Store) -> Store {
    let unlinked = before.get_key_value(&unlinked()).map(|(key, row)| (key.clone(), row.clone()));
    room.desk.there.0.borrow().store.iter().filter(|((table, _), _)| ["policy", "agent_origins"].contains(&&**table)).map(|(key, row)| (key.clone(), row.clone())).chain(unlinked).collect()
}

/// What is there after it. `None`: it can't happen now, or the core refused it.
fn after(store: &Store, it: It, met: &mut BTreeMap<&'static str, usize>) -> Option<Store> {
    let room = || room(store);
    // As in a command: refused, nothing of it stays. (What is left of that room isn't looked at.)
    let mut begins = |n: u64, origin: Origin, [well, badly]: [&'static str; 2]| {
        let (mut room, mut result) = (room(), None);
        room.desk.does(|cx| result = Some(super::begins(cx, id(store, n), origin)));
        let has_begun = result.expect("it was tried").is_ok();
        *met.entry(if has_begun { well } else { badly }).or_default() += 1;
        has_begun.then(|| left(&room, store))
    };
    match it {
        It::Starts(n, how, at) => {
            let from = lives(store, n - 1).filter(|_| origin(store, n).is_none())?;
            let place = if how != How::Beside && from == at { Reach::OwnSession } else { apart(store, from, at) };
            let some = BTreeMap::from([(Capability::Files, Decision::Ask), (Capability::Workspace, Decision::Allow)]);
            let less = Bounds { level: Level::Balanced, control: Control::OwnWork, capabilities: some, ..Bounds::none() };
            let asked = (how == How::WithLess).then(|| Box::new(less));
            let by = StartedBy::Agent { agent: id(store, n - 1), place, beside: how == How::Beside, for_job: how == How::ForAJob, asked };
            let confinement = if how == How::WithLess { Confinement::Sandboxed } else { Confinement::None };
            begins(n, Origin::new(by, Some(project(at)), confinement, true), ["a start", "a start that is refused"])
        }
        It::GoesOn(n, at) => {
            lives(store, n).filter(|there| ![at, NOWHERE].contains(there))?;
            let by = StartedBy::User { role: AgentRole::Atlas, asked: None };
            begins(n, Origin::new(by, Some(project(at)), Confinement::None, true), ["goes on elsewhere", "can't go on there"])
        }
        It::AtHome(level) => {
            lives(store, 1).filter(|there| *there == NOWHERE)?;
            let StartedBy::Elsewhere(AtHome { rights: Some(had) }) = serde_json::from_value::<Origin>(origin(store, 1)?).unwrap().by else { return None };
            let mut room = room();
            room.desk.does(|cx| visits(cx, &visitor(), at_home(had.role, level)));
            // It counts at once, for all of them.
            for n in ALL {
                let most = rights_of(room.desk.model(), &id(store, n)).map(AgentRights::level);
                assert!(most <= level, "{n} has {most:?} while the visitor has {level:?} at home");
            }
            *met.entry(if level.is_some() { "may something else at home" } else { "isn't let out any more" }).or_default() += 1;
            Some(left(&room, store))
        }
        It::Forgotten(n) => {
            lives(store, n)?;
            let mut room = room();
            room.desk.does(|cx| forgotten(cx, &id(store, n)));
            Some(left(&room, store))
        }
        It::Links(are_linked) => {
            let mut store = store.clone();
            if are_linked {
                drop(store.remove(&unlinked()))
            } else {
                drop(store.insert(unlinked(), String::new()))
            }
            Some(store)
        }
        It::Chooses(choice) => {
            let mut room = room();
            choice.sets().into_iter().for_each(|set| room.sets(set));
            Some(left(&room, store))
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
            matches!(row.about, About::Thing | About::Shared | About::NewNote | About::NewAgent | About::JobText | About::Agent) && seen.insert((capability, row.act, row.about))
        };
        let is = |about| match about {
            About::Thing => Is::Thing { started: false, taken_over: false },
            About::Shared => Is::Shared,
            About::NewNote => Is::NewNote { pinned: true },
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
        End::Asked | End::Proposed => 1,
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
    let (mut with_all, mut room) = (were_forgotten.then(|| room(&back)), room(store));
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
                let from = |all: &[u8], home| all[nth * Reach::ALL.len() + place.map_or(Reach::PairedMachines, |place| apart(store, home, place)) as usize];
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

/// All that can happen in so many steps after `begun`, each world once. `first`: who the first of them is. `every`: after the first
/// step it is only one in so many of all, others after each.
fn each_order(first: (AgentId, AgentRole), begun: &[It], steps: usize, every: usize) -> BTreeMap<&'static str, usize> {
    let mut room = Room::new(&[]);
    let (one, role) = first;
    room.desk.does(|cx| {
        let (by, place) = if one == visitor() { (StartedBy::Elsewhere(AtHome::default()), None) } else { (StartedBy::User { role, asked: None }, Some(project(1))) };
        begins(cx, one, Origin::new(by, place, Confinement::None, true)).unwrap();
        visits(cx, &visitor(), at_home(role, Some(Level::Free)));
    });
    let (tries, mut answers, mut met) = (Tries::new(), Answers::default(), BTreeMap::new());
    let first = begun.iter().fold(left(&room, &Store::new()), |store, it| after(&store, *it, &mut met).expect("they start"));
    let mut seen = BTreeSet::from([first.clone()]);
    let mut next = VecDeque::from([(first, begun.to_vec())]);
    let mut turn = 0;
    while let Some((store, story)) = next.pop_front() {
        judge(&store, &tries, &mut answers, &mut met, &story);
        if story.len() == begun.len() + steps {
            continue;
        }
        for it in events() {
            turn += 1;
            if story.len() > begun.len() && turn % every != 0 {
                continue;
            }
            if let Some(then) = after(&store, it, &mut met).filter(|then| seen.insert(then.clone())) {
                next.push_back((then, [&story[..], &[it]].concat()));
            }
        }
    }
    println!("{role:?} {one}, {begun:?} and {steps} steps: {} worlds, {} ways to stand, {} tries for each, {met:?}", seen.len(), answers.of.len(), tries.0.len() * Reach::ALL.len());
    met
}

const ATLAS: AgentRole = AgentRole::Atlas;
const TAB: AgentRole = AgentRole::TabAgent;
/// Three that are there already: the second where the first is, and the third in a project that is linked to that.
const THREE: &[It] = &[It::Starts(2, How::AsItIs, 1), It::Starts(3, How::AsItIs, 2)];
/// One step from there, and a part of all that can be a second one. Half of what can come up has to, and nothing else may.
/// (`every` is a prime, so that each event is a second one.)
fn some_of_two_steps(first: (AgentId, AgentRole), begun: &[It], every: usize, comes_up: &[&str]) {
    let came: Vec<_> = each_order(first, begun, 2, every).into_keys().collect();
    assert!(came.iter().all(|it| comes_up.contains(it)) && came.len() * 2 >= comes_up.len(), "{came:?} of {comes_up:?}");
}
/// All of them, and all that can come up does: so none of it is only thought to.
fn two_steps(first: (AgentId, AgentRole), begun: &[It], comes_up: &[&str]) {
    assert_eq!(each_order(first, begun, 2, 1).into_keys().collect::<Vec<_>>(), comes_up);
}
#[test]
fn nobody_may_more_than_the_atlas_that_started_them() {
    some_of_two_steps((agent(1), ATLAS), &[], 5, &OF_ATLAS);
}
#[test]
fn nobody_may_more_than_the_agent_of_a_tab_that_started_them() {
    some_of_two_steps((agent(1), TAB), &[], 5, &OF_A_TAB);
}
const OF_ATLAS: [&str; 6] = ["a start", "a start that is refused", "as much as its starter", "goes on elsewhere", "its starter is forgotten", "less than its starter"];
const OF_A_TAB: [&str; 8] =
    ["a start", "a start that is refused", "as much as its starter", "can't go on there", "goes on elsewhere", "its starter is forgotten", "left behind", "less than its starter"];
const OF_THREE: [&str; 7] = ["a start", "as much as its starter", "can't go on there", "goes on elsewhere", "its starter is forgotten", "left behind", "less than its starter"];
#[test]
fn nobody_of_three_may_more_whatever_happens_to_them() {
    some_of_two_steps((agent(1), ATLAS), THREE, 23, &OF_THREE);
}
#[test]
fn nobody_of_three_may_more_if_the_first_is_the_agent_of_a_tab() {
    some_of_two_steps((agent(1), TAB), THREE, 23, &OF_THREE);
}
/// Everything here is equally far from a visitor. So whoever it started can go on anywhere, or nowhere once its own machine or a
/// setting here lets the visitor less far. (Each preset here does that to the agent of a tab, and none to Atlas.)
#[test]
fn nobody_may_more_than_the_visitor_that_started_them() {
    let begun = [&[It::Chooses(Choice::Much)][..], THREE].concat();
    let comes_up = [&OF_THREE[..4], &["isn't let out any more"], &OF_THREE[4..], &["may something else at home"]].concat();
    some_of_two_steps((visitor(), TAB), &begun, 23, &comes_up);
    some_of_two_steps((visitor(), ATLAS), &begun, 23, &comes_up);
}
/// Whatever a visitor holds back from one that it starts here, that one and whoever it starts lack, too: each kind of limit by itself,
/// with nothing else in their way, and with no setting that would help.
#[test]
fn what_a_visitor_holds_back_its_child_and_its_childs_child_lack() {
    let commands = commands::one_of_each();
    let thing = Is::Thing { started: false, taken_over: false };
    let other = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
    type Limit = (CommandName, Target, fn(&mut Bounds));
    // (of each of these nothing else than the one limit is needed)
    let limits: [Limit; 4] = [
        (CommandName::ChangesOpen, Target::new(Reach::OwnSession, thing), |to| {
            to.capabilities.insert(Capability::Git, Decision::Deny);
        }),
        (CommandName::SkillWrite, Target::new(Reach::OwnSession, Is::LibraryItem { granted: false }), |to| {
            to.acts.insert(Act::WriteSkill, Decision::Deny);
        }),
        (CommandName::FileList, Target::new(Reach::OwnSession, thing), |to| to.control = Control::OwnWork),
        (CommandName::AgentStatus, Target::new(Reach::AllLocal, other), |to| to.reach = Reach::SameProject),
    ];
    for (held_back, of) in (0..limits.len()).flat_map(|n| [2, 3].map(|of| (n, of))) {
        let mut room = Room::new(&[chosen(None, &Bounds::none())]);
        let mut less = Bounds::none();
        limits[held_back].2(&mut less);
        room.desk.does(|cx| {
            begins(cx, visitor(), Origin::new(StartedBy::Elsewhere(AtHome::default()), None, Confinement::None, true)).unwrap();
            visits(cx, &visitor(), at_home(ATLAS, Some(Level::Free)));
            for (n, starter, place) in [(2, visitor(), Reach::AllLocal), (3, agent(2), Reach::OwnSession)] {
                let by = StartedBy::Agent { agent: starter, place, beside: false, for_job: false, asked: (n == of).then(|| Box::new(less.clone())) };
                begins(cx, agent(n), Origin::new(by, Some(project(1)), Confinement::None, true)).unwrap();
            }
        });
        for n in [2, 3] {
            let who = room.agent(n, TAB);
            for (nth, (name, about, _)) in limits.iter().enumerate() {
                let lacks = nth == held_back && n >= of;
                match room.sends(who, &commands[name], *about) {
                    End::Refused(why) if lacks => assert_eq!((why.code(), why.lift()), (ErrorCode::GivenLess, None), "{n}: {name}"),
                    end => assert_eq!((end, lacks), (End::Done, false), "{n}, {held_back} held back from {of}: {name}"),
                }
            }
        }
    }
}
#[test]
#[ignore = "the same for long: all that two steps can be"]
fn nobody_may_more_after_any_two_steps() {
    two_steps((agent(1), ATLAS), &[], &OF_ATLAS);
    two_steps((agent(1), TAB), &[], &OF_A_TAB);
    two_steps((agent(1), ATLAS), THREE, &OF_THREE);
    two_steps((agent(1), TAB), THREE, &OF_THREE);
    let begun = [&[It::Chooses(Choice::Much)][..], THREE].concat();
    let comes_up = [&OF_THREE[..4], &["isn't let out any more"], &OF_THREE[4..], &["may something else at home"]].concat();
    two_steps((visitor(), TAB), &begun, &comes_up);
    two_steps((visitor(), ATLAS), &begun, &comes_up);
}
#[test]
#[ignore = "the same for long: some thousand worlds, minutes"]
fn nobody_may_more_after_four_steps() {
    each_order((agent(1), ATLAS), &[], 4, 1);
}
#[test]
#[ignore = "the same for long: some thousand worlds, minutes"]
fn nor_from_a_visitor_after_four_steps() {
    each_order((visitor(), ATLAS), &[], 4, 1);
}
#[test]
#[ignore = "the same for long: some thousand worlds, minutes"]
fn nor_from_the_agent_of_a_tab_after_four_steps() {
    each_order((agent(1), TAB), &[], 4, 1);
}
