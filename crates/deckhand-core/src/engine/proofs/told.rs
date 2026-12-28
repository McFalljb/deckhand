//! What may be said to whom, and what others hear of.

use super::*;
use crate::sessions::Sessions;

#[test]
fn whoever_isnt_here_is_told_no_folders() {
    let mut desk = Desk::new();
    let (mut window, mut browser) = (desk.window(), desk.browser());
    let refused = |desk: &mut Desk, to: &mut Someone| {
        desk.runs(to, "refuse /home/ada/work/a.md is locked");
        let said = desk.hears(to).pop();
        let Some(CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer: Final::Refused(it) }), .. })) = said else { panic!("{said:?}") };
        it.refusal.message().to_string()
    };
    assert_eq!((refused(&mut desk, &mut window), refused(&mut desk, &mut browser)), ("/home/ada/work/a.md is locked".into(), "a.md is locked".into()));

    // (the world looks through all that a browser is sent)
    desk.watch(&mut browser, &[ViewName::Confirmations]);
    desk.does(|cx| {
        cx.model[Probe].set("lost", "x");
        cx.model[Probe].set("title", "/home/ada/work/b.md");
    });
    desk.runs(&mut window, "set a 1");
    let rows = |client: &Someone| {
        let Some((_, row)) = client.views.views().confirmations.as_ref().unwrap().0.first_key_value() else { panic!() };
        let deckhand_protocol::view::Asked::Confirm(it) = &row.asked else { panic!() };
        (it.summary.as_str().to_string(), it.token.is_some())
    };
    desk.hears(&mut window);
    desk.hears(&mut browser);
    assert_eq!(rows(&window), ("Do it? /home/ada/work/b.md would be lost.".into(), true));
    assert_eq!(rows(&browser), ("Do it? b.md would be lost.".into(), true));

    // Nor when it is said again, or asked for later, nor in what others said.
    desk.does(|cx| ["lost", "title"].iter().for_each(|row| cx.model[Probe].unset(row)));
    let id = desk.runs(&mut browser, "set a 1; look x; refuse /srv/work/c.md is locked");
    desk.works("x");
    desk.hears(&mut browser);
    desk.says(&browser, &ClientMessage::Command(Request { id, command: a_script("x") }));
    desk.asks(&mut browser, RequestOutcome { request: id });
    let said = desk.hears(&mut browser);
    assert!(said.len() == 2 && said.iter().all(|it| format!("{it:?}").contains("c.md is locked")), "{said:?}");
    desk.watch(&mut browser, &[ViewName::Notifications]);
    desk.says(&browser, &ClientMessage::EventsSubscribe(listens()));
    desk.does(|cx| crate::activity::post(cx, NoticeKind::Finished, "/tmp/d.md is done", None));
    let [CoreMessage::Event(ref event)] = desk.hears(&mut browser)[..] else { panic!() };
    let Happened::NoticePosted(it) = &event.what else { panic!() };
    let bell = &browser.views.views().notifications.as_ref().unwrap().rows[0];
    assert_eq!((it.title.as_str(), bell.title.as_str()), ("d.md is done", "d.md is done"));

    // What they name is one of the folders they were shown.
    let work = Place::new("/home/ada/work").unwrap();
    desk.does(|cx| cx.show_folder(&work));
    let (here, there) = (Caller::UserHere {}, Caller::UserInBrowser { device: "dev_a1".parse().unwrap() });
    let see = |who| See { model: desk.model(), who, client: None };
    let file = work.inside("src/b.md").unwrap();
    let handle = see(&there).file(&file);
    assert!(handle.as_str().starts_with('@') && handle.as_str().ends_with("/src/b.md"));
    assert_eq!((see(&there).place(&handle, None), see(&here).place(&handle, None)), (Ok(file.clone()), Ok(file.clone())));
    assert_eq!(see(&here).file(&file).as_str(), "/home/ada/work/src/b.md");
    let outside = Place::new("/home/ada/private.md").unwrap();
    assert_eq!((see(&there).file(&outside).as_str(), see(&there).host(&outside)), ("private.md", None));
    let agent = an_agent();
    let told = |who| (see(who).here(1), see(who).only_here(1).map(|it| *it.get()));
    assert_eq!([&here, &agent, &there].map(told), [(Some(1), Some(1)), (Some(1), None), (None, None)]);
    // Nor by a refusal with a setting that only a later build knows.
    let later: Refusal = serde_json::from_str(r#"{"code":"not_permitted","message":"/srv/e.md is locked","lift":{"setting":7}}"#).unwrap();
    assert_eq!(see(&there).refusal(later).message(), "e.md is locked");
    let root = handle.as_str().strip_suffix("/src/b.md").unwrap();
    for no in ["/home/ada/work/src/b.md".into(), "~/work/src/b.md".into(), format!("{root}/../private.md"), format!("@{}/a", "0".repeat(32)), "src/b.md".into()] {
        assert_eq!(see(&there).place(&no.parse().unwrap(), None).map_err(|refusal| refusal.code()), Err(ErrorCode::NotFound), "{no}");
    }
    assert_eq!(see(&there).place(&"src/b.md".parse().unwrap(), Some(&work)), Ok(file), "in the folder of their session");
}

#[test]
fn nobody_sees_or_is_asked_what_isnt_for_them() {
    use deckhand_protocol::plugin::PluginCapability;
    let mut desk = Desk::new();
    let (reads, displays) = (desk.plugin("notes", &[PluginCapability::ReadState]), desk.plugin("clock", &[PluginCapability::Display]));
    let (window, browser, mut agent) = (desk.window(), desk.browser(), desk.agent(1, Level::Free));
    let sees = |client: &Someone| (client.views.views().notifications.is_some(), client.views.views().confirmations.is_some());
    for (client, bell, questions) in [(&window, true, true), (&browser, true, true), (&agent, false, false), (&reads, true, false), (&displays, false, false)] {
        let mut client = client.clone();
        desk.watch(&mut client, &[ViewName::Notifications, ViewName::Confirmations]);
        assert_eq!(sees(&client), (bell, questions), "{:?}", client.welcome.caller);
    }
    // An agent sees the desk as soon as it reaches that far.
    desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    assert_eq!((desk.hears(&mut agent), sees(&agent)), (vec![], (true, true)));
    // What only this machine's window is for goes to no other, whoever is named.
    let mut agent = desk.agent(3, Level::Free);
    let mut window = desk.window();
    let there = browser.link.0;
    desk.runs(&mut agent, &format!("secret {there}"));
    let [Called(call)] = desk.heard(&mut window)[..] else { panic!("the window has it") };
    desk.answers(&window, call, done());
    assert_eq!(desk.heard(&mut agent), [Pending, finished(Done)]);
    desk.leaves(&window);
    desk.runs(&mut agent, &format!("secret {there}"));
    assert_eq!(desk.answer(&mut agent), Refused(ErrorCode::NoWindow));
    assert!(!desk.there.0.borrow().trail.contains(&format!("call {there}")));
}

fn listens() -> EventsSubscribe {
    EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }
}
fn events(said: Vec<CoreMessage>) -> Vec<deckhand_protocol::message::Event> {
    said.into_iter().filter_map(|it| if let CoreMessage::Event(event) = it { Some(event) } else { None }).collect()
}

#[test]
fn others_hear_of_each_command_that_is_meant_to_change_something() {
    let mut desk = Desk::new();
    let (mut window, mut browser) = (desk.window(), desk.browser());
    let mut agent = desk.agent(1, Level::Free);
    for client in [&window, &browser, &agent] {
        desk.says(client, &ClientMessage::EventsSubscribe(listens()));
    }
    // Done, refused, and refused before it began. Not what only looks, nor what was sent twice.
    desk.runs(&mut agent, "look x; set a 2");
    desk.runs(&mut agent, "refuse the user's words");
    desk.asks(&mut agent, deckhand_protocol::command::desk::NoticeList { limit: None, after: None });
    desk.does(|cx| cx.model[Probe].set("gone", "1"));
    let id = desk.runs(&mut agent, "set a 3");
    desk.does(|cx| cx.model[Probe].unset("gone"));
    desk.works("x");
    let again = RequestId { seq: 1.into(), ..id };
    desk.says(&agent, &ClientMessage::Command(Request { id: again, command: a_script("look x; set a 2") }));
    let event = |ok: bool, code: Option<&str>| {
        let mut it = serde_json::json!({ "command": "terminal.send_text", "by": { "kind": "agent", "agent": "agt_1", "role": "tab_agent" }, "ok": ok, "arguments": { "tab": "tab_1" } });
        code.into_iter().for_each(|code| it["code"] = code.into());
        it
    };
    let all = [event(false, Some("not_now")), event(false, Some("not_found")), event(true, None)];
    let command = |event: &deckhand_protocol::message::Event| {
        let Happened::Command(it) = &event.what else { panic!("{event:?}") };
        serde_json::to_value(it).unwrap()
    };
    let heard = events(desk.hears(&mut window));
    assert_eq!(heard.iter().map(command).collect::<Vec<_>>(), all);
    let less = all.clone().map(|mut it| {
        it.as_object_mut().unwrap().remove("arguments");
        it
    });
    assert_eq!(events(desk.hears(&mut browser)).iter().map(command).collect::<Vec<_>>(), less, "whose ids they are nobody elsewhere can tell");
    assert_eq!(events(desk.hears(&mut agent)), [], "it isn't told of its own");
    // The log has each of them once.
    assert_eq!(desk.there.0.borrow().happened, heard.iter().map(|event| serde_json::to_string(event).unwrap()).collect::<Vec<_>>());
}

#[test]
fn whoever_listens_hears_every_30_seconds_that_time_goes_on() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.later(Duration::from_secs(120));
    assert_eq!(desk.core.next_deadline(), None, "nobody is woken for nothing");
    desk.says(&window, &ClientMessage::EventsSubscribe(listens()));
    let ticks = |desk: &mut Desk, window: &mut Someone, seconds| {
        desk.later(Duration::from_secs(seconds));
        events(desk.hears(window)).iter().filter(|event| matches!(event.what, Happened::Tick(_))).count()
    };
    assert_eq!([29, 1, 29, 1].map(|seconds| ticks(&mut desk, &mut window, seconds)), [0, 1, 0, 1]);
}

/// Two agents that heard of themselves would talk to themselves for ever. It is the same now and later.
#[test]
fn nobody_hears_of_themselves() {
    use deckhand_protocol::{
        activity::{Exit, Outcome as Ended},
        id::{SessionId, TabId},
        message::{SessionClosed, SessionFocused, TabChanged, TabExited},
        view::Mark,
    };
    let mut desk = Desk::new();
    let script = |tab: u64, session: u64| Token { caller: Caller::Script {}, gets: tokens::Gets::Nothing, tab: Some(TabId::here(tab)), session: Some(SessionId::here(session)), good: always() };
    let agent = Token { caller: an_agent(), gets: tokens::Gets::Nothing, ..script(1, 1) };
    desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    // (the agent has two clients: its CLI is another one than its integration)
    let mut all = [desk.window(), desk.program(agent.clone()), desk.program(agent), desk.program(script(2, 1)), desk.program(script(3, 2))];
    all.iter().for_each(|client| desk.says(client, &ClientMessage::EventsSubscribe(listens())));
    let title = Line::new("site").unwrap();
    desk.does(|cx| {
        crate::sessions::put(cx, TabId::here(1), SessionId::here(1), title.as_str(), None);
        cx.happened(Happened::SessionFocused(SessionFocused { session: SessionId::here(2), title: title.clone() }));
        cx.happened(Happened::TabExited(TabExited { tab: TabId::here(1), session: SessionId::here(1), outcome: Ended::Lost(deckhand_protocol::activity::Lost {}), exit: Some(Exit::Code(0)) }));
    });
    for n in [0, 1, 3, 4] {
        // (it is about the tab 1, which is in session 1)
        desk.runs(&mut all[n], "set a 1");
    }
    // By their number: 1 and 2 as above, then a command of the window, the agent, the script in tab 2 and the one in tab 3.
    for (n, want) in [vec![1, 2, 4, 5, 6], vec![1], vec![1], vec![1], vec![2, 3, 4, 5]].into_iter().enumerate() {
        let live = numbers(desk.hears(&mut all[n]));
        let since = listens_since(&desk, 0);
        desk.says(&all[n], &ClientMessage::EventsSubscribe(since));
        assert_eq!((live, numbers(desk.hears(&mut all[n]))), (want.clone(), want), "{n}");
    }
    // Nor of another session than the one that they asked for, or of another kind.
    let all_there_are = listens_since(&desk, 0);
    let only = |only, session| EventsSubscribe { only, session, ..all_there_are.clone() };
    for (asks, want) in [(only(None, Some(SessionId::here(2))), vec![1]), (only(Some(vec![deckhand_protocol::message::EventName::TabExited]), None), vec![2])] {
        desk.says(&all[0], &ClientMessage::EventsSubscribe(asks));
        assert_eq!(numbers(desk.hears(&mut all[0])), want);
    }
    // A tab whose dot moves is about that tab, too, and it and the end of a session are of a harness.
    let [pi, claude] = ["pi", "claude"].map(|id| Some(id.parse().unwrap()));
    desk.says(&all[0], &ClientMessage::EventsSubscribe(listens()));
    desk.does(|cx| {
        cx.happened(Happened::TabChanged(TabChanged { tab: TabId::here(1), session: SessionId::here(1), from: Mark::Quiet, to: Mark::Working, agent: None, harness: pi.clone(), waits_for: None }));
        let (session, by) = (SessionId::here(2), Caller::UserHere {});
        cx.happened(Happened::SessionClosed(SessionClosed { session, by, emptied: true, project: None, harness: claude.clone(), conversation: None }));
    });
    for (n, want) in [vec![7, 8], vec![8], vec![8], vec![8], vec![7]].into_iter().enumerate() {
        assert_eq!(numbers(desk.hears(&mut all[n])), want, "{n}");
    }
    for (harness, want) in [(pi, vec![7]), (claude, vec![8])] {
        desk.says(&all[0], &ClientMessage::EventsSubscribe(EventsSubscribe { harness, ..all_there_are.clone() }));
        assert_eq!(numbers(desk.hears(&mut all[0])), want);
    }
}
/// Though nothing has happened since, or as much as before, and though the clock was set back.
/// Who may look everywhere may do so on this machine. What is about another one only those hear who reach there, now and when they ask
/// again.
#[test]
fn what_happens_on_another_machine_is_for_whoever_reaches_there() {
    let mut desk = Desk::new();
    for (n, reach) in [(1, Reach::AllLocal), (2, Reach::PairedMachines)] {
        desk.does(|cx| may(cx, n, Level::Free, Some(reach)));
    }
    // (of an agent that isn't there no other one hears)
    desk.does(|cx| [1, 2, 9].into_iter().for_each(|n| crate::activity::comes(cx, deckhand_protocol::id::AgentId::here(n), crate::activity::testing::new(n))));
    let mut all = [desk.window(), desk.program(testing::for_script()), desk.program(testing::for_agent(1)), desk.program(testing::for_agent(2)), desk.plugin("clock", &[])];
    all.iter().for_each(|client| desk.says(client, &ClientMessage::EventsSubscribe(listens())));
    let mut last = 0;
    for machine in ["", "@0707070707070707"] {
        for what in [
            serde_json::json!({ "event": "service.changed", "service": format!("web{machine}"), "status": "running", "health": "ok", "restarts": 0 }),
            serde_json::json!({ "event": "job.finished", "job": format!("nightly{machine}"), "name": "nightly", "run": { "run": format!("run_1{machine}"), "status": "ok", "started": 0, "read": false } }),
            serde_json::json!({ "event": "agent.changed", "agent": format!("agt_9{machine}"), "harness": "pi", "from": { "state": "idle" }, "to": { "state": "idle" } }),
            serde_json::json!({ "event": "plugin.exec_done", "plugin": "clock", "status": { "exec": format!("exec_1{machine}"), "state": "done" } }),
        ] {
            let of_a_plugin = what["event"] == "plugin.exec_done";
            desk.does(|cx| testing::happened(cx, serde_json::from_value(what.clone()).unwrap_or_else(|why| panic!("{what}: {why}"))));
            last += 1;
            let hear = [!of_a_plugin, !of_a_plugin && machine.is_empty(), !of_a_plugin && machine.is_empty(), !of_a_plugin, of_a_plugin && machine.is_empty()];
            for (client, hears) in all.iter_mut().zip(hear) {
                let wanted = if hears { vec![last] } else { vec![] };
                let live = numbers(desk.hears(client));
                let since = listens_since(&desk, last - 1);
                desk.says(client, &ClientMessage::EventsSubscribe(since));
                assert_eq!((&live, &numbers(desk.hears(client))), (&wanted, &wanted), "{what} for {:?}", client.welcome.caller);
            }
        }
    }
    // A command is about what it names. (No machine is paired, so it is refused: that is told, too.)
    let there: Command = serde_json::from_str(r#"{"type":"terminal.send_text","text":"set a 1","tab":"tab_1@0707070707070707"}"#).unwrap();
    let mut browser = desk.browser();
    desk.asks(&mut browser, there);
    assert_eq!(all.each_mut().map(|client| numbers(desk.hears(client)).len()), [1, 0, 0, 1, 0]);
}

#[test]
fn after_a_restart_whoever_listened_hears_that_they_missed_some() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    desk.later(Duration::from_secs(1));
    for happens in [0, 3] {
        desk.does(|cx| (0..3).for_each(|_| cx.happened(Happened::Tick(Tick {}))));
        let heard = listens_since(&desk, 3);
        desk.there.0.borrow_mut().now -= 5;
        desk.restart(Ends::Killed);
        desk.comes_back(&mut window);
        desk.does(|cx| (0..happens).for_each(|_| cx.happened(Happened::Tick(Tick {}))));
        desk.says(&window, &ClientMessage::EventsSubscribe(heard.clone()));
        let said = desk.hears(&mut window);
        let [CoreMessage::Missed(missed), events @ ..] = &said[..] else { panic!("{said:?}") };
        assert_eq!((Some(missed.since), Some(missed.to), events.len()), (heard.since, listens_since(&desk, 0).since, happens));
    }
}
/// What a command names is known by its type. Else a text that looks like an id would be told, and the names in what goes
/// through to an app.
#[test]
fn a_command_is_told_of_without_its_texts_whatever_they_look_like() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    for (command, told) in [
        (r#"{"type":"browser.type","tab":"tab_1","text":"tab_42","clear":true}"#, r#"{"clear":true,"tab":"tab_1"}"#),
        (r#"{"type":"app.call","tab":"tab_1@3f9a0c11d2e4b5a6","method":"tab_2","params":{"tab_3":4,"pin":1234,"on":true},"timeout_ms":9}"#, r#"{"tab":"tab_1@3f9a0c11d2e4b5a6","timeout_ms":9}"#),
        (r#"{"type":"app.input","tab":"tab_1","events":[{"event":"tab_3","key":1},{"event":"key","doc_1":true}]}"#, r#"{"tab":"tab_1"}"#),
        (r#"{"type":"tab.close","tab":"tab_1","unsaved":[{"doc":"doc_1","rev":3,"then":"save"}]}"#, r#"{"tab":"tab_1","unsaved":[{"doc":"doc_1"}]}"#),
        (r#"{"type":"plugin.store","set":{"note_91":7}}"#, "null"),
        (r#"{"type":"job.run","job":"tests"}"#, r#"{"job":"tests"}"#),
    ] {
        desk.asks(&mut window, serde_json::from_str::<Command>(command).unwrap());
        desk.hears(&mut window);
        let line = desk.there.0.borrow_mut().happened.pop().expect("each is told");
        let line: serde_json::Value = serde_json::from_str(&line).unwrap();
        assert_eq!(line["what"]["arguments"].to_string(), told, "{command}");
    }
}

/// Once it is done, nobody could tell any more whose the tab was that it closed.
#[test]
fn a_command_is_about_what_was_there_when_it_came() {
    use deckhand_protocol::{
        activity::{ActivityState, NotStarted},
        command::{agents::AgentStop, desk::TabClose},
        id::{AgentId, SessionId, TabId},
        message::AgentChanged,
    };
    let mut desk = Desk::new();
    let session = SessionId::here(1);
    desk.does(|cx| [7, 8].map(TabId::here).into_iter().for_each(|tab| crate::sessions::put(cx, tab, session, "sh", None)));
    let beside = Token { caller: Caller::Script {}, gets: tokens::Gets::Nothing, tab: Some(TabId::here(8)), session: Some(session), good: always() };
    // (it is in no tab)
    let agent = Token { caller: an_agent(), gets: tokens::Gets::Nothing, tab: None, session: None, good: always() };
    desk.does(|cx| may(cx, 1, Level::Free, Some(Reach::AllLocal)));
    desk.does(|cx| [1, 2].into_iter().for_each(|n| crate::activity::comes(cx, AgentId::here(n), crate::activity::testing::new(n))));
    let mut all = [desk.window(), desk.program(beside), desk.another_user(), desk.program(agent)];
    for client in &all {
        let session = (client.link == all[2].link).then_some(session);
        desk.says(client, &ClientMessage::EventsSubscribe(EventsSubscribe { session, ..listens() }));
    }
    desk.asks(&mut all[0], TabClose { tab: TabId::here(7), comments: None, unsaved: None });
    assert!(desk.heard(&mut all[0]).contains(&Done) && desk.model()[Sessions].tab(TabId::here(7)).is_err());
    desk.asks(&mut all[0], AgentStop { agent: deckhand_protocol::agent::AgentRef::Agent(AgentId::here(1)) });
    let changed = |agent| AgentChanged {
        agent: AgentId::here(agent),
        harness: "pi".parse().unwrap(),
        from: ActivityState::NotStarted(NotStarted {}),
        to: ActivityState::NotStarted(NotStarted {}),
        tab: None,
        session: None,
    };
    desk.does(|cx| [1, 2].map(changed).into_iter().for_each(|it| cx.happened(Happened::AgentChanged(it))));
    // By their number: the tab, the agent that is to stop, and what two agents do.
    for (n, want) in [(1, vec![2, 3, 4]), (2, vec![1]), (3, vec![1, 4])] {
        let live = numbers(desk.hears(&mut all[n]));
        let again = EventsSubscribe { session: (n == 2).then_some(session), ..listens_since(&desk, 0) };
        desk.says(&all[n], &ClientMessage::EventsSubscribe(again));
        assert_eq!((live, numbers(desk.hears(&mut all[n]))), (want.clone(), want), "{n}");
    }
}
fn numbers(said: Vec<CoreMessage>) -> Vec<u64> {
    events(said).iter().map(|event| event.place.seq.get()).collect()
}
/// From after the event `seq` of this run on.
fn listens_since(desk: &Desk, seq: u64) -> EventsSubscribe {
    EventsSubscribe { since: Some(deckhand_protocol::message::EventPlace { epoch: desk.core.nth_run(), seq: Count::new(seq).unwrap() }), ..listens() }
}

/// The change belongs to the undo group of the grant that answered for the user, and not of one that nobody needed.
/// Without a grant on Balanced, an agent's ask about a library item proposes instead of asking a question.
#[test]
fn a_handler_knows_that_a_grant_answered() {
    let write: Command = serde_json::from_str(r#"{"type":"skill.scope","skill":"tidy","scope":{"all":true}}"#).unwrap();
    for (level, granted, want, proposed) in [(Level::Balanced, true, "true", None), (Level::Balanced, false, "false", Some("1")), (Level::Free, true, "false", None)] {
        let mut desk = Desk::new();
        let (mut window, mut agent) = (desk.window(), desk.agent(1, level));
        if granted {
            desk.does(|cx| cx.model[Probe].set("grant", "1"));
        }
        desk.asks(&mut agent, write.clone());
        desk.heard(&mut agent);
        assert!(desk.question(&mut window).is_none(), "library item asks propose instead of opening a question");
        desk.works("skill");
        assert_eq!(row(&desk, "proposed").as_deref(), proposed, "{level:?} {granted}");
        assert_eq!([row(&desk, "at first"), row(&desk, "then")], [Some(want.into()), Some(want.into())], "{level:?} {granted}");
    }
}

/// This side's own rules come first, whatever the other machine would say.
#[test]
fn a_command_for_another_machine_passes_this_sides_gate_first() {
    let mut desk = Desk::new();
    let mut window = desk.window();
    let (mut agent, mut script) = (desk.agent(1, Level::Free), desk.browser());
    let on = |tabs: &str| -> Command { serde_json::from_str(&format!(r#"{{"type":"terminal.send_text","text":"set a 1",{tabs}}}"#)).unwrap() };
    let there = on(r#""tab":"tab_1@0707070707070707""#);
    desk.asks(&mut window, there.clone());
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::MachineOffline), "it was to be passed on");
    desk.asks(&mut agent, there.clone());
    assert_eq!(desk.answer(&mut agent), Refused(ErrorCode::OutOfReach));
    desk.asks(&mut script, there);
    assert_eq!((desk.answer(&mut script), row(&desk, "a")), (Refused(ErrorCode::MachineOffline), None));
    // What it shows here is copied here.
    desk.asks(&mut window, serde_json::from_str::<Command>(r#"{"type":"terminal.copy_selection","tab":"tab_1@0707070707070707"}"#).unwrap());
    assert_ne!(desk.answer(&mut window), Refused(ErrorCode::MachineOffline));
    // And a conversation of this machine goes to a project of the other. All others name things of one.
    let copy = r#"{"type":"conversation.resume_copy","conversation":"conv_1","to":"0707070707070707","project":"prj_2@0707070707070707","core":"1"}"#;
    let mixed = r#"{"type":"tab.move","tab":"tab_1","pane":"pane_1@0707070707070707"}"#;
    for (command, want) in [(copy, ErrorCode::NotAccepting), (mixed, ErrorCode::MixedMachines)] {
        desk.asks(&mut window, serde_json::from_str::<Command>(command).unwrap());
        assert_eq!(desk.answer(&mut window), Refused(want), "{command}");
    }
}
