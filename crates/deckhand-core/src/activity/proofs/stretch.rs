//! Which stretch of an agent's life a word belongs to: which run of its program, and which conversation in it.

use super::*;

fn hooks(n: u64) -> New {
    New { reporter: Reporter::Hooks, ..new(n) }
}
fn result(team: &mut Team, n: u64) -> Option<String> {
    let link = team.links.get_mut(&n).unwrap();
    team.desk.asks(link, AgentStatus { agent: AgentRef::Agent(agent(n)), tail: None });
    team.desk.reply::<AgentStatus>(link).result.map(|text| text.into_string())
}
/// What has not ended.
fn running(team: &mut Team, n: u64) -> Vec<String> {
    team.row(n).tasks.unwrap().into_iter().filter(|task| task.ended.is_none()).map(|task| task.title.into_string()).collect()
}

#[test]
fn a_clear_leaves_nothing_of_the_conversation_before() {
    let mut team = Team::new();
    team.starts(1, hooks(1));
    team.waits(1_000);
    team.hook(1, 100, &[talks(ONE, Some(false)), turn_begins(), begins("server")]);
    team.hook(1, 200, &[gives("42")]);
    team.hook(1, 300, &[talks(ONE, Some(false))]);
    assert_eq!((team.state(1), result(&mut team, 1), running(&mut team, 1)), ("idle".into(), None, vec![]), "the same id, and another conversation");
    team.hook(1, 250, &[talks(ONE, None), turn_begins(), json!({ "fact": "model", "model": "old" })]);
    assert_eq!((team.state(1), team.row(1).model), ("idle".into(), None), "nothing of what an older hook says counts");
    team.restarts();
    team.hook(1, 260, &[talks(ONE, None), turn_begins()]);
    team.hook(1, 400, &[talks(ONE, None)]);
    assert_eq!((team.state(1), result(&mut team, 1), running(&mut team, 1)), ("idle".into(), None, vec![]));
}

#[test]
fn a_start_that_is_said_twice_is_one_start() {
    for restarts in [false, true] {
        let mut team = Team::new();
        team.starts(1, hooks(1));
        team.waits(1_000);
        team.hook(1, 100, &[talks(ONE, Some(false))]);
        team.starts(2, child_of(1, 2, true));
        if restarts {
            team.restarts();
        }
        team.hook(1, 100, &[talks(ONE, Some(false))]);
        assert_eq!(team.row(2).parent, Some(agent(1)), "{restarts}");
    }
}

/// (What it would be told is for the one that runs now.)
#[test]
fn the_previous_start_that_arrives_second_gets_no_context() {
    use crate::engine::Handle;
    let mut team = Team::new();
    team.starts(1, hooks(1));
    team.desk.does(|cx| {
        drop(StandingApprovalAdd { project: ProjectId::here(1_u64), text: Line::new("The current project's instructions.").unwrap(), which: OrAll::ALL }.run(cx).unwrap());
    });
    team.waits(1_000);
    team.says(1, Some(300), &[talks(OTHER, Some(false))]);
    let current = team.desk.reply::<AgentReport>(team.links.get_mut(&1).unwrap());
    assert!(current.context.is_some());
    team.says(1, Some(100), &[talks(ONE, Some(false))]);
    let old = team.desk.reply::<AgentReport>(team.links.get_mut(&1).unwrap());
    assert_eq!(old.context, None);
    assert_eq!(team.row(1).conversation, Some(OTHER.parse().unwrap()));
}

#[test]
fn what_an_earlier_run_gave_isnt_the_next_ones() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[])]);
    team.starts(2, child_of(1, 2, true));
    team.reports(2, &[now(true, &[])]);
    team.is_over(2, launch::Owner::Agent(agent(2)), Some(Exit::Code(1)));
    team.waits(1_000);
    team.goes_on(2);
    team.begins(2, 12);
    team.reads(2, 2, &[gives("42")]);
    assert_eq!(team.told(1), ["no 2 exited failed program_failed"], "the first run is settled before the next one begins");
    team.is_over(12, launch::Owner::Agent(agent(2)), Some(Exit::Code(1)));
    team.waits(10_000);
    assert_eq!((team.told(1), team.state(2)), (vec!["no 2 exited failed program_failed".into()], "exited failed program_failed".into()));
}

#[test]
fn only_the_link_that_said_now_last_speaks() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(true, &[])]);
    let old = team.links[&1].clone();
    let caller = Caller::Agent { agent: agent(1), role: AgentRole::TabAgent };
    let other = team.desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: Good::Anywhere });
    team.links.insert(1, other);
    assert_eq!(team.tries(1, None, &[turn_begins()]), Heard::Refused(ErrorCode::NotNow), "it hasn't said how everything is");
    team.reports(1, &[now(true, &[])]);
    let newer = team.links.insert(1, old.clone()).unwrap();
    assert_eq!(team.tries(1, None, &[turn_ends("finished")]), Heard::Refused(ErrorCode::NotNow), "another one has since");
    team.desk.hangs_up(&old);
    assert_eq!(team.state(1), "working");
    team.links.insert(1, newer);
    team.reports(1, &[turn_ends("finished")]);
    assert_eq!(team.state(1), "idle finished");
}

/// It can still be there for a moment, with a token that is good. It isn't the agent any more.
#[test]
fn a_program_whose_place_another_took_says_nothing() {
    for reporter in [Reporter::Link, Reporter::Hooks] {
        let mut team = Team::new();
        let one = probe::AGENT;
        team.is_made(one, one, Level::Free, New { reporter, ..new(one) });
        has_a_program(&mut team);
        let old = itself(&mut team);
        has_a_program(&mut team);
        let newer = itself(&mut team);
        team.links.insert(one, newer);
        team.reports(one, &[now(true, &[])]);
        let newer = team.links.insert(one, old).unwrap();
        assert_eq!(team.tries(one, None, &[now(false, &[]), gives("42")]), Heard::Refused(ErrorCode::NotFound), "{reporter:?}");
        team.links.insert(one, newer);
        team.reports(one, &[json!({ "fact": "context", "used": 1, "window": 2 })]);
        assert_eq!((team.state(one), result(&mut team, one)), ("working".into(), None), "{reporter:?}");
    }
}

/// While what it printed is still being read, nobody hears that it failed: not in a view, nor in an event.
#[test]
fn nobody_hears_that_it_failed_before_it_is_done() {
    for restarts in [false, true] {
        let mut team = Team::new();
        let mut window = team.listens();
        team.starts(1, new(1));
        team.reports(1, &[now(false, &[])]);
        team.starts(2, child_of(1, 2, true));
        team.reports(2, &[now(true, &[])]);
        team.is_over(2, launch::Owner::Agent(agent(2)), Some(Exit::Code(1)));
        if restarts {
            team.restarts();
            team.desk.comes_back(&mut window);
        }
        team.waits(4_000);
        assert!(!team.state(2).starts_with("exited"), "{}", team.state(2));
        team.reads(2, 2, &[gives("42")]);
        assert_eq!(team.state(2), "exited done");
        let ends: Vec<_> = team.events(&mut window).into_iter().filter(|event| event.contains("to exited")).collect();
        assert!(ends.is_empty() || ends.len() == 1 && ends[0].ends_with("to exited done"), "{ends:?}");
    }
}

/// Fact by fact, an end that overtakes its beginning tells whoever started it the same.
#[test]
fn whoever_started_it_hears_of_a_turn_whose_end_came_first() {
    for order in [[100, 200], [200, 100]] {
        let mut team = Team::new();
        team.starts(1, new(1));
        team.starts(2, New { reporter: Reporter::Hooks, ..child_of(1, 2, false) });
        team.waits(1_000);
        for at in order {
            team.hook(2, at, &[if at == 100 { turn_begins() } else { turn_ends("finished") }]);
        }
        team.hook(2, 100, &[turn_begins()]);
        team.hook(2, 300, &[json!({ "fact": "context", "used": 1, "window": 2 })]);
        assert_eq!((team.state(2), team.told(1)), ("idle finished".into(), vec!["no 2 idle finished".into()]), "{order:?}");
    }
}

#[test]
fn what_is_said_together_stays_together() {
    let mut team = Team::new();
    team.starts(1, hooks(1));
    team.waits(1_000);
    let says = |model: &str, thinking: &str, used: u32| [json!({ "fact": "model", "model": model, "thinking": thinking }), json!({ "fact": "context", "used": used, "window": 100 })];
    team.hook(1, 200, &says("new", "high", 20));
    team.hook(1, 100, &says("old", "low", 10));
    let row = team.row(1);
    assert_eq!((row.model.unwrap().as_str(), row.thinking.unwrap().as_str(), row.context.unwrap().used.get()), ("new", "high", 20));
}

/// It has as many as it can have, and starts an agent besides.
#[test]
fn a_child_holds_it_up_however_much_else_runs() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[])]);
    let many: Vec<_> = (0..deckhand_protocol::activity::RUNNING_MAX).map(|n| begins(&format!("t{n}"))).collect();
    team.reports(1, &many);
    team.starts(2, child_of(1, 2, true));
    team.reports(1, &[json!({ "fact": "tasks", "running": [] })]);
    assert_eq!(team.state(1), "waiting_on_background");
}

#[test]
fn a_warning_from_before_its_start_stays() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.is_made(2, 1, Level::Free, child_of(1, 2, true));
    team.desk.does(|cx| warned(cx, agent(2), Line::new("There is no lint here.").unwrap()));
    team.begins(2, 2);
    team.reports(2, &[now(true, &[]), gives("42")]);
    team.ends(2, Some(Exit::Code(0)));
    let ActivityState::Exited(it) = team.row(2).activity else { panic!() };
    assert_eq!(serde_json::to_value(it.outcome).unwrap()["warnings"], json!(["There is no lint here."]));
}

// ---- those it started

#[test]
fn whoever_goes_on_stays_whose_it_was() {
    let mut team = Team::new();
    for n in [1, 3] {
        team.starts(n, new(n));
        team.reports(n, &[now(false, &[])]);
    }
    team.starts(2, child_of(1, 2, true));
    team.ends(2, Some(Exit::Code(0)));
    team.told(1);
    // (whoever has it go on, nobody can say that it is theirs)
    team.goes_on(2);
    team.begins(2, 12);
    team.reports(2, &[now(true, &[]), gives("42")]);
    team.ends(12, Some(Exit::Code(0)));
    assert_eq!((team.told(1), team.told(3)), (vec!["no 2 exited done: 42".to_string()], vec![]));
}

/// Those that ended last are kept, whatever their ids; and one that nobody can speak of any more goes at once.
#[test]
fn the_first_that_ended_goes_first() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[]), talks(ONE, Some(false))]);
    let max = crate::limits::ENDED_AGENTS_KEPT_MAX as u64;
    let all = 2..=max + 2;
    for n in all.clone() {
        team.starts(n, child_of(1, n, true));
        team.links.remove(&n);
    }
    for n in all.clone().rev() {
        team.ends(n, Some(Exit::Code(0)));
    }
    let there = |team: &Team| team.desk.model().activity.agents.iter().map(|(agent, _)| agent.local.get()).collect::<Vec<_>>();
    assert_eq!(there(&team), (1..=max + 1).collect::<Vec<_>>(), "the one that ended first is gone");
    team.starts(100, child_of(1, 100, true));
    team.reports(1, &[talks(ONE, Some(false))]);
    assert_eq!(there(&team), [1, 100], "one that still runs can't be spoken of any more, and it is still there");
    team.ends(100, Some(Exit::Code(0)));
    assert_eq!(there(&team), [1]);
    assert!(policy::origin(team.desk.model(), &agent(100)).is_none(), "with its rights");
}

/// A newer core wrote it so that this one can't read it.
#[test]
fn a_row_that_cant_be_read_takes_nobody_along() {
    let breaks = |team: &mut Team, n: u64| {
        let key = ("agents".to_string(), format!("\"{}\"", agent(n)));
        team.desk.there.0.borrow_mut().store.insert(key, "{\"kept\":\"otherwise\"}".into());
        team.restarts();
    };
    // Its result is there still, and belongs to nobody that this core knows.
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[]), gives("42")]);
    breaks(&mut team, 1);
    assert!(team.desk.there.0.borrow().store.keys().any(|(table, _)| table == "agent_results"));
    // Whoever waits for it doesn't wait for ever.
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[])]);
    team.starts(2, child_of(1, 2, true));
    breaks(&mut team, 2);
    team.reports(1, &[now(false, &[])]);
    assert_eq!(team.state(1), "idle");
}

// ---- in any order

#[derive(Debug, Clone)]
enum Step {
    /// The one that 1 has started last goes on, also while its last output is being read. If it isn't 1's any more, there is a new one.
    Starts,
    /// Whoever reads what a program printed finds a result there. `of`: so many programs ago.
    Gives {
        of: usize,
    },
    /// Or is at its end.
    IsRead {
        of: usize,
    },
    /// `None`: nobody knows how.
    Ends {
        well: Option<bool>,
    },
    /// 1's own program ends. Or it goes on.
    Turns,
    Waits {
        ms: u64,
    },
    Restarts,
    /// Another conversation, under the same id, for 1 or for the one that it has started.
    Clears {
        child: bool,
    },
    /// The hook that said when 1's conversation began comes once more.
    BeganAgain,
}
fn step() -> impl Strategy<Value = Step> {
    let of = || (0..8_usize).prop_map(|of| of.saturating_sub(5));
    prop_oneof![
        5 => Just(Step::Starts),
        4 => of().prop_map(|of| Step::Gives { of }),
        1 => of().prop_map(|of| Step::IsRead { of }),
        4 => any::<Option<bool>>().prop_map(|well| Step::Ends { well }),
        1 => Just(Step::Turns),
        2 => (1..6_000_u64).prop_map(|ms| Step::Waits { ms }),
        1 => Just(Step::Restarts),
        1 => any::<bool>().prop_map(|child| Step::Clears { child }),
        1 => Just(Step::BeganAgain),
    ]
}
/// The program that runs for 1, as one would keep it on a sheet of paper.
#[derive(Debug, Default)]
struct Run {
    gave: Option<u32>,
    was_read: bool,
    /// How it ended, and how long somebody may still read what it printed.
    over: Option<(Option<bool>, u64)>,
}
impl Run {
    /// What 1 hears of it in the end.
    fn told(&self, n: u64) -> String {
        match (self.gave, self.over) {
            (Some(gave), _) => format!("no {n} exited done: {gave}"),
            (None, Some((Some(true), _))) => format!("no {n} exited failed no_result"),
            (None, Some((Some(false), _))) => format!("no {n} exited failed program_failed"),
            (None, _) => format!("no {n} exited lost"),
        }
    }
    fn is_settled(&self, now: u64) -> bool {
        self.over.is_some_and(|(_, until)| self.gave.is_some() || self.was_read || until <= now)
    }
}
proptest! {
    #![proptest_config(ProptestConfig { cases: 150, ..ProptestConfig::default() })]
    /// **Each run is told once, when nothing more can come of it, with what that very run gave.** Until then whoever started it waits,
    /// and nobody sees that it is over.
    #[test]
    fn whoever_started_it_hears_of_each_run_once(steps in vec(step(), 1..40)) {
        let (mut team, mut now, mut began) = (Team::new(), 1_000, 1_000);
        team.waits(now);
        team.starts(1, hooks(1));
        team.hook(1, began, &[talks(ONE, Some(false))]);
        // Of each program: whose it was, and its number. And the run that 1 waits for.
        let (mut programs, mut run, mut newest) = (vec![], None::<Run>, 2);
        let (mut is_there, mut its_own, mut runs_itself) = (false, 1, true);
        for (gives, step) in steps.into_iter().enumerate() {
            let (gives, mut hears) = (gives as u32, vec![]);
            let which = |of: usize| (programs.len() > of).then(|| programs[programs.len() - 1 - of]);
            match step {
                Step::Starts if run.as_ref().is_some_and(|run| run.over.is_none()) => {}
                Step::Starts => {
                    hears.extend(run.take().map(|run| run.told(newest)));
                    let key = 100 + programs.len() as u64;
                    if is_there { team.goes_on(newest) } else { team.is_made(newest, newest, Level::Free, child_of(1, newest, true)) }
                    team.begins(newest, key);
                    team.reads(newest, key, &[talks(ONE, None)]);
                    programs.push((newest, key));
                    (run, is_there) = (Some(Run::default()), true);
                }
                Step::Gives { of } => {
                    let Some((n, key)) = which(of) else { continue };
                    team.reads(n, key, &[super::gives(&gives.to_string())]);
                    if let Some(run) = run.as_mut().filter(|_| of == 0) {
                        run.gave = Some(gives);
                    }
                }
                Step::IsRead { of } => {
                    let Some((n, key)) = which(of) else { continue };
                    team.desk.does(|cx| was_read(cx, agent(n), ChildKey::new(key).unwrap()));
                    if let Some(run) = run.as_mut().filter(|_| of == 0) {
                        run.was_read = true;
                    }
                }
                Step::Ends { well } => {
                    let Some((n, key)) = which(0) else { continue };
                    team.is_over(key, launch::Owner::Agent(agent(n)), well.map(|well| Exit::Code(i32::from(!well))));
                    if let Some(run) = run.as_mut().filter(|run| run.over.is_none()) {
                        run.over = Some((well, now + 5_000));
                    }
                }
                Step::Turns if runs_itself => {
                    team.ends(its_own, None);
                    runs_itself = false;
                }
                Step::Turns => {
                    (its_own, runs_itself) = (1_000 + now, true);
                    team.goes_on(1);
                    team.begins(1, its_own);
                    now += 1;
                    team.waits(1);
                    began = now;
                    team.hook(1, began, &[talks(ONE, Some(true))]);
                }
                Step::Waits { ms } => {
                    now += ms;
                    team.waits(ms);
                }
                Step::Restarts => {
                    team.restarts();
                    team.hook(1, now, &[json!({ "fact": "context", "used": 1, "window": 2 })]);
                    if let Some(run) = &mut run {
                        run.was_read = false;
                        run.over = run.over.map(|(well, _)| (well, now + 5_000));
                    }
                }
                Step::Clears { child } => {
                    now += 1;
                    team.waits(1);
                    let runs = run.as_ref().is_some_and(|run| !run.is_settled(now));
                    if let (true, Some((n, key))) = (child, which(0)) {
                        team.reads(n, key, &[talks(ONE, Some(false))]);
                        if !runs {
                            continue;
                        }
                        hears.push(format!("no {n} can't be followed"));
                    } else if !runs_itself {
                        continue;
                    } else {
                        began = now;
                        team.hook(1, began, &[talks(ONE, Some(false))]);
                    }
                    if is_there {
                        (run, is_there, newest) = (None, false, newest + 1);
                    }
                }
                Step::BeganAgain => team.hook(1, began, &[talks(ONE, Some(false))]),
            }
            if run.as_ref().is_some_and(|run| run.is_settled(now)) {
                hears.extend(run.take().map(|run| run.told(newest)));
            }
            prop_assert_eq!(team.told(1), hears);
            let is = if !runs_itself { "exited lost" } else if run.is_some() { "waiting_on_background" } else { "idle" };
            prop_assert_eq!(team.state(1), is);
            if run.is_some() {
                prop_assert!(!team.state(newest).starts_with("exited"));
            }
        }
    }
}
