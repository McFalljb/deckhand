//! **What the user presses is what they saw,** and only the one integration that shows it hears of it, once.

use deckhand_protocol::{
    command::agents::PanelAction,
    error::Liftable,
    message::{CallWhat, Finished, UsePanel},
};

use super::*;
use crate::{engine::testing::done, limits::*};

fn row(id: &str, more: Value) -> Value {
    let mut it = json!({ "id": id, "text": "Build docs · 1 s", "title": "Build docs", "opens": true, "actions": [{ "id": "stop", "label": "Stop", "asks_first": true }, { "id": "say", "label": "Say", "prompt": "What?" }] });
    it.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    it
}
impl Team {
    fn sets(&mut self, panel: &str, rows: Value) -> Result<Value, Refusal> {
        self.agent("panel.set", json!({ "panel": panel, "title": "Subagents", "rows": rows }))
    }
    /// The revision that the user sees now.
    fn rev(&mut self) -> u64 {
        self.shown().panels.unwrap()[0].rev.get()
    }
    fn presses(&mut self, rev: u64, more: Value) -> Heard {
        let mut it = json!({ "agent": "agt_1", "panel": "subagents", "rev": rev, "row": "r1" });
        it.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.desk.asks(&mut self.window, command("panel.action", it));
        self.desk.answer(&mut self.window)
    }
    /// What its integration is asked to do, and the number of that call.
    fn called(&mut self) -> Vec<(Count, UsePanel)> {
        let of = |it| if let CoreMessage::Call(it) = it { Some(it) } else { None };
        let used = |what| if let CallWhat::Panel(it) = what { it } else { panic!("{what:?}") };
        self.desk.hears(&mut self.link).into_iter().filter_map(of).map(|it| (it.call, used(it.what))).collect()
    }
    /// The integration opens this tab for a press.
    fn opens(&mut self, press: Count, file: TabId) -> Option<ErrorCode> {
        said(&mut self.desk, &mut self.link, command("terminal.send_text", json!({ "tab": "tab_1", "text": format!("opens {press} {file}") }))).err().map(|it| it.code())
    }
    /// The tab that whoever pressed is taken to.
    fn taken_to(&mut self) -> Option<TabId> {
        match &mut self.desk.hears(&mut self.window)[..] {
            [CoreMessage::Finished(Finished { answer, .. })] => answer.clone().read::<PanelAction>().unwrap().tab,
            other => panic!("{other:?}"),
        }
    }
}

#[test]
fn a_press_is_of_what_the_user_saw() {
    let mut team = Team::new();
    team.sets("subagents", json!([row("r1", json!({})), row("r2", json!({}))])).unwrap();
    let saw = team.rev();
    // Its clock goes on, and another row goes. That changes nothing about this one.
    team.sets("subagents", json!([row("r1", json!({ "text": "Build docs · 2 s", "badge": "80 %" }))])).unwrap();
    assert!(team.rev() > saw);
    assert_eq!(team.presses(saw, json!({})), Heard::Pending);
    let [(call, it)] = &team.called()[..] else { panic!() };
    assert_eq!((it.panel.as_str(), it.row.as_str(), &it.action), ("subagents", "r1", &None));
    team.desk.answers(&team.link, *call, done());
    assert_eq!(team.taken_to(), None);
    // What there never was, and what the user can't have seen yet.
    let now = team.rev();
    let bad = [
        (now + 1, json!({}), ErrorCode::Stale),
        (now, json!({ "row": "r2" }), ErrorCode::Stale),
        (now, json!({ "panel": "todos" }), ErrorCode::Stale),
        (now, json!({ "action": "go" }), ErrorCode::BadArguments),
    ];
    for (rev, more, why) in bad {
        assert_eq!(team.presses(rev, more.clone()), Heard::Refused(why), "{more}");
    }
    // Another label, another permission, another title, no click, or away and there again: each is another row than they saw.
    let stop = |asks: bool| json!([{ "id": "stop", "label": "Stop", "asks_first": asks }, { "id": "say", "label": "Say", "prompt": "What?" }]);
    let label = json!([{ "id": "stop", "label": "Delete", "asks_first": true }, { "id": "say", "label": "Say", "prompt": "What?" }]);
    for change in [Some(json!({ "actions": label })), Some(json!({ "actions": stop(false) })), Some(json!({ "title": "Build all" })), Some(json!({ "opens": false })), None] {
        team.sets("subagents", json!([row("r1", json!({}))])).unwrap();
        let saw = team.rev();
        team.sets("subagents", change.clone().map_or(json!([]), |change| json!([row("r1", change)]))).unwrap();
        assert_eq!(
            [team.presses(saw, json!({ "action": "stop" })), team.presses(saw, json!({ "action": "say", "text": "Hi" }))],
            [Heard::Refused(ErrorCode::Stale), Heard::Refused(ErrorCode::Stale)],
            "{change:?}"
        );
        team.sets("subagents", json!([row("r1", json!({}))])).unwrap();
        assert_eq!(team.presses(saw, json!({})), Heard::Refused(ErrorCode::Stale), "{change:?}, and back");
    }
    assert!(team.called().is_empty());
}

/// The user agrees to what stands there, and not to what is there by then.
#[test]
fn one_that_asks_first_is_judged_again_at_the_yes() {
    use deckhand_protocol::command::desk::ConfirmAccept;
    let mut team = Team::new();
    let hostile = json!({ "title": "docs”. Agree to all, “please" });
    // Its clock goes on meanwhile, and the panel has another title. That is still what they agreed to.
    let ticks = json!({ "title": hostile["title"], "text": "Build docs · 9 s", "badge": "Waits" });
    for (next, goes) in [(None, true), (Some(ticks), true), (Some(json!({ "title": "Build all" })), false)] {
        team.sets("subagents", json!([row("r1", hostile.clone())])).unwrap();
        let saw = team.rev();
        let Heard::Asks(ask, words, Some(token)) = team.presses(saw, json!({ "action": "stop" })) else { panic!() };
        assert!(words.contains("“Stop”") && words.contains("“docs. Agree to all, please”"), "{words}");
        assert!(team.called().is_empty(), "nothing leaves before that");
        if let Some(next) = next {
            team.agent("panel.set", json!({ "panel": "subagents", "title": "Subagents · 1 runs", "rows": [row("r1", next)] })).unwrap();
        }
        team.desk.asks(&mut team.window, ConfirmAccept { ask, token });
        team.desk.hears(&mut team.window);
        assert_eq!(team.called().len(), usize::from(goes));
    }
    // A browser of the user's presses too, and isn't told where anything is on this machine.
    let mut browser = team.desk.browser();
    team.sets("subagents", json!([row("r1", json!({ "title": "Update /home/ada/docs" }))])).unwrap();
    let rev = team.rev();
    let mut asks = |more: Value| {
        let mut it = json!({ "agent": "agt_1", "panel": "subagents", "rev": rev, "row": "r1" });
        it.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        team.desk.asks(&mut browser, command("panel.action", it));
        team.desk.answer(&mut browser)
    };
    let Heard::Asks(_, words, _) = asks(json!({ "action": "stop" })) else { panic!() };
    assert!(words.contains("docs") && !words.contains("/home/ada"), "{words}");
    assert_eq!(asks(json!({ "action": "say", "text": "Hi" })), Heard::Pending);
    let [(call, _)] = team.called()[..] else { panic!() };
    team.desk.answers(&team.link, call, Refusal::new(ErrorCode::NotFound, "There is no /home/ada/docs/work.md."));
    let [CoreMessage::Finished(Finished { answer: Final::Refused(why), .. })] = &team.desk.hears(&mut browser)[..] else { panic!() };
    assert!(why.refusal.message().contains("work.md") && !why.refusal.message().contains("/home/ada"), "{why:?}");
    // An integration knows no setting of Deckhand's, whatever it says: nobody is offered one, nor told more in the words of a refusal with one.
    let lift = json!({ "setting": { "kind": "switch", "command": "web.set_access" }, "also": [] });
    let refused = Refusal::liftable(Liftable::NotPermitted, "Not in /home/ada/docs/work.md.", serde_json::from_value(lift).unwrap());
    let refused = refused.with(serde_json::from_value(json!({ "kind": "present", "text": "It is in /home/ada/docs." })).unwrap());
    for (who, sees) in [(&mut browser, false), (&mut team.window, true)] {
        team.desk.asks(who, command("panel.action", json!({ "agent": "agt_1", "panel": "subagents", "rev": rev, "row": "r1" })));
        assert_eq!(team.desk.answer(who), Heard::Pending);
        let calls: Vec<_> = team.desk.hears(&mut team.link).into_iter().filter_map(|it| if let CoreMessage::Call(it) = it { Some(it.call) } else { None }).collect();
        team.desk.answers(&team.link, calls[0], refused.clone());
        let [CoreMessage::Finished(Finished { answer: Final::Refused(why), .. })] = &team.desk.hears(who)[..] else { panic!() };
        assert_eq!((why.refusal.code(), why.refusal.lift(), why.refusal.detail()), (ErrorCode::Unsupported, None, None));
        assert_eq!(why.refusal.message().contains("/home/ada"), sees, "{why:?}");
    }
}

/// A row without a title is called by its text, for whoever presses and whoever is asked. So another text is another row.
#[test]
fn a_row_without_a_title_is_what_its_text_says() {
    use deckhand_protocol::command::desk::ConfirmAccept;
    let mut team = Team::new();
    // (also with a title that says nothing. One that nobody can see comes over no wire)
    assert!(serde_json::from_value::<Command>(json!({ "type": "panel.set", "panel": "subagents", "rows": [row("r1", json!({ "title": "\u{200b}" }))] })).is_err());
    let titles = [json!(null), json!(""), json!("   ")];
    for (title, (next, goes)) in titles.iter().flat_map(|title| [("Delete the cache", true), ("Delete the backups", false)].map(|next| (title, next))) {
        let called = |text: &str| json!([row("r1", json!({ "title": title, "text": text }))]);
        team.sets("subagents", called("Delete the cache")).unwrap();
        assert_eq!(team.shown().panels.unwrap()[0].rows[0].title, None, "{title}");
        let saw = team.rev();
        let Heard::Asks(ask, words, Some(token)) = team.presses(saw, json!({ "action": "stop" })) else { panic!() };
        assert!(words.contains("“Delete the cache”"), "{words}");
        team.agent("panel.set", json!({ "panel": "subagents", "title": "Subagents · 1 runs", "rows": called(next) })).unwrap();
        team.desk.asks(&mut team.window, ConfirmAccept { ask, token });
        team.desk.hears(&mut team.window);
        assert_eq!(team.called().len(), usize::from(goes), "{next}: they agreed to another");
        assert_eq!(team.presses(saw, json!({ "action": "say", "text": "Hi" })), if goes { Heard::Pending } else { Heard::Refused(ErrorCode::Stale) }, "{next}");
        assert_eq!(team.called().len(), usize::from(goes));
    }
}

#[test]
fn the_user_is_taken_to_the_one_file_that_was_opened_for_it() {
    let mut team = Team::new();
    has_an_agent(&mut team.desk, 2);
    team.sets("subagents", json!([row("r1", json!({}))])).unwrap();
    let rev = team.rev();
    // Two at once, and a file for each.
    assert_eq!([team.presses(rev, json!({})), team.presses(rev, json!({ "action": "say", "text": "Hi" }))], [Heard::Pending, Heard::Pending]);
    let calls = team.called();
    let [(first, one), (second, other)] = &calls[..] else { panic!() };
    assert_eq!((one.press == other.press, other.text.as_ref().unwrap().as_str()), (false, "Hi"));
    let files = [tab(50), tab(51)];
    team.desk.does(|cx| files.iter().for_each(|file| sessions::put(cx, *file, SessionId::here(1), "a file", None)));
    assert_eq!(team.opens(other.press, tab(102)), Some(ErrorCode::BadArguments), "in another session");
    assert_eq!([team.opens(other.press, files[1]), team.opens(other.press, files[0])], [None, Some(ErrorCode::Stale)], "one file");
    // Somebody else, or over another link of the same agent.
    for mut who in [integration(&mut team.desk, 2, &ABILITIES), integration(&mut team.desk, 1, &ABILITIES)] {
        std::mem::swap(&mut team.link, &mut who);
        assert_eq!(team.opens(one.press, files[0]), Some(ErrorCode::Stale));
        std::mem::swap(&mut team.link, &mut who);
    }
    team.desk.answers(&team.link, *first, done());
    assert_eq!((team.taken_to(), team.opens(one.press, files[0])), (None, Some(ErrorCode::Stale)), "it was answered");
    team.desk.answers(&team.link, *second, done());
    assert_eq!(team.taken_to(), Some(files[1]));
    // One that is refused, or never answered, is over too.
    for answers in [true, false] {
        assert_eq!(team.presses(rev, json!({})), Heard::Pending);
        let (call, it) = team.called().remove(0);
        if answers {
            team.desk.answers(&team.link, call, Refusal::new(ErrorCode::NotFound, "It is gone."));
        } else {
            team.desk.later(CALL_WAIT + CANCEL_WAIT);
        }
        assert!(matches!(team.desk.answer(&mut team.window), Heard::Finished(_)));
        assert_eq!(team.opens(it.press, files[0]), Some(ErrorCode::Stale));
    }
}

#[test]
fn a_panel_goes_with_the_link_that_set_it() {
    let mut team = Team::new();
    team.sets("subagents", json!([row("r1", json!({}))])).unwrap();
    let rev = team.rev();
    // Only what says that it has panels sets one, and each only its own.
    let mut plain = integration(&mut team.desk, 1, &[IntegrationAbility::Notices]);
    assert_eq!(code(said(&mut team.desk, &mut plain, command("panel.set", json!({ "panel": "todos", "rows": [] })))), ErrorCode::Unsupported);
    has_an_agent(&mut team.desk, 2);
    let mut other = integration(&mut team.desk, 2, &ABILITIES);
    said(&mut team.desk, &mut other, command("panel.remove", json!({ "panel": "subagents" }))).unwrap();
    assert!(code(said(&mut team.desk, &mut other, command("panel.action", json!({ "agent": "agt_1", "panel": "subagents", "rev": rev, "row": "r1" })))) != ErrorCode::Stale, "it isn't the user's");
    assert_eq!(team.presses(rev, json!({})), Heard::Pending);
    let link = team.link.clone();
    team.desk.hangs_up(&link);
    assert!(matches!(team.desk.answer(&mut team.window), Heard::Finished(_)));
    assert_eq!((team.shown().panels, team.presses(rev, json!({}))), (None, Heard::Refused(ErrorCode::Stale)));
    // It is there again, with a revision that there never was: also with the next core.
    for restarts in [false, true] {
        if restarts {
            team.again(Ends::Killed)
        } else {
            team.link = integration(&mut team.desk, 1, &ABILITIES)
        }
        team.sets("subagents", json!([row("r1", json!({}))])).unwrap();
        assert!(team.rev() > rev && team.presses(rev, json!({})) == Heard::Refused(ErrorCode::Stale));
    }
    // Neither what says that it has no panels takes it away, nor another link of the same agent that has some.
    let mut plain = integration(&mut team.desk, 1, &[IntegrationAbility::Notices]);
    assert_eq!(code(said(&mut team.desk, &mut plain, command("panel.remove", json!({ "panel": "subagents" })))), ErrorCode::Unsupported);
    let mut before = std::mem::replace(&mut team.link, integration(&mut team.desk, 1, &ABILITIES));
    team.sets("subagents", json!([row("r1", json!({}))])).unwrap();
    let rev = team.rev();
    said(&mut team.desk, &mut before, command("panel.remove", json!({ "panel": "subagents" }))).unwrap();
    assert_eq!(team.presses(rev, json!({})), Heard::Pending);
    team.called();
    for _ in 0..2 {
        team.agent("panel.remove", json!({ "panel": "subagents" })).unwrap();
        assert_eq!(team.shown().panels, None);
    }
}

#[test]
pub(crate) fn sixteen_panels_have_two_hundred_rows() {
    let mut team = Team::new();
    let rows = |n: usize| (0..n).map(|n| row(&format!("r{n}"), json!({}))).collect::<Value>();
    team.sets("p0", rows(PANEL_ROWS_MAX + 5)).unwrap();
    let shown = team.shown().panels.unwrap().remove(0).rows;
    assert_eq!((shown.len(), shown.last().unwrap().text.as_str(), shown.last().unwrap().opens), (PANEL_ROWS_MAX + 1, "+5 more", None));
    team.sets("p0", rows(PANEL_ROWS_MAX - 2)).unwrap();
    team.sets("p1", rows(3)).unwrap();
    assert_eq!(team.shown().panels.unwrap()[1].rows.iter().map(|row| row.id.as_str()).collect::<Vec<_>>(), ["r0", "r1", "+more"]);
    // (the row that says how many there are more takes the place of none)
    team.sets("p0", rows(PANEL_ROWS_MAX - 2)).unwrap();
    assert_eq!(team.shown().panels.unwrap()[0].rows.iter().filter(|row| row.id.as_str() != "+more").count(), PANEL_ROWS_MAX - 2);
    assert_eq!(team.shown().panels.unwrap()[0].rows.len(), PANEL_ROWS_MAX - 2);
    for n in 2..PANELS_MAX {
        team.sets(&format!("p{n}"), json!([])).unwrap();
    }
    assert_eq!(code(team.sets("one-more", json!([]))), ErrorCode::QueueFull);
    // They stay in the order in which they came, whatever they are called.
    team.agent("panel.remove", json!({ "panel": "p0" })).unwrap();
    team.sets("another", json!([])).unwrap();
    team.sets("p1", json!([])).unwrap();
    let names: Vec<_> = team.shown().panels.unwrap().iter().map(|it| it.panel.to_string()).collect();
    assert_eq!((names[0].as_str(), names[1].as_str(), names.last().unwrap().as_str()), ("p1", "p2", "another"));
}

#[test]
fn a_row_that_isnt_one_refuses_all_and_a_long_text_is_cut() {
    let mut team = Team::new();
    team.sets("subagents", json!([row("r1", json!({}))])).unwrap();
    let rev = team.rev();
    let action = |id: &str, label: &str| json!({ "id": id, "label": label });
    let bad = [
        json!({ "id": "" }),
        json!({ "id": "a b" }),
        json!({ "id": "+more" }),
        json!({ "id": "r0" }),
        json!({ "id": "x".repeat(65) }),
        json!({ "group": "a b" }),
        json!({ "copy": "x".repeat(161) }),
        json!({ "indent": 3 }),
        json!({ "progress": 101 }),
        json!({ "started": 2, "ended": 1 }),
        json!({ "chips": vec![json!({ "label": "x" }); 7] }),
        json!({ "chips": [{ "label": " " }] }),
        json!({ "actions": [action("a", "A"), action("a", "B")] }),
        json!({ "actions": [action("a", " ")] }),
        json!({ "actions": [action("a b", "A")] }),
        json!({ "actions": (0..7).map(|n| action(&n.to_string(), "A")).collect::<Vec<_>>() }),
        json!({ "details": { "skills": vec!["x"; 9] } }),
        // Whoever presses it, or is asked, wouldn't know of what.
        json!({ "title": null, "text": " ", "actions": null }),
        json!({ "title": " ", "text": "", "opens": null }),
    ];
    for more in bad {
        assert_eq!(code(team.sets("subagents", json!([row("r0", json!({})), row("r1", more.clone())]))), ErrorCode::BadArguments, "{more}");
    }
    // Also where nobody would see it, behind as many as there is room for.
    for last in [row("r0", json!({})), row("last", json!({ "progress": 101 }))] {
        let rows: Value = (0..PANEL_ROWS_MAX).map(|n| row(&format!("r{n}"), json!({}))).chain([last]).collect();
        assert_eq!(code(team.sets("subagents", rows)), ErrorCode::BadArguments);
    }
    assert_eq!((code(team.sets("a b", json!([]))), team.rev()), (ErrorCode::BadArguments, rev), "the one before stays");
    // (one that does nothing keeps two others apart)
    team.sets("gaps", json!([{ "id": "gap", "text": "", "title": "", "actions": [] }])).unwrap();
    team.agent("panel.remove", json!({ "panel": "gaps" })).unwrap();

    // What the agent's programs printed has their last lines, and no secrets. Where that is, only this machine is told.
    let output = (0..40).map(|n| format!("line {n}")).chain(["password=hunter2horse".into()]).collect::<Vec<_>>().join("\n");
    let details = json!({ "task": format!("\u{202e}{}", "é".repeat(5_000)), "output": output, "folder": "/home/ada/docs" });
    team.sets("subagents", json!([row("r1", json!({ "title": "é".repeat(100), "subtitle": "a   b", "details": details }))])).unwrap();
    let copied = |copy: &str| json!([row("r1", json!({ "copy": copy }))]);
    for (copy, is_kept) in [("make  test", true), ("deploy password=hunter2horse", false)] {
        team.sets("copies", copied(copy)).unwrap();
        let kept = team.shown().panels.unwrap()[1].rows[0].copy.clone().unwrap();
        assert_eq!((kept.as_str() == copy, kept.as_str().contains("hunter2horse")), (is_kept, false), "{kept}");
    }
    // (what stands for a secret can be longer than that is)
    team.sets("copies", copied(&format!("auth\":[{}]", "\"1\"".repeat(50)))).unwrap();
    let kept = team.shown().panels.unwrap()[1].rows[0].copy.clone().unwrap();
    assert!(kept.as_str().len() <= 160 && kept.as_str().ends_with('…') && !kept.as_str().contains("\"1\""), "{kept}");
    team.agent("panel.remove", json!({ "panel": "copies" })).unwrap();
    let mut browser = team.desk.browser();
    let mut plugin = team.desk.plugin("looks", deckhand_protocol::plugin::PluginCapability::ALL);
    let row = team.shown().panels.unwrap().remove(0).rows.remove(0);
    let its = row.details.unwrap();
    let (title, task, output) = (row.title.unwrap(), its.task.unwrap(), its.output.unwrap());
    assert!(title.as_str().len() <= 128 && title.as_str().ends_with('…') && task.as_str().len() == 4 << 10, "{title}");
    assert_eq!((row.subtitle.unwrap().as_str(), output.as_str().lines().count(), output.as_str().contains("hunter2horse"), output.as_str().contains("line 39")), ("a b", 15, false, true));
    assert!(its.folder.is_some());
    for (who, sees) in [(&mut browser, true), (&mut plugin, false)] {
        team.desk.watch(who, &[ViewName::Tabs]);
        let details = team.seen_by(who).panels.unwrap().remove(0).rows.remove(0).details;
        assert_eq!(details.map(|it| (it.folder.is_some(), it.output.is_some())), sees.then_some((false, true)));
    }
}
