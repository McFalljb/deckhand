//! Through authenticated worker links, user commands and the views and events that actually leave.
use super::*;
use crate::{
    engine::testing::{Heard, finished, for_script},
    limits::{PLUGIN_EXEC_MS_MAX, PLUGIN_STREAM_MAX},
    sessions,
};
use deckhand_files::program::{Captured, End};
use deckhand_protocol::{
    caller::Caller,
    command::desk::ConfirmAccept,
    id::{AgentId, AskId, ConversationId, SessionId, TabId},
    json::Json,
    message::{ClientMessage, CoreMessage, EventPlace, EventsSubscribe, Happened},
    number::Count,
    plugin::{PluginBar, PluginStyle, StoredValue, StyledConversation, StyledFile, StyledRow, StyledSession},
    text::{Line, Text},
    view::{Mark, ViewName},
    which::OneSession,
};
use serde_json::json;

fn line(s: &str) -> Line {
    Line::cleaned(s)
}
fn connected(d: &mut Desk) -> Someone {
    let host = d.plugin_hosts()[0];
    d.worker(host).unwrap()
}
fn active() -> (Desk, Someone, Someone, Sha256) {
    active_in(Desk::new())
}
fn active_in(desk: Desk) -> (Desk, Someone, Someone, Sha256) {
    with_worker(desk, &A.replace("'display'", "'display','exec','read_state'"))
}
fn with_worker(desk: Desk, manifest: &str) -> (Desk, Someone, Someone, Sha256) {
    let (mut d, mut user, _) = running_in(desk);
    let (fs, root) = disk(&d);
    fs.put(root.path().join("plugin.toml"), manifest);
    fs.put(root.path().join("worker/main.js"), "function check(){} ");
    let hash = reload(&mut d, &mut user).plugins[0].package;
    ask(&mut d, &mut user, approve(hash)).unwrap();
    let worker = connected(&mut d);
    d.does(|cx| crate::launch::users_environment(cx, [("SHELL".into(), "/bin/sh".into())].into()));
    (d, user, worker, hash)
}
fn action(hash: Sha256) -> PluginAction {
    PluginAction { plugin: id(), package: hash, generation: None, action: line("check"), args: None, session: None }
}
fn gesture(d: &mut Desk, user: &mut Someone, worker: &mut Someone, hash: Sha256) {
    let call = PluginAction { generation: private(d).about.generation, ..action(hash) };
    ask(d, user, call).unwrap();
    assert!(d.hears(worker).iter().any(|e| matches!(e,CoreMessage::Event(it) if matches!(it.what,Happened::PluginAction(_)))));
}
fn value(s: &str) -> StoredValue {
    StoredValue::new(Json::of(&s).unwrap()).unwrap()
}
fn write(key: &str, s: &str) -> PluginStore {
    PluginStore { set: Some([(key.into(), Some(value(s)))].into()), get: None }
}
fn read() -> PluginStore {
    PluginStore { set: None, get: None }
}
fn disable() -> PluginDisable {
    PluginDisable { which: OrAll::All(Everything { all: Yes }) }
}
fn all<T>() -> OrAll<T> {
    OrAll::All(Everything { all: Yes })
}
fn bar(text: &str) -> PluginBarSet {
    PluginBarSet { bar: PluginBar { id: line("note"), text: line(text), on: all(), tone: None, action: None } }
}
fn style(path: &str) -> PluginStyleSet {
    PluginStyleSet { style: PluginStyle { on: StyledRow::File(StyledFile { path: path.into() }), color: None, icon: None, order: Some(i32::MAX), hidden: Some(true) } }
}
fn private(d: &Desk) -> deckhand_protocol::view::PluginView {
    crate::plugins::plugins(&crate::views::See { model: d.model(), who: &Caller::UserHere {}, client: None }).unwrap().0.remove(&id()).unwrap()
}

#[test]
pub(crate) fn surface_bounds() {
    let (mut d, _, mut worker, _) = active();
    d.does(|cx| {
        for n in 1..=4 {
            sessions::put(cx, TabId::here(80 + n), SessionId::here(n), "shell", None);
        }
    });
    let for_session = |n, s: &str| {
        let mut set = bar(s);
        set.bar.on = OrAll::This(OneSession { session: SessionId::here(n) });
        set
    };
    for n in 1..=4 {
        ask(&mut d, &mut worker, for_session(n, &"é".repeat(80))).unwrap();
    }
    assert_eq!(ask(&mut d, &mut worker, bar("overflow")), Err(ErrorCode::TooLarge));
    assert!(ask(&mut d, &mut worker, for_session(1, &"x".repeat(161))).is_err());
    ask(&mut d, &mut worker, for_session(1, "a\u{202e}\u{200d}b")).unwrap();
    for n in 0..128 {
        ask(&mut d, &mut worker, style(&format!("/{n}"))).unwrap();
    }
    assert_eq!(ask(&mut d, &mut worker, style("/128")), Err(ErrorCode::TooLarge));
    let mut replace = style("/1");
    replace.style.order = Some(i32::MIN);
    ask(&mut d, &mut worker, replace).unwrap();
    let shown = private(&d).shown;
    assert_eq!((shown.bars.len(), shown.bars.last().unwrap().text.as_str()), (4, "ab"));
    assert_eq!((shown.styles.len(), shown.styles[0].order, shown.styles.last().unwrap().order), (128, Some(1000), Some(-1000)));
    assert!(shown.styles.iter().all(|s| s.hidden == Some(false)));
}
#[test]
fn style_values_and_clear() {
    let (mut d, _, mut worker, _) = active();
    let mut set = style("/file");
    set.style.icon = Some(line("éééé"));
    for color in ["accent", "waiting", "error", "muted", "success", "#12abCD"] {
        set.style.color = Some(line(color));
        ask(&mut d, &mut worker, set.clone()).unwrap();
    }
    let kept = private(&d).shown.styles;
    assert_eq!((&kept[0].color, &kept[0].icon), (&set.style.color, &set.style.icon));
    let invalid = ["javascript:alert(1)", "worker", "#12345", "#12345g", "#1234567"].map(|bad| {
        set.style.color = Some(line(bad));
        ask(&mut d, &mut worker, set.clone()).err()
    });
    set.style.color = None;
    set.style.icon = Some(line("ééééx"));
    let long_icon = ask(&mut d, &mut worker, set).err();
    assert_eq!((invalid, long_icon), ([Some(ErrorCode::BadArguments); 5], Some(ErrorCode::BadArguments)));
    assert_eq!(private(&d).shown.styles, kept);
    ask(&mut d, &mut worker, PluginStyleClear { which: all() }).unwrap();
    assert!(private(&d).shown.styles.is_empty());
}
#[test]
fn owners_never_remove_one_another_and_agents_leave() {
    let (mut d, mut user, mut worker, _) = active();
    level(&mut d, &mut user, Level::Free);
    for n in 1..=2 {
        d.may(n, Level::Free, Some(deckhand_protocol::policy::Reach::AllLocal));
    }
    let mut a = d.program(crate::engine::testing::for_agent(1));
    let mut b = d.program(crate::engine::testing::for_agent(2));
    let mut script = d.program(for_script());
    d.watch(&mut user, &[ViewName::Desk, ViewName::Plugins]);
    for (who, name, color) in [(&mut worker, "worker", "accent"), (&mut a, "first", "waiting"), (&mut b, "second", "error"), (&mut script, "script", "muted")] {
        ask(&mut d, who, bar(name)).unwrap();
        let mut s = style("/file");
        s.style.color = Some(line(color));
        if name == "worker" {
            s.style.icon = Some(line("star"));
        }
        ask(&mut d, who, s).unwrap();
    }
    d.hears(&mut user);
    let desk = user.views.views().desk.as_ref().unwrap();
    assert_eq!(desk.surfaces.as_ref().unwrap().len(), 3);
    let merged = &desk.styles.as_ref().unwrap()[0];
    assert_eq!((&merged.icon, &merged.color), (&Some(line("star")), &Some(line("muted"))));
    assert_eq!(private(&d).shown.bars[0].text.as_str(), "worker");
    let mut another = d.program(for_script());
    ask(&mut d, &mut another, PluginBarRemove { bar: line("note"), on: all() }).unwrap();
    ask(&mut d, &mut another, PluginStyleClear { which: all() }).unwrap();
    d.does(|cx| cx.tell(crate::activity::News::Gone(AgentId::here(1))));
    d.hears(&mut user);
    let surfaces = user.views.views().desk.as_ref().unwrap().surfaces.as_ref().unwrap();
    assert_eq!(surfaces.len(), 1);
    assert_eq!(surfaces.iter().flat_map(|s| &s.shown.bars).map(|b| b.text.as_str()).collect::<Vec<_>>(), ["second"]);
    assert_eq!(surfaces.iter().map(|s| s.shown.styles.len()).sum::<usize>(), 1);
    ask(&mut d, &mut user, disable()).unwrap();
    assert!(private(&d).shown.bars.is_empty() && private(&d).shown.styles.is_empty());
}
#[test]
fn hide_is_decided_when_the_row_is_drawn() {
    let (mut d, mut user, mut worker, _) = active();
    let session = SessionId::here(1);
    d.does(|cx| sessions::put(cx, TabId::here(90), session, "shell", None));
    let mut s = style("/ignored");
    s.style.on = StyledRow::Session(StyledSession { session });
    ask(&mut d, &mut worker, s).unwrap();
    assert!(ask(&mut d, &mut worker, PluginAllowHideRows { on: true }).is_err());
    assert!(!d.model()[Plugins].settings().hide);
    for on in [false, true, false] {
        ask(&mut d, &mut user, PluginAllowHideRows { on }).unwrap();
        let see = crate::views::See { model: d.model(), who: &Caller::UserHere {}, client: None };
        for mark in [Mark::Quiet, Mark::Waiting, Mark::Question, Mark::Error] {
            let mut rows = sessions::sessions(&see).unwrap();
            rows.0.get_mut(&session).unwrap().mark = mark;
            crate::plugins::in_sessions(&see, &mut rows);
            assert_eq!(rows.0[&session].hidden, on && mark == Mark::Quiet);
        }
    }
}
#[test]
pub(crate) fn store_bounds() {
    let (mut d, _, mut worker, _) = active();
    let fill = PluginStore { set: Some((0..256).map(|i| (i.to_string(), Some(value("a")))).collect()), get: None };
    assert_eq!(ask(&mut d, &mut worker, fill).unwrap().values.len(), 256);
    let max = &"a".repeat((64 << 10) - 2);
    for i in 0..3 {
        ask(&mut d, &mut worker, write(&i.to_string(), max)).unwrap();
    }
    let before = ask(&mut d, &mut worker, read()).unwrap();
    for bad in [write("new", "b"), write("0", &format!("{max}b")), write("3", max)] {
        assert_eq!(ask(&mut d, &mut worker, bad), Err(ErrorCode::TooLarge));
        assert_eq!(ask(&mut d, &mut worker, read()).unwrap(), before);
    }
    let remove = PluginStore { get: Some(vec!["5".into()]), set: Some([("0".into(), None)].into()) };
    assert_eq!(ask(&mut d, &mut worker, remove).unwrap().values, [("5".into(), value("a"))].into());
}
fn listen(d: &mut Desk, who: &Someone, since: Option<EventPlace>) {
    d.says(who, &ClientMessage::EventsSubscribe(EventsSubscribe { only: None, session: None, project: None, harness: None, since }));
}
#[test]
fn store_canary_only_in_user_views_and_survives_restart() {
    let (mut d, mut user, mut worker, _) = active();
    d.may(1, Level::Free, Some(deckhand_protocol::policy::Reach::AllLocal));
    let mut agent = d.program(crate::engine::testing::for_agent(1));
    listen(&mut d, &agent, None);
    let canary = "never-in-agent-output";
    ask(&mut d, &mut worker, write("secret", canary)).unwrap();
    let mut browser = d.browser();
    d.watch(&mut user, &[ViewName::Plugins]);
    d.watch(&mut browser, &[ViewName::Plugins]);
    let row = |who: &Someone| who.views.views().plugins.as_ref().unwrap().0[&id()].clone();
    assert_eq!(row(&user).data.0["secret"], value(canary));
    assert_eq!(row(&browser).about, row(&user).about);
    assert!(row(&browser).data.0.is_empty());
    ask(&mut d, &mut worker, write("other", "second")).unwrap();
    ask(&mut d, &mut worker, bar("status")).unwrap();
    d.hears(&mut user);
    d.hears(&mut browser);
    assert_eq!(row(&user).data.0.len(), 2);
    assert_eq!(row(&user).data.0["secret"], value(canary));
    assert_eq!(row(&browser).shown.bars[0].text, line("status"));
    assert!(row(&browser).data.0.is_empty());
    d.asks(&mut agent, deckhand_protocol::command::desk::StateGet { select: None, after: None });
    d.asks(
        &mut agent,
        deckhand_protocol::command::library::MemorySearch {
            words: Some("never".parse().unwrap()),
            only: None,
            project: None,
            since: None,
            harness: None,
            model: None,
            errors: None,
            after: None,
            limit: None,
        },
    );
    rests(&mut d);
    d.asks(&mut agent, PluginList {});
    d.asks(&mut agent, read());
    let messages = d.hears(&mut agent);
    assert!(messages.iter().any(|event| matches!(event, CoreMessage::Event(_))));
    assert!(!format!("{messages:?}").contains(canary));
    assert!(!d.there.0.borrow().happened.join("").contains(canary));
    assert!(!d.there.0.borrow().notes.join("").contains(canary));
    assert!(crate::plugins::plugins(&crate::views::See { model: d.model(), who: &agent.welcome.caller, client: None }).is_none());
    d.restart(Ends::Killed);
    rests(&mut d);
    let mut user = d.window();
    d.watch(&mut user, &[ViewName::Plugins]);
    assert_eq!(user.views.views().plugins.as_ref().unwrap().0[&id()].data.0["secret"], value(canary));
}
#[test]
fn unread_approval_with_saved_data_pauses_plugins() {
    let (mut d, _, _, _) = active();
    assert!(d.model()[Plugins].data.get(&id()).unwrap().saved.is_some());
    assert!(d.there.0.borrow_mut().store.insert(("plugins".into(), "\"sample\"".into()), "{}".into()).is_some());
    d.restart(Ends::Killed);
    rests(&mut d);
    assert!(d.model()[Plugins].settings().paused);
    assert!(d.model()[Plugins].data.get(&id()).unwrap().saved.is_some());
    assert!(d.plugin_hosts().is_empty());
}
#[test]
fn switch_snapshots_the_last_write_and_restore_consent_expires() {
    let (mut d, mut user, mut worker, first) = active();
    ask(&mut d, &mut worker, write("key", "early")).unwrap();
    let (fs, root) = disk(&d);
    fs.put(root.path().join("worker/main.js"), "newVersion()");
    let second = reload(&mut d, &mut user).plugins[0].package;
    d.asks(&mut user, approve(second));
    assert_eq!(d.answer(&mut user), Heard::Pending);
    d.asks(&mut worker, write("key", "last"));
    d.reply::<PluginStore>(&mut worker);
    rests(&mut d);
    assert_eq!(d.answer(&mut user), finished(Heard::Done));
    let mut b = connected(&mut d);
    ask(&mut d, &mut b, write("key", "new")).unwrap();
    let restore = PluginRevert { plugin: id(), restore_data: Some(true) };
    d.asks(&mut user, restore);
    let Heard::Asks(question, _, Some(token)) = d.answer(&mut user) else { panic!("consent required") };
    ask(&mut d, &mut b, write("key", "later")).unwrap();
    d.asks(&mut user, ConfirmAccept { ask: question, token });
    rests(&mut d);
    d.hears(&mut user);
    assert_eq!(current(d.model(), &id()).unwrap().package, second);
    assert_eq!(private(&d).data.0["key"], value("later"));
    let (question, _, token) = d.question(&mut user).expect("a fresh question for the changed data");
    d.asks(&mut user, ConfirmAccept { ask: question, token });
    rests(&mut d);
    d.hears(&mut user);
    let view = private(&d);
    assert_eq!((view.about.approved, view.about.state, view.data.0["key"].clone()), (Some(first), PluginState::Disabled, value("last")));
    d.restart(Ends::Killed);
    rests(&mut d);
    assert_eq!(private(&d).data.0["key"], value("last"));
}
fn prompt() -> PluginPrompt {
    PluginPrompt { question: line("Proceed?"), kind: PromptKind::Confirm, items: None, placeholder: None, timeout_ms: None }
}
fn open_question(d: &mut Desk, user: &mut Someone, worker: &mut Someone, p: PluginPrompt) -> AskId {
    d.asks(worker, p);
    assert_eq!(d.answer(worker), Heard::Pending);
    d.hears(user);
    let table = &user.views.views().confirmations.as_ref().unwrap().0;
    assert_eq!(table.len(), 1);
    *table.keys().next().unwrap()
}
fn yes(prompt: AskId) -> PluginPromptReply {
    PluginPromptReply { prompt, accepted: true, value: None }
}
#[test]
pub(crate) fn prompt_bounds() {
    let (mut d, mut user, mut worker, hash) = active();
    assert_eq!(ask(&mut d, &mut worker, prompt()), Err(ErrorCode::NotNow));
    gesture(&mut d, &mut user, &mut worker, hash);
    let choice = |n| PluginPrompt { kind: PromptKind::Choice, items: Some(vec![line("yes"); n]), timeout_ms: Some(90_000), ..prompt() };
    for n in [0, 65] {
        assert_eq!(ask(&mut d, &mut worker, choice(n)), Err(ErrorCode::BadArguments));
    }
    let old = open_question(&mut d, &mut user, &mut worker, choice(64));
    assert_eq!(ask(&mut d, &mut worker, prompt()), Err(ErrorCode::Busy));
    d.later(Duration::from_secs(59));
    assert!(d.hears(&mut worker).is_empty());
    d.later(Duration::from_secs(1));
    assert_eq!(d.answer(&mut worker), finished(Heard::Refused(ErrorCode::Timeout)));
    ask(&mut d, &mut worker, write("key", "unrelated")).unwrap();
    ask(&mut d, &mut worker, action(hash)).unwrap();
    assert_eq!(ask(&mut d, &mut worker, prompt()), Err(ErrorCode::NotNow));
    gesture(&mut d, &mut user, &mut worker, hash);
    let new = open_question(&mut d, &mut user, &mut worker, prompt());
    assert_ne!(new, old);
    assert_eq!(ask(&mut d, &mut user, yes(old)), Err(ErrorCode::Stale));
    ask(&mut d, &mut user, PluginPromptReply { accepted: false, ..yes(new) }).unwrap();
    let CoreMessage::Finished(answer) = d.hears(&mut worker).remove(0) else { panic!() };
    assert!(!answer.answer.read::<PluginPrompt>().unwrap().accepted);
    assert_eq!(ask(&mut d, &mut user, yes(new)), Err(ErrorCode::Stale));
    let q = open_question(&mut d, &mut user, &mut worker, prompt());
    d.later(Duration::from_secs(30));
    assert_eq!(d.answer(&mut worker), finished(Heard::Refused(ErrorCode::Timeout)));
    assert_eq!(ask(&mut d, &mut user, yes(q)), Err(ErrorCode::Stale));
}
#[test]
fn window_replacement_and_disable_retire_only_the_old_question() {
    let (mut d, mut user, mut worker, hash) = active();
    gesture(&mut d, &mut user, &mut worker, hash);
    let q = open_question(&mut d, &mut user, &mut worker, prompt());
    let mut new = d.window();
    assert_eq!(d.answer(&mut worker), finished(Heard::Refused(ErrorCode::NoWindow)));
    assert_eq!(ask(&mut d, &mut new, yes(q)), Err(ErrorCode::Stale));
    gesture(&mut d, &mut new, &mut worker, hash);
    let q = open_question(&mut d, &mut new, &mut worker, prompt());
    ask(&mut d, &mut new, yes(q)).unwrap();
    let CoreMessage::Finished(answer) = d.hears(&mut worker).remove(0) else { panic!() };
    assert!(answer.answer.read::<PluginPrompt>().unwrap().accepted);
    let q = open_question(&mut d, &mut new, &mut worker, prompt());
    ask(&mut d, &mut new, disable()).unwrap();
    assert_eq!(ask(&mut d, &mut new, yes(q)), Err(ErrorCode::Stale));
    assert!(new.views.views().confirmations.as_ref().unwrap().0.is_empty());
}
fn register() -> PluginRegisterAction {
    PluginRegisterAction { action: line("dynamic"), title: line("Another"), subtitle: None }
}
fn report(bad: bool) -> PluginReport {
    PluginReport { panel: None, ended: if bad { PluginRunEnd::Failed(RunFailed { during: PluginRun::Handler, error: Text::new("error").unwrap() }) } else { PluginRunEnd::Well(WentWell {}) } }
}
#[test]
pub(crate) fn strikes() {
    let (mut d, mut user, mut worker, hash) = active();
    ask(&mut d, &mut worker, register()).unwrap();
    ask(&mut d, &mut worker, report(false)).unwrap();
    assert!(private(&d).about.used.is_none());
    gesture(&mut d, &mut user, &mut worker, hash);
    ask(&mut d, &mut worker, bar("shown")).unwrap();
    assert_eq!(private(&d).about.used.unwrap().runs.get(), 2);
    for bad in [true, true, false, true, true] {
        ask(&mut d, &mut worker, report(bad)).unwrap();
    }
    let before = private(&d).about;
    assert_eq!((before.state, before.errors), (PluginState::Running, 4));
    d.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "full"));
    d.asks(&mut worker, report(true));
    let view = private(&d);
    assert_eq!((view.about.state, view.about.errors, view.about.last_error), (PluginState::Quarantined, 5, Some(line("error"))));
    assert_eq!(view.about.used.unwrap().errors.get(), 5);
    assert!(d.caller(&worker).is_none() && view.shown.bars.is_empty() && view.shown.actions.is_empty() && d.plugin_hosts().is_empty());
    d.there.0.borrow_mut().trouble = None;
    d.later(Duration::from_secs(6));
    assert!(ask(&mut d, &mut user, report(false)).is_err());
}
fn launching() -> Desk {
    let (mut d, mut user, _) = running();
    let (fs, root) = disk(&d);
    fs.put(root.path().join("worker/main.js"), "function check(){} ");
    let hash = reload(&mut d, &mut user).plugins[0].package;
    d.asks(&mut user, approve(hash));
    d.works("Publish");
    d.later(Duration::ZERO);
    assert!(d.is_at_work("Launch"));
    d
}
#[test]
fn disk_full_during_launch_retries_without_a_hold() {
    let mut d = launching();
    d.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "full"));
    d.works("Launch");
    assert!(d.model().engine.not_saved().is_some());
    assert!(d.model()[Plugins].starting.get(&id()).is_none());
    assert!(d.plugin_hosts().is_empty());
    assert_eq!(private(&d).about.state, PluginState::Running);
    d.there.0.borrow_mut().trouble = None;
    d.later(Duration::from_secs(5));
    rests(&mut d);
    connected(&mut d);
}
fn refuse_job(d: &mut Desk, why: Refusal) {
    assert_eq!(d.there.0.borrow().jobs.len(), 1);
    let slot = d.there.0.borrow_mut().jobs.pop_first().unwrap().0;
    d.turn(crate::engine::io::Event::Done { slot, made: Err(why) });
}
#[test]
fn a_busy_launch_retries_but_a_changed_package_does_not() {
    let mut d = launching();
    refuse_job(&mut d, Refusal::new(ErrorCode::Busy, "busy"));
    assert_eq!(private(&d).about.state, PluginState::Running);
    // Transient launch failure must back off rather than spin at 0 ms.
    d.later(Duration::ZERO);
    assert!(!d.is_at_work("Launch"));
    d.later(Duration::from_secs(5));
    assert!(d.is_at_work("Launch"));
    let at = package::copy(d.model().engine.data(), &id(), private(&d).about.package).unwrap();
    disk(&d).0.put(at.path().join("worker/main.js"), "changed()");
    d.works("Launch");
    assert_eq!(private(&d).about.state, PluginState::Broken);
    assert!(d.plugin_hosts().is_empty());
}
#[test]
fn program_failed_during_launch_and_configure_backs_off() {
    let mut d = launching();
    refuse_job(&mut d, Refusal::new(ErrorCode::ProgramFailed, "spawn failed"));
    assert_eq!(private(&d).about.state, PluginState::Running);
    d.later(Duration::ZERO);
    assert!(!d.is_at_work("Launch"), "launch failure must wait for retry cooldown");
    d.later(Duration::from_secs(4));
    assert!(!d.is_at_work("Launch"));
    d.later(Duration::from_secs(1));
    assert!(d.is_at_work("Launch"));

    // Launch succeeds, then Configure fails with ProgramFailed: host retires and retries only after 5 s.
    d.works("Launch");
    assert!(d.is_at_work("Configure"));
    refuse_job(&mut d, Refusal::new(ErrorCode::ProgramFailed, "broken pipe"));
    assert!(d.plugin_hosts().is_empty());
    d.later(Duration::ZERO);
    assert!(!d.is_at_work("Launch"), "configure failure must wait for retry cooldown");
    d.later(Duration::from_secs(5));
    assert!(d.is_at_work("Launch"));
    rests(&mut d);
    connected(&mut d);
}
#[test]
fn disk_full_during_configure_retires_the_unconfigured_host() {
    let mut d = launching();
    d.works("Launch");
    assert!(d.is_at_work("Configure"));
    let host = d.plugin_hosts()[0];
    let credential = d.model()[Plugins].hosts.get(&id()).unwrap().credential;
    let full = Refusal::new(ErrorCode::DiskFull, "full");
    d.there.0.borrow_mut().trouble = Some(full.clone());
    // The job ends before writing settings, while the disk also refuses the cleanup.
    refuse_job(&mut d, full);
    assert!(d.model()[Plugins].hosts.get(&id()).is_none());
    assert!(crate::engine::tokens::get(d.model(), &credential).is_none());
    assert!(d.plugin_hosts().is_empty());
    d.there.0.borrow_mut().trouble = None;
    d.later(Duration::from_secs(5));
    rests(&mut d);
    assert_ne!(d.plugin_hosts()[0], host);
    connected(&mut d);
}
#[test]
fn handoff_revokes_before_start_and_unreported_end_is_not_a_strike() {
    let (mut d, mut user, mut worker, hash) = active();
    let a = d.plugin_hosts()[0];
    ask(&mut d, &mut worker, register()).unwrap();
    d.asks(&mut user, approve(hash));
    d.works("Publish");
    assert_eq!(d.plugin_hosts(), [a]);
    assert!(d.caller(&worker).is_none());
    assert!(d.worker(a).is_err());
    rests(&mut d);
    d.hears(&mut user);
    let b = d.plugin_hosts()[0];
    assert_ne!(a, b);
    assert_eq!(d.plugin_hosts().len(), 1);
    let mut next = d.worker(b).unwrap();
    assert!(private(&d).about.actions.is_none());
    ask(&mut d, &mut next, report(true)).unwrap();
    d.there.0.borrow_mut().runs.remove(&b);
    d.later(Duration::from_secs(5));
    rests(&mut d);
    assert_eq!(private(&d).about.errors, 1);
    let c = d.plugin_hosts()[0];
    assert_ne!(b, c);
    assert!(d.worker(c).is_ok());
}
#[test]
fn actions_only_resolve_visible_projects_with_read_state() {
    for reads in [false, true] {
        let (mut desk, _, _, _, hidden, _) = sessions::proofs::running_install();
        let [project] = crate::workspace::testing::projects(&mut desk, ["/work"]);
        let (mut d, _, mut worker, hash) = if reads { active_in(desk) } else { with_worker(desk, A) };
        let mut observer = connected(&mut d);
        let session = SessionId::here(800);
        d.does(|cx| {
            sessions::put(cx, TabId::here(810), session, "shell", None);
            sessions::works_in(cx, session, crate::workspace::OpenIn { folder: Folder::new("/work").unwrap(), project: Some(project), alone: false });
        });
        let call = |session| PluginAction { session: Some(session), ..action(hash) };
        ask(&mut d, &mut worker, call(session)).unwrap();
        let events = d.hears(&mut observer);
        let event = events
            .iter()
            .find_map(|msg| match msg {
                CoreMessage::Event(e) if let Happened::PluginAction(a) = &e.what => Some(a),
                _ => None,
            })
            .unwrap();
        let refused = ask(&mut d, &mut worker, call(hidden)).err();
        assert_eq!((event.session, event.project, refused), (Some(session), reads.then_some(project), Some(ErrorCode::NotFound)));
        assert!(!d.hears(&mut observer).iter().any(|msg| matches!(msg, CoreMessage::Event(e) if matches!(&e.what, Happened::PluginAction(_)))));
    }
}
#[test]
fn conversation_style_cannot_hide_an_invisible_session() {
    let (desk, _, _, _, hidden, _) = sessions::proofs::running_install();
    let (mut d, mut user, mut worker, _) = with_worker(desk, A);
    let visible = SessionId::here(800);
    d.does(|cx| sessions::put(cx, TabId::here(810), visible, "shell", None));
    ask(&mut d, &mut user, PluginAllowHideRows { on: true }).unwrap();
    let conversation = ConversationId::named("one").unwrap();
    let mut set = style("/ignored");
    set.style.on = StyledRow::Conversation(StyledConversation { conversation: conversation.clone() });
    ask(&mut d, &mut worker, set).unwrap();
    let see = crate::views::See { model: d.model(), who: &Caller::UserHere {}, client: None };
    // The conversation can become known after the style was set.
    for session in [visible, hidden] {
        let mut rows = sessions::sessions(&see).unwrap();
        rows.0.get_mut(&session).unwrap().conversation = Some(conversation.clone());
        crate::plugins::in_sessions(&see, &mut rows);
        assert_eq!(rows.0[&session].hidden, session == visible);
    }
}
#[test]
fn action_arguments_are_private_and_only_registered_actions_dispatch() {
    let (mut d, mut user, mut worker, hash) = active();
    let args = Json::of(&json!({"sensitive":"only-for-that-worker"})).unwrap();
    let mut call = PluginAction { generation: private(&d).about.generation, action: line("dynamic"), args: Some(args.clone()), ..action(hash) };
    assert_eq!(ask(&mut d, &mut user, call.clone()), Err(ErrorCode::NotFound));
    ask(&mut d, &mut worker, register()).unwrap();
    ask(&mut d, &mut user, call.clone()).unwrap();
    assert!(d.hears(&mut worker).iter().any(|e| matches!(e,CoreMessage::Event(it) if matches!(&it.what,Happened::PluginAction(a) if a.args.as_ref()==Some(&args)))));
    assert!(!d.there.0.borrow().happened.join("").contains("only-for-that-worker"));
    call.package = Sha256([4; 32]);
    assert_eq!(ask(&mut d, &mut user, call), Err(ErrorCode::Stale));
    assert_eq!(ask(&mut d, &mut user, PluginOpen { plugin: id() }).unwrap().opened, PluginOpened::Action);
    ask(&mut d, &mut user, disable()).unwrap();
    let details = ask(&mut d, &mut user, PluginOpen { plugin: id() }).unwrap();
    assert_eq!(details.opened, PluginOpened::Details);
    assert!(details.note.is_some());
}
#[test]
fn cards_reuse_pending_loopback_tabs() {
    for valid in ["http://localhost:1024", "https://[::1]:65535/ok", "http://127.0.0.1:8123?q=1"] {
        assert!(manifest::open(&format!("url:{valid}")));
    }
    for invalid in [
        "http://localhost:1023",
        "http://localhost:65536",
        "http://127.0.0.1:08080",
        "http://127.1:8080",
        "HTTP://localhost:8080",
        concat!("https://localhost:8080", "@evil.com"),
        "http://[::2]:8080",
        concat!("http://localhost:8080\\", "@bad"),
    ] {
        assert!(!manifest::open(&format!("url:{invalid}")));
    }
    let (mut d, mut user, _) = running();
    d.does(|cx| sessions::put(cx, TabId::here(90), SessionId::here(1), "sh", None));
    let (fs, root) = disk(&d);
    fs.put(root.path().join("plugin.toml"), A.replace("action:check", "url:http://localhost:1024"));
    let hash = reload(&mut d, &mut user).plugins[0].package;
    ask(&mut d, &mut user, approve(hash)).unwrap();
    ask(&mut d, &mut user, deckhand_protocol::command::desk::SessionFocus { session: SessionId::here(1) }).unwrap();
    d.watch(&mut user, &[ViewName::Tabs]);
    let first = ask(&mut d, &mut user, PluginOpen { plugin: id() }).unwrap();
    let second = ask(&mut d, &mut user, PluginOpen { plugin: id() }).unwrap();
    assert_eq!(first, second);
    assert_eq!(first.opened, PluginOpened::Page);
    let page = json!({ "url":"http://localhost:1024/", "loading":true, "page":"open", "private_page":false, "per_cent_zoom":100 });
    let what = json!({"kind":"page", "tab":first.tab.unwrap(), "number":1, "document":1, "title":"Untrusted page", "page":page});
    d.says(&user, &ClientMessage::TabReport(serde_json::from_value(json!({"what":what})).unwrap()));
    ask(&mut d, &mut user, deckhand_protocol::command::desk::TabFocus { tab: TabId::here(90) }).unwrap();
    let focused = |d: &Desk| sessions::desk(&crate::views::See { model: d.model(), who: &Caller::UserHere {}, client: None }).unwrap().tab;
    assert_eq!(focused(&d), Some(TabId::here(90)));
    assert_eq!(first, ask(&mut d, &mut user, PluginOpen { plugin: id() }).unwrap());
    assert_eq!(focused(&d), first.tab);
    let row = &user.views.views().tabs.as_ref().unwrap().0[&first.tab.unwrap()];
    assert_eq!(row.opened_by_plugin, Some(id()));
    assert_eq!(row.title, line("sample"));
}
fn exec() -> PluginExec {
    PluginExec { command: ExecCommand::Argv(ExecArgv { argv: vec!["example".into()] }), stdin: None, env: None, timeout_ms: None, folder: None }
}
fn captured(end: End, s: &str) -> Result<Captured, Refusal> {
    Ok(Captured { end, out: s.as_bytes().to_vec(), err: b"diagnostic\x01".to_vec(), cut: false })
}
#[test]
pub(crate) fn exec_bounds() {
    let (mut d, mut user, mut worker, _) = active();
    let mut ids = vec![];
    for n in 0..68 {
        d.asks(&mut worker, exec());
        let reply = d.reply::<PluginExec>(&mut worker);
        assert_eq!(reply.state, if n < 4 { ExecState::Running } else { ExecState::Queued });
        ids.push(reply.exec);
    }
    d.asks(&mut worker, exec());
    assert_eq!(d.answer(&mut worker), Heard::Refused(ErrorCode::QueueFull));
    d.later(Duration::ZERO);
    assert_eq!(d.there.0.borrow().jobs.len(), 4);
    d.asks(&mut worker, PluginExecCancel { exec: ids[67] });
    d.hears(&mut worker);
    d.asks(&mut worker, PluginExecStatus { exec: ids[67] });
    assert_eq!(d.reply::<PluginExecStatus>(&mut worker).cancelled, Some(true));
    d.there.0.borrow_mut().captures.extend((0..67).map(|_| captured(End::Code(0), "ok")));
    d.asks(&mut worker, PluginExecCancel { exec: ids[0] });
    assert!(!d.there.0.borrow().cancelled.is_empty());
    rests(&mut d);
    d.hears(&mut worker);
    let mut kept = vec![];
    for exec in ids {
        if ask(&mut d, &mut worker, PluginExecStatus { exec }).is_ok() {
            kept.push(exec);
        }
    }
    assert_eq!(kept.len(), 8);
    d.later(Duration::from_secs(599));
    assert!(ask(&mut d, &mut worker, PluginExecStatus { exec: kept[0] }).is_ok());
    d.later(Duration::from_secs(1));
    assert_eq!(ask(&mut d, &mut worker, PluginExecStatus { exec: kept[0] }), Err(ErrorCode::NotFound));
    d.asks(&mut worker, exec());
    d.reply::<PluginExec>(&mut worker);
    d.later(Duration::ZERO);
    d.asks(&mut user, disable());
    d.reply::<PluginDisable>(&mut user);
    assert!(!d.there.0.borrow().cancelled.is_empty());
    assert!(!crate::plugins::exec::awake(d.model()));
}
#[test]
pub(crate) fn exec_streams() {
    use deckhand_protocol::text::HostPath;
    let tmp = tempfile::tempdir().unwrap();
    let mut setup = crate::engine::testing::setup();
    setup.home = Folder::new(tmp.path().to_str().unwrap()).unwrap();
    let (mut d, _, mut worker, _) = active_in(Desk::of(setup, &crate::engine::testing::ALL));
    d.there.0.borrow_mut().small = Some((4 << 20, 64 << 10));
    let slow = connected(&mut d);
    d.there.0.borrow_mut().machine = Some((tmp.path().into(), Default::default()));
    let mut request = PluginExec { timeout_ms: Count::new(PLUGIN_EXEC_MS_MAX + 1), ..exec() };
    request.env = Some([("X".repeat(129), "a".into())].into());
    assert_eq!(ask(&mut d, &mut worker, request.clone()), Err(ErrorCode::BadArguments));
    request.env = Some((0..65).map(|n| (format!("N{n}"), String::new())).collect());
    assert_eq!(ask(&mut d, &mut worker, request.clone()), Err(ErrorCode::BadArguments));
    std::os::unix::fs::symlink("/bin/sh", tmp.path().join("only_here")).unwrap();
    request.env = Some((0..63).map(|n| (format!("N{n}"), String::new())).chain([("PATH".into(), format!("{}:/bin:/usr/bin", tmp.path().display()))]).collect());
    request.command = ExecCommand::Argv(ExecArgv { argv: vec!["only_here".into(), "-c".into(), "test -e ./only_here && cat; head -c 1100000 /dev/zero; head -c 1100000 /dev/zero >&2".into()] });
    request.stdin = Some(Text::new("from stdin").unwrap());
    let id = ask(&mut d, &mut worker, request).unwrap().exec;
    // Escaping both full streams is larger than the replay ring. The worker can recover by status.
    let since = EventPlace { epoch: worker.welcome.core.epoch, seq: Count::default() };
    listen(&mut d, &worker, Some(since));
    assert!(d.hears(&mut worker).iter().any(|e| matches!(e, CoreMessage::Missed(_))));
    let status = ask(&mut d, &mut worker, PluginExecStatus { exec: id }).unwrap();
    let out = status.stdout.unwrap();
    assert!(out.starts_with("from stdin"));
    assert_eq!((out.len(), status.stderr.unwrap().len(), status.truncated), (PLUGIN_STREAM_MAX, PLUGIN_STREAM_MAX, Some(true)));
    let mut invalid = exec();
    invalid.folder = Some(HostPath::new(tmp.path().join("missing").to_str().unwrap()).unwrap());
    invalid.command = ExecCommand::Shell(ExecShell { line: Text::new("true").unwrap() });
    d.asks(&mut worker, invalid);
    let id = d.reply::<PluginExec>(&mut worker).exec;
    rests(&mut d);
    d.hears(&mut worker);
    assert_eq!(ask(&mut d, &mut worker, PluginExecStatus { exec: id }).unwrap().refusal.unwrap().code(), ErrorCode::NotFound);
    assert!(d.there.0.borrow().dropped.contains(&slow.link));
}
#[test]
fn replay_and_status_follow_the_issuing_credential_not_the_plugin_name() {
    let (mut d, mut user, mut worker, hash) = active();
    let canary = "private-exec-output";
    d.there.0.borrow_mut().captures.push_back(captured(End::TimeUp, canary));
    d.asks(&mut worker, exec());
    let exec = d.reply::<PluginExec>(&mut worker).exec;
    rests(&mut d);
    let event = d.hears(&mut worker).into_iter().find_map(|m| if let CoreMessage::Event(e) = m { Some(e) } else { None }).unwrap();
    let place = EventPlace { seq: Count::default(), ..event.place };
    assert!(matches!(event.what,Happened::PluginExecDone(e) if e.status.stdout.as_deref()==Some(canary)));
    let request = d.asks(&mut worker, PluginExecStatus { exec });
    let status = d.reply::<PluginExecStatus>(&mut worker);
    assert_eq!(status.timed_out, Some(true));
    assert_eq!(private(&d).about.errors, 0);
    assert!(!d.there.0.borrow().happened.join("").contains(canary));
    listen(&mut d, &worker, Some(place));
    assert!(format!("{:?}", d.hears(&mut worker)).contains(canary));
    ask(&mut d, &mut user, approve(hash)).unwrap();
    let mut next = connected(&mut d);
    listen(&mut d, &next, Some(place));
    assert!(!format!("{:?}", d.hears(&mut next)).contains(canary));
    assert_eq!(ask(&mut d, &mut next, PluginExecStatus { exec }), Err(ErrorCode::NotFound));
    let outcome = ask(&mut d, &mut next, deckhand_protocol::command::desk::RequestOutcome { request });
    assert!(!format!("{outcome:?}").contains(canary));
}

#[test]
fn panel_store_needs_the_stamp_and_never_uses_another_namespace() {
    let (mut d, mut user, hash) = running();
    let other = PluginId::named("second").unwrap();
    let proposal = PluginPropose { plugin: other.clone(), ..propose(&A.replace("sample", "second")) };
    let second = ask(&mut d, &mut user, proposal).unwrap().package;
    ask(&mut d, &mut user, PluginApprove { plugin: other.clone(), package: second }).unwrap();
    let mut write = PluginAction { generation: private(&d).about.generation, action: line("store"), args: Some(Json::of(&json!({"set":{"name":"first"}})).unwrap()), ..action(hash) };
    ask(&mut d, &mut user, write.clone()).unwrap();
    let mut agent = d.agent(1, Level::Free);
    assert!(ask(&mut d, &mut agent, write.clone()).is_err());
    write.plugin = other.clone();
    assert_eq!(ask(&mut d, &mut user, write.clone()), Err(ErrorCode::Stale));
    write.package = second;
    write.args = Some(Json::of(&json!({"set":{"name":"other"}})).unwrap());
    ask(&mut d, &mut user, write).unwrap();
    d.watch(&mut user, &[ViewName::Plugins]);
    let view = &user.views.views().plugins.as_ref().unwrap().0;
    assert_eq!(view[&id()].data.0["name"], value("first"));
    assert_eq!(view[&other].data.0["name"], value("other"));
}
#[test]
fn a_hidden_file_does_not_leave_a_selection() {
    let (mut d, mut user, mut worker, _) = active();
    ask(&mut d, &mut worker, style("/work/missing")).unwrap();
    for enabled in [false, true] {
        ask(&mut d, &mut user, PluginAllowHideRows { on: enabled }).unwrap();
        let mut tree: deckhand_protocol::view::FileTreeView = serde_json::from_value(json!({
            "root":"/work","checkouts":[],"expanded":[],"hide_ignored":false,"filter":"","page":0,
            "tree":{"rows":[{"name":"missing","kind":"file","depth":0,"expanded":false,"path":"/work/missing"}],"pages":1,"loading":false},
            "changes":[],"loading":false,"outline":[],"selected":{"file":{"path":"missing","state":"modified"},"scope":"uncommitted","staged":false},
            "diff":{"text":"private","loading":false}
        }))
        .unwrap();
        crate::plugins::in_file_tree(&crate::views::See { model: d.model(), who: &Caller::UserHere {}, client: None }, &mut tree);
        assert_eq!((tree.tree.rows.is_empty(), tree.selected.is_none(), tree.diff.is_none()), (enabled, enabled, enabled));
    }
}

#[test]
pub(crate) fn worker_budget() {
    let (d, _, _, _) = active();
    let budget = d.worker_budget(d.plugin_hosts()[0]);
    assert_eq!((budget.memory_bytes.get(), budget.steps.get(), budget.time_ms), (16 << 20, 1_000_000, 1000));
}

#[test]
fn a_dead_worker_cannot_launch_pending_work() {
    let (mut d, mut user, mut worker, hash) = active();
    d.asks(&mut worker, exec());
    d.reply::<PluginExec>(&mut worker);
    let process = d.plugin_hosts()[0];
    d.there.0.borrow_mut().runs.remove(&process);
    d.later(Duration::ZERO);
    assert!(!d.is_at_work("PluginExec"));
    let call = PluginAction { generation: private(&d).about.generation, ..action(hash) };
    assert!(ask(&mut d, &mut user, call).is_err());
}

fn select(change: serde_json::Value, epoch: u32) -> deckhand_protocol::command::desk::UiLookSet {
    serde_json::from_value(json!({"change":change,"reset_epoch":epoch})).unwrap()
}
fn look(user: &Someone) -> serde_json::Value {
    json!(user.views.views().settings.as_ref().unwrap().ui_look)
}

#[test]
fn look_only_by_local_gesture_and_never_a_setting() {
    use deckhand_protocol::{command::desk::SettingSet, settings::Setting};
    let (mut d, mut user, mut worker, _) = active();
    d.watch(&mut user, &[ViewName::Settings]);
    let before = look(&user);
    let mut browser = d.browser();
    d.watch(&mut browser, &[ViewName::Settings]);
    assert!(look(&browser).is_null());
    let mut script = d.program(for_script());
    let mut agent = d.agent(12, Level::Free);
    let choice = select(json!({"layout":{"kind":"shipped"}}), 0);
    for who in [&mut agent, &mut worker, &mut browser, &mut script] {
        assert_eq!(ask(&mut d, who, choice.clone()), Err(ErrorCode::UserOnly));
    }
    for name in ["ui_look", "theme_source", "ui.look.set"] {
        assert!(serde_json::from_value::<SettingSet>(json!({"setting":{"name":name,"value":before}})).is_err());
    }
    assert_eq!(ask(&mut d, &mut user, SettingSet { setting: Setting::Theme(line("plugin:sample/night")) }), Err(ErrorCode::BadArguments));
    assert_eq!(look(&user), before);
    ask(&mut d, &mut user, choice).unwrap();
    assert_eq!(look(&user)["layout"]["kind"], "shipped");
}

#[test]
fn look_is_opt_in_pinned_and_forgotten_after_removal_or_reset() {
    let mut d = Desk::new();
    let mut user = d.window();
    d.watch(&mut user, &[ViewName::Settings]);
    ask(&mut d, &mut user, PluginSetEnabled { on: true }).unwrap();
    level(&mut d, &mut user, Level::Free);
    let mut agent = d.agent(1, Level::Free);
    let before = look(&user);
    let candidate = ask(&mut d, &mut agent, PluginPropose { files: look_files(LOOK), ..propose(LOOK) }).unwrap();
    assert_eq!(candidate.state, PluginState::WaitingForReview);
    let hash = candidate.package;
    let theme = |id: &str, package| json!({"theme":{"kind":"plugin","plugin":"sample","package":package,"id":id}});
    let choice = select(theme("night", hash), 0);
    assert_eq!(ask(&mut d, &mut user, choice.clone()), Err(ErrorCode::Stale));
    ask(&mut d, &mut user, approve(hash)).unwrap();
    assert_eq!(look(&user), before);
    let adds = private(&d).about.adds.unwrap();
    assert!(adds.panes.is_empty());
    assert_eq!(adds.panel_overrides.unwrap()[0].panel, line("status_bar"));
    for invalid in [theme("absent", hash), theme("night", Sha256([8; 32]))] {
        assert_eq!(ask(&mut d, &mut user, select(invalid, 0)), Err(ErrorCode::Stale));
    }
    let layout = json!({"layout":{"kind":"plugin","plugin":"sample","package":hash,"id":"focus"}});
    let panel = json!({"panel":{"panel":"status_bar","source":{"kind":"plugin","plugin":"sample","package":hash,"pane":"compact"}}});
    for change in [theme("night", hash), layout, panel] {
        ask(&mut d, &mut user, select(change, 0)).unwrap();
    }
    let chosen = look(&user);
    assert_eq!(chosen["theme"]["package"], json!(hash));
    assert_eq!(chosen["layout"]["id"], "focus");
    assert_eq!(chosen["panels"]["status_bar"]["pane"], "compact");
    ask(&mut d, &mut user, PluginPauseAll { paused: true }).unwrap();
    assert_eq!(look(&user), before);
    ask(&mut d, &mut user, PluginPauseAll { paused: false }).unwrap();
    assert_eq!(look(&user), chosen);
    let (fs, root) = disk(&d);
    fs.delete(root.path());
    reload(&mut d, &mut user);
    for (name, text) in look_files(LOOK) {
        fs.put(root.path().join(name), text);
    }
    reload(&mut d, &mut user);
    assert!(current(d.model(), &id()).is_some());
    assert_eq!(look(&user)["reset_epoch"], 1);
    assert!(!look(&user).to_string().contains("sample"));
    assert_eq!(ask(&mut d, &mut user, choice), Err(ErrorCode::Stale));
    let again = select(theme("night", hash), 1);
    ask(&mut d, &mut user, again.clone()).unwrap();
    ask(&mut d, &mut user, select(json!({"emergency_reset":true}), 1)).unwrap();
    d.restart(Ends::Killed);
    let mut user = d.window();
    d.watch(&mut user, &[ViewName::Settings]);
    rests(&mut d);
    assert_eq!(ask(&mut d, &mut user, again), Err(ErrorCode::Stale));
    let reset = look(&user);
    assert_eq!(reset["reset_epoch"], 2);
    assert_eq!(reset["layout"]["kind"], "shipped");
    assert_eq!(reset["theme"]["kind"], "shipped");
    assert_eq!(reset["panels"]["status_bar"]["kind"], "shipped");
}

#[test]
fn panel_strikes_and_actions_belong_to_one_root_of_one_run() {
    let (mut d, mut user, _) = running();
    let (fs, root) = disk(&d);
    let panes = "[[panes]]\nid='left'\ntitle='L'\nentry='ui/main.js'\n[[panes]]\nid='right'\ntitle='R'\nentry='ui/main.js'\n";
    fs.put(root.path().join("plugin.toml"), format!("{A}{panes}"));
    fs.put(root.path().join("ui/main.js"), "draw()");
    fs.put(root.path().join("worker/main.js"), "function check(){}");
    let hash = reload(&mut d, &mut user).plugins[0].package;
    ask(&mut d, &mut user, approve(hash)).unwrap();
    let panel = |generation, pane: &str, bad| PluginReport {
        panel: Some(PanelRun { plugin: id(), package: hash, generation, pane: line(pane) }),
        ended: if bad { PluginRunEnd::Failed(RunFailed { during: PluginRun::Panel, error: Text::new("error").unwrap() }) } else { PluginRunEnd::Well(WentWell {}) },
    };
    let old = private(&d).about.generation.unwrap();
    let call = PluginAction { generation: Some(old), ..action(hash) };
    let mut worker = connected(&mut d);
    assert!(ask(&mut d, &mut worker, panel(old, "left", true)).is_err());
    for mut who in [d.agent(1, Level::Free), d.program(for_script()), d.browser()] {
        assert!(ask(&mut d, &mut who, call.clone()).is_err());
    }
    assert!(ask(&mut d, &mut user, action(hash)).is_err());
    ask(&mut d, &mut user, call.clone()).unwrap();
    ask(&mut d, &mut user, panel(old, "left", true)).unwrap();
    ask(&mut d, &mut user, disable()).unwrap();
    ask(&mut d, &mut user, approve(hash)).unwrap();
    let mut worker = connected(&mut d);
    let generation = private(&d).about.generation.unwrap();
    assert_ne!(generation, old);
    assert_eq!(ask(&mut d, &mut user, call), Err(ErrorCode::Stale));
    assert_eq!(ask(&mut d, &mut user, panel(old, "left", true)), Err(ErrorCode::Stale));
    assert_eq!(ask(&mut d, &mut user, panel(generation, "unknown", true)), Err(ErrorCode::Stale));
    for bad in [true, true, false, true, true] {
        ask(&mut d, &mut user, panel(generation, "left", bad)).unwrap();
    }
    ask(&mut d, &mut user, panel(generation, "right", false)).unwrap();
    ask(&mut d, &mut worker, report(false)).unwrap();
    assert_eq!(private(&d).about.state, PluginState::Running);
    ask(&mut d, &mut user, panel(generation, "left", true)).unwrap();
    assert_eq!(private(&d).about.state, PluginState::Quarantined);
    assert!(d.plugin_hosts().is_empty() && d.caller(&worker).is_none());
}

#[test]
fn bundles_are_local_immutable_ordered_and_revocable() {
    use deckhand_protocol::plugin::PluginBundle;
    let mut d = Desk::new();
    let mut user = d.window();
    let mut browser = d.browser();
    d.watch(&mut browser, &[ViewName::Plugins]);
    ask(&mut d, &mut user, PluginSetEnabled { on: true }).unwrap();
    let proposal = PluginPropose { files: look_files(LOOK), ..propose(LOOK) };
    let hash = ask(&mut d, &mut user, proposal).unwrap().package;
    ask(&mut d, &mut user, approve(hash)).unwrap();
    let (fs, root) = disk(&d);
    fs.put(root.path().join("ui/theme.json"), "new version");
    d.watch(&mut user, &[ViewName::Plugins]);
    rests(&mut d);
    let bundle = |d: &mut Desk, user: &mut Someone| {
        let mut messages = d.hears_until(user, |m| matches!(m, CoreMessage::PluginBundles(_)));
        let CoreMessage::PluginBundles(mut delta) = messages.pop().unwrap() else { panic!() };
        let bundle = delta.plugins.remove(0);
        let files: Vec<_> = bundle.files.iter().map(|f| (f.path.clone(), d.bytes(user.link, &f.code))).collect();
        assert_eq!(files, [("layout.json".into(), b"[]".to_vec()), ("main.js".into(), b"panel()".to_vec()), ("theme.json".into(), b"{}".to_vec())]);
        assert!(bundle.local && bundle.package == hash && Some(bundle.generation) == private(d).about.generation);
        bundle
    };
    let mut first = bundle(&mut d, &mut user);
    assert!(first.manifest.panes.as_ref().unwrap().is_empty());
    d.watch(&mut user, &[ViewName::Settings]);
    d.watch(&mut user, &[ViewName::Plugins]);
    rests(&mut d);
    assert_eq!(bundle(&mut d, &mut user).generation, first.generation);
    first.local = false;
    assert!(serde_json::from_value::<PluginBundle>(json!(first)).is_err());
    let choose = select(json!({"panel":{"panel":"status_bar","source":{"kind":"plugin","plugin":"sample","package":hash,"pane":"compact"}}}), 0);
    d.asks(&mut user, choose.clone());
    rests(&mut d);
    assert_eq!(bundle(&mut d, &mut user).manifest.panes.unwrap()[0].id, line("compact"));
    d.asks(&mut user, choose.clone());
    d.later(Duration::ZERO);
    assert!(!d.is_at_work("ReadBundle"), "reaffirming the selection changes no descriptor");
    // The window discarded compact on deselection. Supersede that read before it finishes.
    d.asks(&mut user, select(json!({"panel":{"panel":"status_bar","source":{"kind":"shipped"}}}), 0));
    d.later(Duration::ZERO);
    assert!(d.is_at_work("ReadBundle"));
    d.asks(&mut user, choose);
    d.works("ReadBundle");
    d.later(Duration::ZERO);
    assert!(d.is_at_work("ReadBundle"), "the prior delivery no longer satisfies a re-selection");
    rests(&mut d);
    assert_eq!(bundle(&mut d, &mut user).manifest.panes.unwrap()[0].id, line("compact"));
    d.asks(&mut user, disable());
    assert!(d.hears(&mut user).iter().any(|m| matches!(m, CoreMessage::PluginBundles(delta) if delta.removed == [id()] && delta.plugins.is_empty())));
    assert!(d.hears(&mut browser).is_empty());
}

#[test]
fn transient_bundle_read_retries_but_damaged_copy_explains_its_hold() {
    let (mut d, mut user, _) = running();
    let hash = ask(&mut d, &mut user, PluginPropose { files: look_files(LOOK), ..propose(LOOK) }).unwrap().package;
    ask(&mut d, &mut user, approve(hash)).unwrap();
    let run = current(d.model(), &id()).unwrap();
    d.watch(&mut user, &[ViewName::Plugins]);
    d.later(Duration::ZERO);
    assert!(d.is_at_work("ReadBundle"));
    refuse_job(&mut d, Refusal::new(ErrorCode::Timeout, "busy"));
    d.later(Duration::ZERO);
    assert_eq!(current(d.model(), &id()), Some(run));
    assert!(!d.is_at_work("ReadBundle"));
    d.later(Duration::from_secs(5));
    let at = package::copy(d.model().engine.data(), &id(), hash).unwrap();
    disk(&d).0.put(at.path().join("ui/theme.json"), "changed");
    d.works("ReadBundle");
    let about = private(&d).about;
    assert_eq!(about.state, PluginState::Broken);
    assert!(about.last_error.is_some());
    assert!(current(d.model(), &id()).is_none());
}
