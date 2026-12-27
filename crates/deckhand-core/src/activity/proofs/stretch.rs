//! Which stretch of an agent's life a word belongs to: which run of its program, and which conversation in it.

use super::*;
use crate::probe::Probe;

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
    let other = team.desk.program(Token { caller, gets: Gets::Nothing, tab: None, session: None, good: always() });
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
    let there = |team: &Team| team.desk.model()[Activity].agents.iter().map(|(agent, _)| agent.local.get()).collect::<Vec<_>>();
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

#[test]
fn a_new_links_snapshot_is_of_the_conversation_it_names() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[]), talks(ONE, Some(false))]);
    team.restarts();
    team.reports(1, &[now(false, &["build"]), talks(OTHER, Some(false))]);
    assert_eq!(team.state(1), "waiting_on_background");
    assert_eq!(running(&mut team, 1), ["build"]);
}

#[test]
fn a_late_clear_does_not_detach_a_tab_started_since() {
    let mut team = Team::new();
    team.starts(1, hooks(1));
    team.waits(100);
    team.hook(1, 100, &[talks(ONE, Some(false))]);
    team.waits(900);
    team.starts(2, child_of(1, 2, false));
    team.hook(1, 500, &[talks(ONE, Some(false))]);
    assert_eq!(team.row(2).parent, Some(agent(1)));
    team.reports(2, &[now(true, &[]), turn_ends("finished")]);
    assert_eq!(team.told(1), ["no 2 idle finished"]);
}

#[test]
fn a_repeated_dialog_in_a_snapshot_is_one_question() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[]), dialog(true)]);
    let mut snapshot = now(false, &[]);
    let d = json!({
        "dialog": "d", "question": "May it?", "waits_for": "permission"
    });
    snapshot["dialogs"] = json!([d.clone(), d]);
    team.reports(1, &[snapshot]);
    assert_eq!(team.state(1), "needs_user permission");
    team.reports(1, &[dialog(false)]);
    assert_eq!(team.state(1), "idle");
}

#[test]
fn a_hidden_agents_confirmation_is_hidden_too() {
    let mut team = Team::new();
    let mut first = new(1);
    first.known.account = Some(Account { name: Line::new("other").unwrap(), folder: Place::new("/home/ada/.other").unwrap() });
    team.starts(1, first);
    team.starts(2, new(2));
    team.desk.does(|cx| {
        testing::may(cx, 1, Level::Free, None);
        testing::may(cx, 2, Level::Free, Some(Reach::AllLocal));
    });
    assert_eq!(team.looks_at(2, "agt_1").unwrap_err().code(), ErrorCode::NotFound);
    team.desk.does(|cx| cx.model[Probe].set("lost", "work"));
    team.desk.runs(team.links.get_mut(&1).unwrap(), "set a 1");
    let Heard::Asks(ask, ..) = team.desk.answer(team.links.get_mut(&1).unwrap()) else { panic!("the user was not asked") };
    assert_eq!(team.desk.question(&mut team.window).unwrap().0, ask);
    let mut other = team.links.remove(&2).unwrap();
    team.desk.watch(&mut other, &[ViewName::Confirmations]);
    let questions = other.views.views().confirmations.as_ref().unwrap();
    assert!(!questions.0.contains_key(&ask));
}

#[test]
fn a_starter_cant_read_what_its_hidden_child_said_later() {
    let mut team = Team::new();
    team.starts(1, new(1));
    team.reports(1, &[now(false, &[])]);
    team.starts(2, child_of(1, 2, true));
    team.desk.does(|cx| {
        known(cx, agent(1), |it| {
            it.account = Some(Account { name: Line::new("other").unwrap(), folder: Place::new("/home/ada/.other").unwrap() });
        })
    });
    assert_eq!(team.looks_at(1, "agt_2").unwrap_err().code(), ErrorCode::NotFound);
    team.reports(
        2,
        &[
            now(true, &[]),
            json!({
                "fact": "turn_ended", "how": "failed", "message": "Private failure"
            }),
        ],
    );
    team.desk.does(|cx| was_read(cx, agent(2), ChildKey::new(2).unwrap()));
    team.is_over(2, launch::Owner::Agent(agent(2)), Some(Exit::Code(1)));
    let own = team.looks_at(1, "agt_1").unwrap();
    let tasks = own.tasks.unwrap();
    assert_eq!(tasks.len(), 1);
    let Some(Ending::Failed(failed)) = &tasks[0].outcome else { panic!() };
    assert_eq!(failed.message, None);
}

/// To the nanosecond: one that was started in the very moment in which the new conversation began is of this one.
#[test]
fn one_that_was_started_in_the_same_moment_is_of_the_new_conversation() {
    for (later, is_its_own) in [(-1, true), (0, true), (1, false)] {
        let mut team = Team::new();
        team.starts(1, hooks(1));
        team.waits(1_000);
        team.hook(1, 100, &[talks(ONE, Some(false))]);
        team.starts(2, child_of(1, 2, true));
        let began = team.desk.there.0.borrow().now.strict_add_signed(later);
        team.waits(10);
        team.hook(1, began, &[talks(ONE, Some(false))]);
        assert_eq!(team.row(2).parent.is_some(), is_its_own, "{later}");
    }
}

/// Nobody has to say anything more for that.
#[test]
fn whoever_waited_for_a_child_that_went_its_own_way_waits_no_longer() {
    let mut team = Team::new();
    for (n, new) in [(1, new(1)), (2, child_of(1, 2, true))] {
        team.starts(n, new);
        team.reports(n, &[now(false, &[]), talks(ONE, Some(false))]);
    }
    team.reports(2, &[turn_begins()]);
    assert_eq!(team.state(1), "waiting_on_background");
    let mut script = team.listens();
    team.events(&mut script);
    team.reports(2, &[talks(OTHER, Some(false))]);
    assert_eq!(team.state(1), "idle");
    assert!(team.events(&mut script).contains(&"waiting_on_background to idle".to_owned()));
}

/// The clock begins anew with the machine, and what was before it is before everything.
#[test]
fn a_clear_after_the_machine_started_anew_leaves_those_from_before() {
    let mut team = Team::new();
    team.starts(1, hooks(1));
    team.waits(100_000);
    team.hook(1, 100, &[talks(ONE, Some(false))]);
    team.starts(2, child_of(1, 2, true));
    {
        let mut world = team.desk.there.0.borrow_mut();
        (world.wall, world.now) = (world.wall + world.now as i64, 0);
    }
    team.restarts();
    team.waits(1_000);
    team.hook(1, 500, &[talks(ONE, Some(false))]);
    assert_eq!(team.row(2).parent, None);
}
