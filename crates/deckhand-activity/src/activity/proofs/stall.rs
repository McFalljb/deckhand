//! **Whoever stands still is told of once, and nobody is who may be at work.** Agent 2 has started agent 1, which runs a command. Both are
//! judged minute by minute, beside a plain account of when each of them last did something, or couldn't be judged.
//!
//! | Judged | What |
//! |---|---|
//! | when it is told | for all of the time that is set nothing happened in it, and nobody has said it since something did |
//! | after twice that time, and two minutes | if nothing happened for so long, it was told |
//! | always | whoever looks sees that it stands still from when that is told until something is heard of it |
//! | always | no program is ended that isn't surely this agent's, nor one that is to stay or that is over; every other one is, once its agent's is over |

use std::collections::BTreeSet;

use deckhand_protocol::{
    command::{agents::Wait, desk::SettingSet},
    settings::Setting,
};

use super::*;
use crate::engine::io::{Lives, ProcessId};

/// The window that is set here, in minutes.
const WINDOW: u64 = 3;
const AGENT: u32 = 100;
const BUILD: u32 = 110;
const COMPILER: u32 = 111;
/// Somebody else's.
const FOREIGN: u32 = 300;

fn id(pid: u32) -> ProcessId {
    ProcessId { pid, started: u64::from(pid) }
}
fn process(pid: u32, parent: u32, group: u32) -> Lives {
    Lives { id: id(pid), parent, group, cpu: Some(Duration::from_millis(50)) }
}
fn begins_as(pid: u32, more: &Value) -> Value {
    let mut fact = json!({ "fact": "task_began" });
    fact.as_object_mut().unwrap().extend(build(pid, more).as_object().unwrap().clone());
    fact
}
fn build(pid: u32, more: &Value) -> Value {
    let mut task = json!({ "task": "build", "kind": "command", "title": "build", "pid": pid });
    task.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    task
}
/// Agent 1 with its program, for a result that agent 2 waits for, and what the system says of both.
fn a_child() -> Team {
    a_child_that_says(&[talks(ONE, Some(false)), now(true, &[])])
}
fn a_child_that_says(first: &[Value]) -> Team {
    let mut team = Team::new();
    team.starts(2, new(2));
    team.starts(1, child_of(2, 1, true));
    team.desk.there.0.borrow_mut().processes = vec![process(AGENT, 1, AGENT), process(BUILD, AGENT, BUILD), process(COMPILER, BUILD, BUILD), process(FOREIGN, 1, FOREIGN)];
    team.desk.does(|cx| launch::testing::runs_as(cx, 99, ChildKey::new(1).unwrap(), id(AGENT)));
    team.reports(1, first);
    team
}
impl Team {
    fn uses(&mut self, pid: u32, change: impl FnOnce(&mut Lives)) {
        change(self.desk.there.0.borrow_mut().processes.iter_mut().find(|it| it.id.pid == pid).unwrap());
    }
    /// So many minutes pass, and whoever is to look does it soon. (After 20 s it would be too late, and nobody could tell.)
    fn minutes(&mut self, minutes: u64) {
        for _ in 0..4 * minutes {
            self.waits(15_000);
            self.works_all();
        }
    }
    fn works_all(&mut self) {
        while let Some(job) = ["Look", "End("].into_iter().find(|job| self.desk.is_at_work(job)) {
            self.desk.works(job);
        }
    }
    fn looks(&self) -> usize {
        self.desk.there.0.borrow().trail.iter().filter(|it| *it == "start Look").count()
    }
    /// The numbers of all that said to agent `n` that something stands still.
    fn stalls(&self, n: u64) -> BTreeSet<u64> {
        let is_one = |news: &NewsItem| matches!(news, NewsItem::Stalled(_)) || matches!(news, NewsItem::Agent(it) if it.stalled.is_some());
        self.desk.model()[Activity].news_of(agent(n)).filter(|it| is_one(&it.news.news)).map(|it| it.news.seq.get()).collect()
    }
    /// What the bell says of it.
    fn bell(&self) -> Vec<String> {
        self.desk.model()[Activity].notices.iter().map(|(_, it)| it.title.told().to_string()).collect()
    }
    /// Whether whoever looks sees that agent 1 stands still, and its command.
    fn shown(&mut self) -> [bool; 2] {
        let row = self.row(1);
        [row.stalled.is_some(), row.tasks.unwrap().iter().any(|task| task.stalled.is_some())]
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Step {
    /// A compiler of the command's works a little.
    Computes,
    /// It is another one, which has used as much as the one before.
    IsAnother,
    Says,
    Prints,
    /// From now on, or not any more.
    CantTell,
    Hides,
    Waits,
    Asks,
    Parks,
    Turn,
    /// Another program does some work for it, somewhere else.
    Elsewhere,
    LinkGoes,
    Restarts,
}
use Step::*;
const STEPS: [Step; 13] = [Computes, IsAnother, Says, Prints, CantTell, Hides, Waits, Asks, Parks, Turn, Elsewhere, LinkGoes, Restarts];

struct Scene {
    team: Team,
    command_line: Someone,
    /// So many milliseconds the compiler has computed.
    used: u64,
    /// Of those that can be on or off, those that are on.
    on: BTreeSet<u8>,
    minute: u64,
    /// When the child, and its command, last did something; and when somebody last couldn't have told. That alone is nothing that happened,
    /// but it can take longer until anybody knows.
    since: [u64; 2],
    doubt: u64,
    /// What was told of them, and whether since then.
    told: [BTreeSet<u64>; 2],
    was_told: [bool; 2],
}
impl Scene {
    fn new() -> Self {
        let mut team = a_child();
        team.desk.asks(&mut team.window, SettingSet { setting: Setting::StallMinutes(WINDOW as u16) });
        assert_eq!(team.desk.answer(&mut team.window), Heard::Done);
        team.reports(1, &[begins_as(BUILD, &json!({}))]);
        team.works_all();
        let command_line = team.desk.program(testing::for_agent(1));
        Self { team, command_line, used: 50, on: BTreeSet::new(), minute: 0, since: [0; 2], doubt: 0, told: Default::default(), was_told: [false; 2] }
    }
    fn is_on(&self, step: Step) -> bool {
        self.on.contains(&(step as u8))
    }
    fn stirs(&mut self, which: [bool; 2]) {
        for (n, _) in which.into_iter().enumerate().filter(|(_, it)| *it) {
            (self.since[n], self.was_told[n]) = (self.minute, false);
        }
    }
    fn does(&mut self, step: Step) {
        let is_off = self.on.remove(&(step as u8));
        if !is_off && !matches!(step, Computes | IsAnother | Says | Prints | LinkGoes | Restarts) {
            self.on.insert(step as u8);
        }
        let quota = if is_off { json!({ "fact": "model", "model": "m2" }) } else { json!({ "fact": "quota_exhausted" }) };
        let elsewhere = json!({ "task": "cloud", "kind": "command", "title": "cloud", "elsewhere": true });
        match step {
            Computes => {
                self.used += 1;
                let used = Duration::from_millis(self.used);
                self.team.uses(COMPILER, |it| it.cpu = it.cpu.map(|_| used));
            }
            IsAnother => self.team.uses(COMPILER, |it| it.id.started += 1),
            Says => drop(self.team.reports(1, &[json!({ "fact": "context", "used": 1, "window": 2 })])),
            Prints => drop(self.team.reports(1, &[json!({ "fact": "task_output", "task": "build" })])),
            CantTell => self.team.desk.there.0.borrow_mut().cant_tell = !is_off,
            Hides => {
                let used = is_off.then_some(Duration::from_millis(self.used));
                self.team.uses(COMPILER, |it| it.cpu = used);
            }
            Waits if is_off => {
                self.team.desk.hangs_up(&self.command_line);
                self.command_line = self.team.desk.program(testing::for_agent(1));
            }
            Waits => _ = self.team.desk.asks(&mut self.command_line, Wait { any: None, timeout_ms: None, seen: None }),
            Asks => drop(self.team.reports(1, &[dialog(!is_off)])),
            Parks => drop(self.team.reports(1, &[json!({ "fact": "model", "model": "m1" }), quota])),
            Turn => {
                // (with either its harness asks nothing any more, and one that begins has an account again)
                self.on.remove(&(Asks as u8));
                if is_off {
                    self.on.remove(&(Parks as u8));
                }
                self.team.reports(1, &[if is_off { turn_begins() } else { turn_ends("finished") }]);
            }
            Elsewhere => drop(self.team.reports(1, &[if is_off { ends("cloud") } else { json!({ "fact": "tasks", "running": [build(BUILD, &json!({})), elsewhere] }) }])),
            LinkGoes | Restarts => {
                if step == Restarts {
                    self.team.restarts();
                    self.on.remove(&(Waits as u8));
                    self.command_line = self.team.desk.program(testing::for_agent(1));
                } else {
                    let link = self.team.links[&1].clone();
                    self.team.desk.leaves(&link);
                    self.team.desk.comes_back(self.team.links.get_mut(&1).unwrap());
                }
                let mut running = vec![build(BUILD, &json!({}))];
                running.extend(self.is_on(Elsewhere).then_some(elsewhere));
                let dialogs = if self.is_on(Asks) { vec![json!({ "dialog": "d", "question": "May it?", "waits_for": "permission" })] } else { vec![] };
                self.team.reports(1, &[json!({ "fact": "now", "turn": !self.is_on(Turn), "running": running, "dialogs": dialogs })]);
            }
        }
        match step {
            Computes | IsAnother => self.stirs([true; 2]),
            // (that nothing was heard meanwhile is no news of it: what was told isn't told again)
            LinkGoes | Restarts => self.since = [self.minute; 2],
            CantTell | Hides => self.doubt = self.minute,
            _ => {
                self.stirs([true, step == Prints]);
                assert_eq!(self.team.shown(), [false, self.team.shown()[1] && step != Prints], "it was just heard of");
            }
        }
        self.is_right();
    }
    fn minutes(&mut self, minutes: u64) {
        for _ in 0..minutes {
            self.minute += 1;
            self.team.minutes(1);
            self.is_right();
        }
    }
    fn is_right(&mut self) {
        // (a command that stands still ends it)
        if self.is_on(Waits) && self.team.desk.model()[Activity].waits.is_empty() {
            self.on.remove(&(Waits as u8));
            self.stirs([true, false]);
        }
        let nobody_knows = self.is_on(CantTell) || self.is_on(Hides);
        if nobody_knows {
            self.doubt = self.minute;
        }
        let is_held_up = [Waits, Asks, Parks, Turn, Elsewhere].into_iter().any(|it| self.is_on(it));
        for (n, cant) in [is_held_up, false].into_iter().enumerate() {
            let quiet = self.minute - self.since[n];
            let told = self.team.stalls(if n == 0 { 2 } else { 1 });
            let new: Vec<_> = told.difference(&self.told[n]).collect();
            if !new.is_empty() {
                assert_eq!((new.len(), self.was_told[n]), (1, false), "{n} is told again");
                assert!(!cant && !nobody_knows && quiet >= WINDOW, "{n} stands still after {quiet} minutes, they say");
                self.was_told[n] = true;
            }
            self.told[n].extend(told);
            if cant {
                self.since[n] = self.minute;
            }
            let (is_shown, quiet) = (self.team.shown()[n], self.minute - self.since[n].max(self.doubt));
            assert!(!self.was_told[n] || is_shown, "{n} stands still, and nobody sees it");
            assert!(is_shown || quiet <= 2 * WINDOW + 2, "{n} has stood still for {quiet} minutes, and nobody was told");
            assert!(!is_shown || !self.told[n].is_empty(), "{n} is seen to stand still, and nobody was told");
        }
    }
}

/// Each two things that can happen, whatever a third one is, close to each other and far.
#[test]
fn whoever_stands_still_is_told_of_once_in_every_order() {
    let told = after_each_three(|n, m, k| (n + m + k) % STEPS.len() == 0);
    assert!(told.into_iter().all(|told| told > 80), "{told:?}");
}
/// Each three. Some minutes.
#[test]
#[ignore = "the same for long: each three of what can happen, and not a thirteenth of them"]
fn whoever_stands_still_is_told_of_once_in_every_longer_order() {
    let told = after_each_three(|_, _, _| true);
    assert!(told.into_iter().all(|told| told > 1_000), "{told:?}");
}
fn after_each_three(is_one: impl Fn(usize, usize, usize) -> bool) -> [usize; 2] {
    let mut told = [0; 2];
    for (n, first) in STEPS.into_iter().enumerate() {
        for (k, second) in STEPS.into_iter().enumerate() {
            for (m, third) in STEPS.into_iter().enumerate().filter(|(m, _)| is_one(n, k, *m)) {
                let gaps = [[1, 4, 3], [5, 1, 8], [7, 2, 4]][(n + m) % 3];
                let mut scene = Scene::new();
                let went = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                    for (gap, step) in gaps.into_iter().zip([first, second, third]) {
                        scene.minutes(gap);
                        scene.does(step);
                    }
                    scene.minutes(2 * WINDOW + 3);
                }));
                assert!(went.is_ok(), "after {:?}", gaps.into_iter().zip([first, second, third]).collect::<Vec<_>>());
                (0..2).for_each(|n| told[n] += scene.told[n].len());
            }
        }
    }
    told
}
proptest! {
    #![proptest_config(ProptestConfig { cases: ProptestConfig::default().cases / 8, ..ProptestConfig::default() })]
    #[test]
    fn whoever_stands_still_is_told_of_once(steps in vec((0..11_u64, 0..STEPS.len()), 0..25)) {
        after(steps);
    }
}
proptest! {
    #![proptest_config(ProptestConfig::default())]
    #[test]
    #[ignore = "the same for long: as many as PROPTEST_CASES says"]
    fn whoever_stands_still_is_told_of_once_many_times(steps in vec((0..11_u64, 0..STEPS.len()), 0..25)) {
        after(steps);
    }
}
fn after(steps: Vec<(u64, usize)>) {
    let mut scene = Scene::new();
    for (gap, step) in steps {
        scene.minutes(gap);
        scene.does(STEPS[step]);
    }
}

/// Its owner, once, and the bell. Nobody looks as long as there is nothing to look at.
#[test]
fn only_the_owner_and_the_bell_hear_that_somebody_stands_still() {
    let mut team = a_child();
    team.starts(3, new(3));
    team.desk.does(|cx| may(cx, 3, Level::Free, None));
    team.reports(1, &[turn_ends("finished")]);
    let before = team.looks();
    team.minutes(120);
    assert_eq!(team.looks(), before, "nobody is at anything");
    team.reports(1, &[turn_begins(), begins_as(BUILD, &json!({}))]);
    team.minutes(40);
    // (whose process it is, twice for each time that is spanned, and every quarter of an hour whether they still do)
    assert!(team.looks() - before <= 6, "one look is for all: {}", team.looks() - before);
    assert_eq!([1, 2, 3].map(|n| team.stalls(n).len()), [1, 1, 0]);
    assert!(matches!(&team.bell()[..], [it] if it.contains("stands still")), "one entry is for both, of the same session: {:?}", team.bell());
}
/// It has no tab that says whose it is, and perhaps nobody knows its conversation yet. The bell says all the same that it is of an agent: by
/// that no other one hears of it (`toolset::shows`).
#[test]
fn the_bell_says_of_a_child_without_a_tab_that_it_is_an_agent() {
    for first in [&[talks(ONE, Some(false)), now(true, &[])][..], &[now(true, &[])]] {
        let mut team = a_child_that_says(first);
        team.minutes(20);
        assert_eq!(team.stalls(2).len(), 1);
        let bell: Vec<_> = team.desk.model()[Activity].notices.iter().map(|(_, it)| (it.tab, it.harness.as_ref().map(|harness| harness.as_str()))).collect();
        assert_eq!(bell, [(None, Some("pi"))]);
    }
}
/// Its command may take ten minutes. After that it stands still, if nothing happens.
#[test]
fn a_child_whose_command_may_take_so_long_doesnt_stand_still() {
    let mut team = a_child();
    team.desk.asks(&mut team.window, SettingSet { setting: Setting::StallMinutes(WINDOW as u16) });
    assert_eq!(team.desk.answer(&mut team.window), Heard::Done);
    team.reports(1, &[begins_as(BUILD, &json!({ "timeout_ms": 600_000 }))]);
    team.minutes(10 + WINDOW - 1);
    assert_eq!((team.stalls(2).len(), team.shown(), team.bell().len()), (0, [false; 2], 0));
    team.minutes(3);
    assert_eq!((team.stalls(2).len(), team.shown(), team.bell().len()), (1, [true; 2], 1));
}
/// The core's own clock says for how long nothing happened, whatever that of the machine says.
#[test]
fn a_clock_that_is_put_back_makes_no_time_shorter_than_none() {
    let mut team = a_child();
    team.minutes(2);
    team.desk.there.0.borrow_mut().wall -= 3_600_000;
    team.minutes(20);
    assert!(matches!(&team.bell()[..], [it] if it.ends_with("nothing for 15 minutes")), "{:?}", team.bell());
}
/// The system counts what one used that has ended as that of whoever has waited for it.
#[test]
fn a_shell_whose_compilers_all_come_and_go_between_two_looks_works() {
    let mut team = a_child();
    team.desk.there.0.borrow_mut().processes.retain(|it| it.id.pid != COMPILER);
    team.reports(1, &[begins_as(BUILD, &json!({}))]);
    for n in 0..6 {
        team.minutes(10);
        team.uses(BUILD, |it| it.cpu = Some(Duration::from_secs(n + 1)));
    }
    assert_eq!((team.stalls(1).len(), team.stalls(2).len(), team.bell().len()), (0, 0, 0));
    team.minutes(32);
    assert_eq!((team.stalls(1).len(), team.stalls(2).len()), (1, 1));
}
/// With the link gone and back it stands still as before. With a question for the user it doesn't, and whoever hears of that isn't told otherwise.
#[test]
fn a_permission_in_a_snapshot_is_not_a_stall() {
    let mut team = a_child();
    team.minutes(20);
    assert!(team.shown()[0]);
    let before = team.stalls(2);
    let link = team.links[&1].clone();
    team.desk.leaves(&link);
    team.desk.comes_back(team.links.get_mut(&1).unwrap());
    assert!(team.shown()[0], "nobody knows, so nothing has changed");
    team.reports(1, &[now(true, &[])]);
    assert_eq!((team.state(1).as_str(), team.shown()[0]), ("working", true), "it says the same");
    team.reports(1, &[json!({ "fact": "now", "turn": true, "running": [], "dialogs": [{ "dialog": "d", "question": "May it?", "waits_for": "permission" }] })]);
    assert_eq!((team.state(1).as_str(), team.shown()[0]), ("needs_user permission", false));
    assert_eq!(team.stalls(2), before);
}

/// What a program that is over leaves running, in every order of what can come before that and after.
#[test]
fn what_a_killed_program_leaves_running_is_ended_and_nothing_else() {
    let (states, tried) = a_killed_program_leaves(4);
    assert!(states > 20 && tried > 40, "{states} {tried}");
}
#[test]
#[ignore = "the same for long: orders of six steps, and not of four"]
fn what_a_killed_program_leaves_running_is_ended_in_every_longer_order() {
    let (states, tried) = a_killed_program_leaves(6);
    assert!(states > 40 && tried > 90, "{states} {tried}");
}
fn a_killed_program_leaves(most: usize) -> (usize, usize) {
    #[derive(Debug, Clone, Copy, PartialEq)]
    enum Left {
        Named,
        NamesSomebodyElse,
        IsToStay,
        SomebodyLooks,
        ItEnded,
        AnotherConversation,
        IsKilled,
        Restarts,
    }
    use Left::*;
    let all = [Named, NamesSomebodyElse, IsToStay, SomebodyLooks, ItEnded, AnotherConversation, IsKilled, Restarts];
    let goes = |steps: &[Left]| {
        let mut team = a_child();
        // (its name, and what is known of it: it was named so, and somebody has looked)
        let (mut named, mut known, mut over, mut was_known) = (None, None, false, false);
        for step in steps {
            match step {
                Named | NamesSomebodyElse | IsToStay if named.is_none() && !over => {
                    let (pid, kind) = match step {
                        Named => (BUILD, "command"),
                        IsToStay => (BUILD, "detached"),
                        _ => (FOREIGN, "command"),
                    };
                    team.reports(1, &[begins_as(pid, &json!({ "kind": kind }))]);
                    named = Some(*step);
                }
                SomebodyLooks if team.desk.is_at_work("Look") => {
                    team.desk.works("Look");
                    known = known.or(named.filter(|_| !over));
                }
                ItEnded if named.is_some() && !over => {
                    team.reports(1, &[ends("build")]);
                    (named, known) = (None, None);
                }
                AnotherConversation if !over && known.is_some() && named.is_some() => {
                    team.reports(1, &[talks(OTHER, Some(false)), turn_begins()]);
                    named = None;
                }
                IsKilled if !over => {
                    let world = team.desk.there.clone();
                    world.0.borrow_mut().processes.retain(|it| it.id.pid != AGENT);
                    team.uses(BUILD, |it| it.parent = 1);
                    team.is_over(1, launch::Owner::Tab(TabId::here(99_u64)), Some(Exit::Signal(9)));
                    (over, was_known) = (true, known == Some(Named));
                }
                Restarts => {
                    team.restarts();
                    if !over {
                        // (what was only said is said again)
                        let running = match named {
                            None => vec![],
                            Some(it) => vec![build(if it == NamesSomebodyElse { FOREIGN } else { BUILD }, &json!({ "kind": if it == IsToStay { "detached" } else { "command" } }))],
                        };
                        team.reports(1, &[json!({ "fact": "now", "turn": true, "running": running, "dialogs": [] })]);
                    }
                }
                _ => return None,
            }
        }
        let state = format!("{named:?} {known:?} {over} {was_known} {} {}", team.desk.is_at_work("Look"), team.desk.is_at_work("End("));
        Some((format!("{state} {}", team.desk.there.0.borrow().processes.len()), (team, over && was_known)))
    };
    let ends = |(mut team, is_ended): (Team, bool)| {
        team.minutes(2);
        let left: Vec<_> = team.desk.there.0.borrow().processes.iter().map(|it| it.id.pid).filter(|pid| [BUILD, FOREIGN].contains(pid)).collect();
        assert_eq!(left, if is_ended { vec![FOREIGN] } else { vec![BUILD, FOREIGN] });
    };
    every_way(&all, most, goes, ends)
}
/// What asks the system can hang, and it keeps its worker's place until it is back.
#[test]
fn a_look_that_hangs_takes_no_place_from_whoever_ends_a_program() {
    let mut team = a_child();
    team.reports(1, &[begins_as(BUILD, &json!({}))]);
    team.waits(1);
    team.works_all();
    team.waits(60_000);
    let looks = team.looks();
    assert!(team.desk.is_at_work("Look"));
    team.waits(20 * 60_000);
    assert_eq!(team.looks(), looks, "one more, and the last isn't back yet");
    team.ends(1, Some(Exit::Signal(9)));
    team.waits(1);
    assert!(team.desk.is_at_work("End("), "what it left running is ended");

    // Once it is back, the next one comes.
    team.starts(3, child_of(2, 3, true));
    team.desk.does(|cx| launch::testing::runs_as(cx, 98, ChildKey::new(3).unwrap(), id(FOREIGN)));
    team.reports(3, &[now(true, &[])]);
    team.waits(2 * 60_000);
    assert_eq!(team.looks(), looks);
    team.desk.works("Look");
    team.waits(30_000);
    assert_eq!(team.looks(), looks + 1);
}

/// In one report a command begins and ends, and another one begins that is called the same.
#[test]
fn a_name_used_again_in_one_report_has_the_new_program() {
    for last in [json!(COMPILER), Value::Null] {
        let mut team = a_child();
        team.uses(COMPILER, |it| (it.parent, it.group) = (AGENT, COMPILER));
        team.reports(1, &[begins_as(BUILD, &json!({})), ends("build"), begins_as(COMPILER, &json!({ "pid": last }))]);
        team.minutes(2);
        team.ends(1, Some(Exit::Signal(9)));
        team.minutes(2);
        let left: Vec<_> = team.desk.there.0.borrow().processes.iter().map(|it| it.id.pid).filter(|pid| *pid != AGENT).collect();
        assert_eq!(left, if last.is_null() { vec![BUILD, COMPILER, FOREIGN] } else { vec![BUILD, FOREIGN] }, "{last}");
    }
}
/// With the machine started anew every number can be somebody else's, also one that began at the same time after that.
#[test]
fn no_process_of_another_start_of_the_machine_is_ended() {
    for ends in [Ends::Killed, Ends::PowerCut] {
        let mut team = a_child();
        team.reports(1, &[begins_as(BUILD, &json!({}))]);
        team.minutes(1);
        {
            let mut world = team.desk.there.0.borrow_mut();
            world.on_drive = world.store.clone();
        }
        team.desk.restart(ends);
        assert_eq!(team.desk.model()[Activity].programs.iter().count(), 1);
        team.is_over(1, launch::Owner::Tab(TabId::here(99_u64)), None);
        team.minutes(2);
        assert_eq!(team.desk.there.0.borrow().processes.iter().any(|it| it.id == id(BUILD)), ends == Ends::PowerCut, "{ends:?}");
    }
}
/// The list of a look can be older than a program that is named meanwhile. Then the next one says whose that is.
#[test]
fn a_look_that_began_before_knows_nothing_of_it() {
    let mut team = a_child();
    team.reports(1, &[json!({ "fact": "task_began", "task": "first", "kind": "command", "title": "first", "pid": COMPILER })]);
    team.waits(1);
    assert!(team.desk.is_at_work("Look"));
    let command = team.desk.there.0.borrow_mut().processes.remove(1);
    team.reports(1, &[begins_as(BUILD, &json!({}))]);
    team.desk.works("Look");
    team.desk.there.0.borrow_mut().processes.push(command);
    team.minutes(1);
    team.is_over(1, launch::Owner::Tab(TabId::here(99_u64)), Some(Exit::Signal(9)));
    team.minutes(1);
    assert!(team.desk.there.0.borrow().processes.iter().all(|it| it.id != id(BUILD)), "it was this agent's");
}
