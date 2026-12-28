//! A user sees, approves and stops packages on the made-up disk, through the command gate.
mod runtime;
pub(crate) use runtime::{exec_bounds, exec_streams, prompt_bounds, store_bounds, strikes, surface_bounds, worker_budget};
use std::{collections::BTreeMap, time::Duration};

use crate::{
    engine::testing::{Desk, Ends, Someone, disk::Disk},
    ledger::testing::rests,
    model::place::Place as Folder,
    plugins::{
        Plugins, brakes, current, manifest,
        package::{self, Package},
        versions::Hold,
    },
};
use deckhand_protocol::{
    command::{CommandArgs, automation::*, desk::PolicySet},
    error::{ErrorCode, Refusal},
    id::PluginId,
    plugin::PluginCapability as Cap,
    policy::{Level, PolicyChange, PolicyPreset},
    text::{Sha256, Wall},
    which::{Everything, OnePlugin, OrAll, Place, Yes},
};

fn ask<C: CommandArgs>(desk: &mut Desk, who: &mut Someone, command: C) -> Result<C::Reply, ErrorCode> {
    desk.asks(who, command);
    rests(desk);
    use deckhand_protocol::message::{CoreMessage, Final, Finished, ResultMessage, Said};
    let messages = desk.hears(who);
    let answer = messages
        .iter()
        .find_map(|message| match message {
            CoreMessage::Result(ResultMessage { result: Said::Final(it), .. }) => Some(&it.answer),
            CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
            _ => None,
        })
        .unwrap_or_else(|| panic!("{messages:?}"));
    match answer {
        Final::Refused(no) => Err(no.refusal.code()),
        ok => Ok(ok.clone().read::<C>().unwrap()),
    }
}

fn reload(desk: &mut Desk, who: &mut Someone) -> PluginListReply {
    ask(desk, who, PluginReload { which: OrAll::All(Everything { all: Yes }) }).unwrap()
}

fn id() -> PluginId {
    PluginId::named("sample").unwrap()
}

#[test]
fn enabling_is_not_approval() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let root = desk.model().engine.data().inside("plugins/sample").unwrap();
    let disk = desk.there.0.borrow().files.clone();
    disk.put(root.path().join("plugin.toml"), "[mod]\nid='sample'\napi='1'\nversion='a'\n");
    let a = reload(&mut desk, &mut user).plugins.remove(0);
    assert_eq!(a.plugin, id());
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    assert_eq!(ask(&mut desk, &mut user, PluginList {}).unwrap().plugins[0].approved, None);
    assert!(current(desk.model(), &id()).is_none());
}

#[test]
fn emergency_stop_is_owed_not_undone() {
    use crate::{
        engine::{
            testing::always,
            tokens::{self, Gets, Token},
        },
        views::See,
    };
    use deckhand_protocol::caller::Caller;
    for pause in [true, false] {
        let (mut desk, mut user, hash) = running();
        let old = current(desk.model(), &id()).unwrap();
        let mut key = None;
        desk.does(|cx| {
            let token = Token { caller: Caller::Plugin { plugin: id() }, gets: Gets::Plugin { package: hash, may: vec![Cap::Display] }, tab: None, session: None, good: always() };
            key = Some(tokens::hash(&tokens::give(cx, token)));
        });
        let shown = |d: &Desk| super::plugins(&See { model: d.model(), who: &Caller::UserHere {}, client: None }).unwrap().0[&id()].shown.actions.len();
        assert_eq!(shown(&desk), 1);
        desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "full"));
        if pause {
            desk.asks(&mut user, PluginPauseAll { paused: true });
            desk.reply::<PluginPauseAll>(&mut user);
        } else {
            desk.asks(&mut user, PluginDisable { which: OrAll::All(Everything { all: Yes }) });
            desk.reply::<PluginDisable>(&mut user);
        }
        assert!(desk.model().engine.not_saved().is_some());
        assert!(current(desk.model(), &id()).is_none() && tokens::get(desk.model(), &key.unwrap()).is_none());
        assert_eq!(shown(&desk), 0);
        if pause {
            desk.asks(&mut user, PluginPauseAll { paused: false });
            assert_eq!(desk.answer(&mut user), crate::engine::testing::Heard::Refused(ErrorCode::DiskFull));
            assert!(current(desk.model(), &id()).is_none());
        }
        desk.there.0.borrow_mut().trouble = None;
        desk.later(Duration::from_secs(6));
        assert!(desk.owes_nothing());
        desk.restart(Ends::Killed);
        let mut user = desk.window();
        rests(&mut desk);
        let list = ask(&mut desk, &mut user, PluginList {}).unwrap();
        assert_eq!(list.paused, pause);
        assert!(current(desk.model(), &id()).is_none());
        ask(&mut desk, &mut user, PluginPauseAll { paused: false }).unwrap();
        if pause {
            assert_ne!(current(desk.model(), &id()).unwrap(), old);
        } else {
            assert!(current(desk.model(), &id()).is_none());
        }
    }
}

const A: &str =
    "[mod]\nid='sample'\nversion='a'\napi='1'\ncapabilities=['display']\nicon='star'\nopen='action:check'\n[[actions]]\nid='check'\nlabel='Check'\ndescription='Check it'\nshortcut='ctrl-k'\n";
const B: &str = "[plugin]\nid='sample'\napi=1\nversion='b'\ncapabilities=['read_state']\nicon='book'\nopen='details'\n[[events]]\nevent='job.*'\n";
fn make(text: &str) -> BTreeMap<String, String> {
    [("plugin.toml".into(), text.into())].into()
}
fn propose(text: &str) -> PluginPropose {
    PluginPropose { plugin: id(), files: make(text), why: None, instead_of: None }
}
fn approve(package: Sha256) -> PluginApprove {
    PluginApprove { plugin: id(), package }
}
fn disk(desk: &Desk) -> (Disk, Folder) {
    (desk.there.0.borrow().files.clone(), package::source(desk.model().engine.data(), &id()).unwrap())
}
fn level(desk: &mut Desk, user: &mut Someone, preset: Level) {
    ask(desk, user, PolicySet { place: Place::Default(Yes), change: PolicyChange::Preset(PolicyPreset { preset, role: None }) }).unwrap();
}
fn running() -> (Desk, Someone, Sha256) {
    running_in(Desk::new())
}
fn running_in(mut desk: Desk) -> (Desk, Someone, Sha256) {
    let mut user = desk.window();
    let (fs, at) = disk(&desk);
    fs.put(at.path().join("plugin.toml"), A);
    let hash = reload(&mut desk, &mut user).plugins[0].package;
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    ask(&mut desk, &mut user, approve(hash)).unwrap();
    assert_eq!(current(desk.model(), &id()).unwrap().package, hash);
    (desk, user, hash)
}

#[test]
fn both_manifest_spellings_and_capability_checks() {
    let parse = |s: &str| Package::proposed(&id(), make(s)).map(|p| p.version.manifest);
    let metadata = parse(
        &A.replace("icon=", "name='Check'\ndescription='Details'\ncreated_by='agent'\nenabled=false\nclaim='faster'\nmetric='minutes'\nbaseline_metric=42\nicon=")
            .replace("label=", "handler='test'\nlabel="),
    )
    .unwrap();
    assert!(metadata.agent && !metadata.enabled);
    assert_eq!(metadata.spec.actions.unwrap()[0].handler.as_ref().unwrap().as_str(), "test");
    assert_eq!(metadata.promise.unwrap().before, Some(42.));
    let a = parse(A).unwrap();
    assert_eq!(a.spec.name.as_str(), "sample");
    let action = &a.spec.actions.unwrap()[0];
    assert_eq!(action.handler.as_ref(), Some(&action.id));
    assert!(a.spec.events.is_none());
    assert_eq!(parse(&format!("events=[]\n{A}")).unwrap().spec.events, Some(vec![]));
    assert_eq!(parse(&B.replace("event=", "match=")).unwrap().spec.events.unwrap()[0].event.as_str(), "job.*");
    let link = "[[links]]\nid='l'\npattern='job.*'\naction='check'\n";
    for bad in [link.replace("job.*", "(?=job)"), link.replace("job.*", r"(job)\1"), link.replace("check", "other"), format!("{link}pane='other'\n"), link.replace("action='check'", "")] {
        assert!(parse(&format!("{A}{bad}")).is_err());
    }
    let pane = "[[panes]]\nid='panel'\ntitle='Panel'\nkind='gpui'\nentry='ui/main.js'\nplacement='tab'\n";
    let mut files = make(&format!("{A}{pane}{}", link.replace("links", "link_handlers").replace("action='check'", "pane='panel'")));
    assert!(Package::proposed(&id(), files.clone()).is_err());
    files.insert("ui/main.js".into(), "panel()".into());
    Package::proposed(&id(), files).unwrap();
    let command = "[[panes]]\nid='term'\ntitle='Shell'\nkind='command'\ncommand='show'\nargs=['hello']\ncwd='.'\n";
    let s = format!("{}{command}", A.replace("display", "exec"));
    assert!(parse(&s).is_ok() && parse(&s.replace("exec", "run_process")).is_err());
    let service = format!("{}[[services]]\nname='web'\ncmd='serve'\n", A.replace("display", "service"));
    assert!(parse(&service).is_ok() && parse(&service.replace("'service'", "'exec'")).is_err());
    for bad in [
        A.replace("sample", "wrong"),
        A.replace("api='1'", "api=2"),
        A.replace("star", "../"),
        A.replace("action:check", "url:http://localhost:08080"),
        B.replace("job.*", "j*b"),
        B.replace("read_state", "display"),
        B.replace("event=", "other="),
    ] {
        assert!(parse(&bad).is_err(), "{bad}");
    }
}

#[test]
pub(crate) fn manifest_bounds() {
    // The eligible set is smaller than the wire ceiling; nine placements must still fail.
    let many = format!("{LOOK}{}", "[[panel_overrides]]\npanel='status_bar'\npane='compact'\ntitle='More'\n".repeat(8));
    assert!(manifest::parse(&id(), &many).is_err());
    let header = "[plugin]\nid='sample'\nversion='a'\napi=1\ncapabilities=['read_state','exec','display']\n";
    for (limit, part) in [
        (16, "[[themes]]\nid='tN'\ntitle='T'\nfile='ui/t.json'\n"),
        (8, "[[layouts]]\nid='lN'\ntitle='L'\nfile='ui/l.json'\n"),
        (64, "[[actions]]\nid='aN'\ntitle='Go'\n"),
        (32, "[[events]]\nevent='a*'\n"),
        (16, "[[panes]]\nid='pN'\ntitle='P'\nkind='terminal'\nargv=['a']\n"),
        (32, "[[links]]\nid='lN'\npattern='a'\naction='go'\n"),
    ] {
        let mut text = format!("{header}{}", if part.starts_with("[[links") { "[[actions]]\nid='go'\ntitle='Go'\n" } else { "" });
        for i in 0..=limit {
            if i == limit {
                manifest::parse(&id(), &text).unwrap();
            }
            text.push_str(&part.replace('N', &i.to_string()));
        }
        assert!(manifest::parse(&id(), &text).is_err());
    }
}
#[test]
pub(crate) fn package_bounds() {
    let good = |files| Package::proposed(&id(), files).is_ok();
    let mut files = make(A);
    for i in 0..255 {
        files.insert(i.to_string(), String::new());
    }
    assert!(good(files.clone()));
    files.insert("more".into(), String::new());
    assert!(!good(files));
    for (name, n) in [("worker/main.js", 256 << 10), ("file", (4 << 20) - A.len())] {
        let mut files = make(A);
        files.insert(name.into(), "a".repeat(n));
        assert!(good(files.clone()));
        files.get_mut(name).unwrap().push('b');
        assert!(!good(files));
    }
    let text = format!("{A}{}", " ".repeat((64 << 10) - A.len()));
    assert!(good(make(&text)) && !good(make(&(text + " "))));
    for path in ["../file", "/path", "a/./b", "a//b", "a/b/c/d/e/f/g/h", "worker/main.js", "a\nb", "a\rb", "a\x1bb"] {
        let mut files = make(A);
        files.insert(path.into(), String::new());
        assert!(!good(files));
    }
}

#[test]
fn hashes_all_files_and_rejects_smuggling() {
    let (mut desk, mut user, a) = running();
    let (fs, root) = disk(&desk);
    let file = root.path().join("hidden");
    let mut check = || ask(&mut desk, &mut user, PluginCheck {}).unwrap().plugins.remove(0);
    fs.put(&file, b"a");
    let b = check().package;
    fs.mode(&file, 0o744);
    let c = check().package;
    fs.put(&file, b"b");
    let d = check().package;
    let moved = root.path().join(".hidden");
    fs.rename(&file, &moved);
    let e = check().package;
    assert_eq!([a, b, c, d, e].into_iter().collect::<std::collections::BTreeSet<_>>().len(), 5);
    fs.link(&file, &moved);
    assert!(check().last_error.is_some());
    fs.delete(&file);
    fs.name(&moved, &file);
    assert!(check().last_error.is_some());
    fs.delete(&file);
    fs.pipe(&file);
    assert!(check().last_error.is_some());
    assert_eq!(ask(&mut desk, &mut user, PluginList {}).unwrap().plugins[0].package, a);
    // Symlink at the package folder itself is rejected.
    fs.delete(root.path());
    fs.put("/outside/plugin.toml", A);
    fs.link(root.path(), "/outside");
    assert!(ask(&mut desk, &mut user, PluginCheck {}).unwrap().plugins[0].last_error.is_some());
}

#[test]
fn publish_checks_the_source_and_the_final_copy() {
    let (mut desk, mut user, a) = running();
    let (fs, root) = disk(&desk);
    let file = root.path().join("plugin.toml");
    fs.put(&file, B);
    let b = reload(&mut desk, &mut user).plugins[0].package;
    fs.put(&file, A);
    assert_eq!(ask(&mut desk, &mut user, approve(b)), Err(ErrorCode::Stale));
    fs.put(&file, B);
    let dest = package::copy(desk.model().engine.data(), &id(), b).unwrap();
    fs.put(dest.path().join("plugin.toml"), A);
    assert_eq!(ask(&mut desk, &mut user, approve(b)), Err(ErrorCode::Stale));
    assert_eq!(current(desk.model(), &id()).unwrap().package, a);
    let approved = package::copy(desk.model().engine.data(), &id(), a).unwrap();
    fs.put(approved.path().join("plugin.toml"), B);
    assert_eq!(reload(&mut desk, &mut user).plugins[0].state, PluginState::Broken);
    assert!(current(desk.model(), &id()).is_none());
}

#[test]
pub(crate) fn oldest_first() {
    let (mut desk, mut user, _) = running();
    level(&mut desk, &mut user, Level::Free);
    desk.does(|cx| {
        let mut agent = cx.model[Plugins].records.get(&id()).unwrap().clone();
        agent.agent = true;
        for i in 0..130 {
            agent.first = Wall::at(if i == 0 { 2 } else { 1 });
            let id = PluginId::named(&format!("p{i:03}")).unwrap();
            agent.approved.as_mut().unwrap().version.manifest.spec.id = id.clone();
            cx.model[Plugins].records.insert(id, agent.clone());
        }
    });
    level(&mut desk, &mut user, Level::Balanced);
    let rows = ask(&mut desk, &mut user, PluginList {}).unwrap().plugins;
    assert_eq!(rows.iter().filter(|r| r.by_agent == Some(true) && r.state == PluginState::Running).count(), 128);
    assert_eq!(rows.iter().filter(|r| r.state == PluginState::Disabled && r.approved.is_some()).map(|r| r.plugin.to_string()).collect::<Vec<_>>(), ["p000", "p129"]);
}

#[test]
fn safety_table_and_exact_undo_thresholds() {
    let base = Package::proposed(&id(), make(A)).unwrap().version;
    for cap in Cap::ALL {
        let mut next = base.clone();
        next.manifest.spec.capabilities = vec![*cap];
        assert!(!brakes::admits(Level::Strict, None, &next));
        assert_eq!(brakes::admits(Level::Balanced, None, &next), matches!(cap, Cap::Display | Cap::ReadState | Cap::Focus));
        assert_eq!(brakes::admits(Level::Balanced, Some(&base), &next), *cap == Cap::Display);
        assert_eq!(brakes::admits(Level::Free, None, &next), !matches!(cap, Cap::Exec | Cap::Service | Cap::UiOverride));
    }
    for (level, min, percent) in [(Level::Strict, 5, 30), (Level::Balanced, 10, 50), (Level::Free, 1, 100)] {
        for n in 0..=20 {
            for undone in 0..=n {
                assert_eq!(brakes::trips(level, n, undone), n >= min && undone * 100 > n * percent);
            }
        }
    }
}

#[test]
fn holds_survive_removal_on_free() {
    for hold in [Hold::User, Hold::Blame] {
        let (mut desk, mut user, a) = running();
        level(&mut desk, &mut user, Level::Free);
        if hold == Hold::User {
            ask(&mut desk, &mut user, PluginDisable { which: OrAll::This(OnePlugin { plugin: id() }) }).unwrap();
        } else {
            desk.does(|cx| super::holds::hold(cx, &id(), hold));
        }
        let (fs, root) = disk(&desk);
        fs.delete(root.path());
        assert_eq!(reload(&mut desk, &mut user).plugins[0].archived, Some(true));
        fs.put(root.path().join("plugin.toml"), B);
        let row = reload(&mut desk, &mut user).plugins.remove(0);
        assert_eq!(row.approved, Some(a));
        assert!(current(desk.model(), &id()).is_none());
        assert_eq!(row.state, if hold == Hold::User { PluginState::Disabled } else { PluginState::Quarantined });
        ask(&mut desk, &mut user, approve(a)).unwrap();
        let enabled = ask(&mut desk, &mut user, PluginList {}).unwrap().plugins.remove(0);
        assert_eq!(enabled.state, PluginState::WaitingForReview);
        assert_eq!((enabled.approved, enabled.package), (Some(a), row.package));
        assert_eq!((enabled.capabilities, enabled.asks_for), (vec![Cap::Display], Some(vec![Cap::ReadState])));
        assert_eq!(enabled.icon.unwrap().as_str(), "star");
        assert_eq!(enabled.open.unwrap().as_str(), "action:check");
        assert_eq!(current(desk.model(), &id()).unwrap().package, a);
    }
}

#[test]
fn unreadable_is_not_gone() {
    let (mut desk, mut user, a) = running();
    let (fs, at) = disk(&desk);
    fs.mode(at.path(), 0);
    let row = reload(&mut desk, &mut user).plugins.remove(0);
    assert!(row.last_error.is_some());
    assert_eq!(row.archived, Some(false));
    assert_eq!(current(desk.model(), &id()).unwrap().package, a);
    fs.mode(at.folder().unwrap().path(), 0);
    assert!(ask(&mut desk, &mut user, PluginReload { which: OrAll::All(Everything { all: Yes }) }).is_err());
    assert_eq!(current(desk.model(), &id()).unwrap().package, a);
}

#[test]
fn no_takeover_before_discovery() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    level(&mut desk, &mut user, Level::Free);
    let mut agent = desk.agent(1, Level::Free);
    let (fs, at) = disk(&desk);
    let file = at.path().join("plugin.toml");
    fs.put(&file, A);
    for scanned in [false, true] {
        if scanned {
            reload(&mut desk, &mut user);
        }
        let reply = ask(&mut desk, &mut agent, propose(B)).unwrap();
        assert!(reply.why.is_some());
        assert_eq!(fs.get(&file).unwrap(), A.as_bytes());
        assert!(current(desk.model(), &id()).is_none());
    }
}

#[test]
fn proposed_copy_goes_back_and_stays_off() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    level(&mut desk, &mut user, Level::Free);
    let mut agent = desk.agent(1, Level::Free);
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    let a = ask(&mut desk, &mut agent, propose(A)).unwrap().package;
    let old = current(desk.model(), &id()).unwrap();
    let b = ask(&mut desk, &mut agent, propose(B)).unwrap().package;
    assert_eq!(current(desk.model(), &id()).unwrap().package, b);
    assert_eq!(ask(&mut desk, &mut agent, PluginPropose { instead_of: Some(a), ..propose(A) }), Err(ErrorCode::Stale));
    let again = ask(&mut desk, &mut agent, propose(B)).unwrap();
    assert_eq!(again.package, b);
    assert_eq!(crate::ledger::agent_changes(desk.model(), deckhand_protocol::command::library::LedgerKind::Plugin, Wall::at(0)).0, 2);
    assert_eq!(desk.model()[Plugins].data.get(&id()).unwrap().saved.as_ref().unwrap().0, a);
    let revert = PluginRevert { plugin: id(), restore_data: None };
    let back = ask(&mut desk, &mut user, revert.clone()).unwrap();
    assert!(back.went_back && back.package == a && current(desk.model(), &id()).is_none());
    let (fs, at) = disk(&desk);
    assert_eq!(fs.get(at.path().join("plugin.toml")).unwrap(), B.as_bytes(), "only the pointer goes back");
    assert_eq!(crate::ledger::agent_changes(desk.model(), deckhand_protocol::command::library::LedgerKind::Plugin, Wall::at(0)).1, 1);
    ask(&mut desk, &mut user, approve(a)).unwrap();
    assert_ne!(current(desk.model(), &id()).unwrap(), old);
    assert!(!ask(&mut desk, &mut user, revert).unwrap().went_back);
    assert!(current(desk.model(), &id()).is_none());
}

#[test]
fn recovery_without_packages_and_browser_stop() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut browser = desk.browser();
    ask(&mut desk, &mut browser, PluginPauseAll { paused: true }).unwrap();
    assert!(ask(&mut desk, &mut browser, PluginPauseAll { paused: false }).is_err());
    ask(&mut desk, &mut user, PluginPauseAll { paused: false }).unwrap();
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    assert!(!ask(&mut desk, &mut user, PluginList {}).unwrap().paused);
    desk.restart(Ends::PowerCut);
    let mut user = desk.window();
    assert!(ask(&mut desk, &mut user, PluginList {}).unwrap().paused);
}

#[test]
fn seven_days_and_a_resume_past_the_last_second() {
    use crate::ledger::{
        self,
        testing::{one, undoes},
    };
    use deckhand_protocol::command::library::{LedgerKind, LedgerList};
    for days in [6, 8] {
        let mut desk = Desk::new();
        let mut user = desk.window();
        let mut agent = desk.agent(1, Level::Free);
        level(&mut desk, &mut user, Level::Strict);
        for n in 0..5 {
            let name = format!("sample{n}");
            let command = PluginPropose { plugin: PluginId::named(&name).unwrap(), ..propose(&A.replace("sample", &name)) };
            assert_eq!(ask(&mut desk, &mut agent, command).unwrap().state, PluginState::WaitingForReview);
        }
        let overview = deckhand_protocol::command::desk::AtlasOverview {};
        assert_eq!(ask(&mut desk, &mut user, overview.clone()).unwrap().plugins_waiting.get(), 5);
        let history = ask(&mut desk, &mut user, LedgerList { kind: Some(LedgerKind::Plugin), limit: None, after: None }).unwrap();
        desk.there.0.borrow_mut().wall += days * 86_400_000;
        for n in 0..2 {
            undoes(&mut desk, &mut user, one(history.changes[n].change)).unwrap();
            assert_eq!(ask(&mut desk, &mut user, PluginList {}).unwrap().paused, days == 6 && n == 1);
            assert_eq!(ask(&mut desk, &mut user, overview.clone()).unwrap().asks_again, days == 6 && n == 1);
        }
        assert_eq!(ledger::agent_changes(desk.model(), LedgerKind::Plugin, Wall::at(0)).1, 2);
        desk.there.0.borrow_mut().wall -= days * 86_400_000 + 500;
        ask(&mut desk, &mut user, PluginPauseAll { paused: false }).unwrap();
        assert!(!ask(&mut desk, &mut user, overview).unwrap().asks_again);
        let since = desk.model()[Plugins].settings().since.unwrap();
        assert!(since.ms() > history.changes[0].at.ms());
        level(&mut desk, &mut user, Level::Strict);
        assert!(!ask(&mut desk, &mut user, PluginList {}).unwrap().paused);
    }
}

#[test]
fn a_corrupt_record_holds_everything() {
    let (mut desk, _, _) = running();
    desk.there.0.borrow_mut().store.insert(("plugins".into(), "\"another\"".into()), "{}".into());
    desk.restart(Ends::Killed);
    let mut user = desk.window();
    rests(&mut desk);
    assert!(ask(&mut desk, &mut user, PluginList {}).unwrap().paused);
    assert!(ask(&mut desk, &mut user, PluginPauseAll { paused: false }).is_err());
    assert!(current(desk.model(), &id()).is_none());
}

#[test]
fn hiding_is_off_until_allowed() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    assert!(!desk.model()[Plugins].settings().hide);
    for on in [true, false] {
        ask(&mut desk, &mut user, PluginAllowHideRows { on }).unwrap();
        assert_eq!(desk.model()[Plugins].settings().hide, on);
    }
}

#[test]
fn a_proposal_cannot_lift_a_hold_or_add_power() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    level(&mut desk, &mut user, Level::Balanced);
    let a = ask(&mut desk, &mut agent, propose(A)).unwrap();
    assert_eq!(a.state, PluginState::Running);
    let b = ask(&mut desk, &mut agent, propose(B)).unwrap();
    assert_eq!(b.state, PluginState::WaitingForReview);
    assert_eq!(current(desk.model(), &id()).unwrap().package, a.package);
    ask(&mut desk, &mut user, PluginDisable { which: OrAll::This(OnePlugin { plugin: id() }) }).unwrap();
    level(&mut desk, &mut user, Level::Free);
    let update = ask(&mut desk, &mut agent, propose(&A.replace("'a'", "'c'"))).unwrap();
    assert_eq!(update.state, PluginState::Disabled);
    assert!(current(desk.model(), &id()).is_none());
}

#[test]
fn a_stop_overtakes_publication_and_a_restart_checks_the_copy() {
    let (mut desk, mut user, a) = running();
    let (fs, at) = disk(&desk);
    fs.put(at.path().join("worker/main.js"), "work()");
    let b = reload(&mut desk, &mut user).plugins[0].package;
    desk.asks(&mut user, approve(b));
    assert_eq!(desk.answer(&mut user), crate::engine::testing::Heard::Pending);
    let mut browser = desk.browser();
    desk.asks(&mut browser, PluginDisable { which: OrAll::All(Everything { all: Yes }) });
    desk.reply::<PluginDisable>(&mut browser);
    rests(&mut desk);
    assert_eq!(desk.answer(&mut user), crate::engine::testing::Heard::Finished(Box::new(crate::engine::testing::Heard::Refused(ErrorCode::Stale))));
    assert!(current(desk.model(), &id()).is_none());
    let row = ask(&mut desk, &mut user, PluginList {}).unwrap().plugins.remove(0);
    assert_eq!((row.approved, row.package), (Some(a), b));
    ask(&mut desk, &mut user, approve(b)).unwrap();
    let copy = package::copy(desk.model().engine.data(), &id(), b).unwrap();
    fs.put(at.path().join("worker/main.js"), "different()");
    assert_eq!(fs.get(copy.path().join("worker/main.js")).unwrap(), b"work()");
    let old = current(desk.model(), &id()).unwrap();
    desk.restart(Ends::Killed);
    assert!(current(desk.model(), &id()).is_none());
    rests(&mut desk);
    let next = current(desk.model(), &id()).unwrap();
    assert_eq!(next.package, b);
    assert_ne!(next, old);
    fs.put(copy.path().join("worker/main.js"), "changed()");
    desk.restart(Ends::Killed);
    rests(&mut desk);
    assert!(current(desk.model(), &id()).is_none());
}

#[test]
fn paused_and_corrupt_block_agent_auto_approval() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    level(&mut desk, &mut user, Level::Free);
    ask(&mut desk, &mut user, PluginPauseAll { paused: true }).unwrap();
    let proposed = ask(&mut desk, &mut agent, propose(A)).unwrap();
    assert_eq!(proposed.current, None);
    assert!(current(desk.model(), &id()).is_none());
    // Resuming after a paused proposal must not start it without explicit review.
    ask(&mut desk, &mut user, PluginPauseAll { paused: false }).unwrap();
    let row = ask(&mut desk, &mut user, PluginList {}).unwrap().plugins.remove(0);
    assert_eq!((row.state, row.approved), (PluginState::WaitingForReview, None));
    assert!(current(desk.model(), &id()).is_none());

    // Corrupt persisted row sets paused fail-closed and also blocks auto-approval.
    let (mut desk, _, _) = running();
    desk.there.0.borrow_mut().store.insert(("plugins".into(), "\"corrupt\"".into()), "{}".into());
    desk.restart(Ends::Killed);
    rests(&mut desk);
    let mut user = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    level(&mut desk, &mut user, Level::Free);
    let other = PluginId::named("second").unwrap();
    let p = ask(&mut desk, &mut agent, PluginPropose { plugin: other.clone(), ..propose(&A.replace("sample", "second")) }).unwrap();
    assert_eq!(p.current, None);
    assert!(current(desk.model(), &other).is_none());
}

#[test]
fn master_off_blocks_agent_auto_approval() {
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    level(&mut desk, &mut user, Level::Free);
    assert!(!ask(&mut desk, &mut user, PluginList {}).unwrap().enabled);
    let proposed = ask(&mut desk, &mut agent, propose(A)).unwrap();
    assert_eq!((proposed.state, proposed.current), (PluginState::WaitingForReview, None));
    assert!(current(desk.model(), &id()).is_none());
    // Turning plugin support on later must not approve or run the waiting proposal without review.
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    let row = ask(&mut desk, &mut user, PluginList {}).unwrap().plugins.remove(0);
    assert_eq!((row.state, row.approved), (PluginState::WaitingForReview, None));
    assert!(current(desk.model(), &id()).is_none());
    // Turning plugin support back off also blocks auto-approval of a fresh proposal.
    ask(&mut desk, &mut user, PluginSetEnabled { on: false }).unwrap();
    let other = PluginId::named("second").unwrap();
    let second = ask(&mut desk, &mut agent, PluginPropose { plugin: other.clone(), ..propose(&A.replace("sample", "second")) }).unwrap();
    assert_eq!((second.state, second.current), (PluginState::WaitingForReview, None));
    assert!(current(desk.model(), &other).is_none());
}

#[test]
fn executable_file_seals_owner_only_and_hashes_any_exec_bit() {
    let (mut desk, mut user, _) = running();
    let (fs, root) = disk(&desk);
    let script = root.path().join("bin/run.sh");
    fs.put(&script, "#!/bin/sh\necho hi\n");
    fs.mode(&script, 0o755);
    let hash_755 = reload(&mut desk, &mut user).plugins[0].package;
    ask(&mut desk, &mut user, approve(hash_755)).unwrap();
    assert_eq!(current(desk.model(), &id()).unwrap().package, hash_755);
    let copy = package::copy(desk.model().engine.data(), &id(), hash_755).unwrap();
    assert_eq!(fs.thing(copy.path().join("bin/run.sh")).unwrap().mode & 0o777, 0o500);
    assert_eq!(fs.thing(copy.path().join("plugin.toml")).unwrap().mode & 0o777, 0o400);
    // Owner-only exec keeps the same hash as 0755; clearing all exec bits changes the hash.
    fs.mode(&script, 0o700);
    assert_eq!(ask(&mut desk, &mut user, PluginCheck {}).unwrap().plugins[0].package, hash_755);
    fs.mode(&script, 0o644);
    assert_ne!(ask(&mut desk, &mut user, PluginCheck {}).unwrap().plugins[0].package, hash_755);
}

#[test]
fn undoing_approved_source_after_newer_proposal_stops_it_and_preserves_agent_flag() {
    use crate::ledger::testing::{one, undoes};
    use deckhand_protocol::command::library::{LedgerKind, LedgerList};
    let mut desk = Desk::new();
    let mut user = desk.window();
    let mut agent = desk.agent(1, Level::Free);
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    level(&mut desk, &mut user, Level::Balanced);
    let first = ask(&mut desk, &mut agent, propose(A)).unwrap();
    assert_eq!(first.state, PluginState::Running);
    assert_eq!(current(desk.model(), &id()).unwrap().package, first.package);
    let second = ask(&mut desk, &mut agent, propose(B)).unwrap();
    assert_eq!(second.state, PluginState::WaitingForReview);
    let history = ask(&mut desk, &mut user, LedgerList { kind: Some(LedgerKind::Plugin), limit: None, after: None }).unwrap();
    let proposed: Vec<_> = history.changes.iter().filter(|c| c.action.as_str() == "proposed").map(|c| c.change).collect();
    assert_eq!(proposed.len(), 2);
    let c2 = proposed[0];
    let c1 = proposed[1];
    // Undoing newer waiting proposal c2 keeps A running and preserves by_agent across reload.
    undoes(&mut desk, &mut user, one(c2)).unwrap();
    assert_eq!(current(desk.model(), &id()).unwrap().package, first.package);
    let after_reload = reload(&mut desk, &mut user).plugins.remove(0);
    assert_eq!(after_reload.by_agent, Some(true));
    // Undoing c1 stops and holds A even though row.source was cleared by c2's undo.
    undoes(&mut desk, &mut user, one(c1)).unwrap();
    assert!(current(desk.model(), &id()).is_none());
    let final_row = ask(&mut desk, &mut user, PluginList {}).unwrap().plugins.remove(0);
    assert_eq!(final_row.state, PluginState::Disabled);
}

#[test]
pub(crate) fn metric_tail() {
    let (mut d, mut user, _) = running();
    let (fs, root) = disk(&d);
    let log = d.model().engine.data().inside("v2/commands.log").unwrap();
    let event = d.there.0.borrow().happened.iter().find(|s| s.contains("plugin.set_enabled")).unwrap().clone();
    fs.put(log.path(), format!("{event}\n{}\n{event}\n{event}\n", " ".repeat(2 << 20)));
    fs.put(root.path().join("plugin.toml"), A.replace("icon=", "metric='commands.plugin.set_enabled'\nicon="));
    reload(&mut d, &mut user);
    let metric = |d: &mut Desk, user: &mut Someone| ask(d, user, PluginList {}).unwrap().plugins.remove(0).promise.unwrap().now;
    assert_eq!(metric(&mut d, &mut user), Some(2.));
    fs.put(log.path(), format!("{event}\n"));
    d.later(Duration::from_secs(5));
    rests(&mut d);
    assert_eq!(metric(&mut d, &mut user), Some(1.));
}

const LOOK: &str = "id='sample'\nversion='1'\napi=1\ncapabilities=['display','ui_override']
[[themes]]
id='night'
title='Night'
file='ui/theme.json'
[[layouts]]
id='focus'
title='Focus'
file='ui/layout.json'
[[panes]]
id='compact'
title='Compact'
kind='panel'
entry='ui/main.js'
[[panel_overrides]]
panel='status_bar'
pane='compact'
title='Compact status'
";
fn look_files(text: &str) -> BTreeMap<String, String> {
    let mut files = make(text);
    for (path, content) in [("ui/theme.json", "{}"), ("ui/layout.json", "[]"), ("ui/main.js", "panel()"), ("ui/unlisted.json", "private")] {
        files.insert(path.into(), content.into());
    }
    files
}
#[test]
fn only_declared_panel_placements_and_local_resources() {
    let good = |files| Package::proposed(&id(), files).is_ok();
    assert!(good(look_files(LOOK)));
    for invalid in [
        LOOK.replace("'ui_override'", "'focus'"),
        LOOK.replace("status_bar", "settings"),
        LOOK.replace("pane='compact'", "pane='absent'"),
        LOOK.replace("'display'", "'display','exec'").replace("kind='panel'\nentry='ui/main.js'", "kind='terminal'\nargv=['show']"),
        format!("{LOOK}[[link_handlers]]\nid='open'\npattern='.'\npane='compact'\n"),
        format!("{LOOK}[[themes]]\nid='night'\ntitle='Second'\nfile='ui/theme.json'\n"),
        format!("{LOOK}[[panel_overrides]]\npanel='status_bar'\npane='compact'\ntitle='More'\n"),
        LOOK.split("[[panes]]").next().unwrap().replace("'display'", "'focus'"),
    ] {
        assert!(!good(look_files(&invalid)), "{invalid}");
    }
    for file in ["theme.json", "ui/../theme.json", "ui/a:b.json", "ui/b.js", "ui/a\\b.json"] {
        let mut files = look_files(&LOOK.replace("ui/theme.json", file));
        files.insert(file.into(), "{}".into());
        assert!(!good(files));
    }
    for file in ["ui/theme.json", "ui/layout.json"] {
        let mut files = look_files(LOOK);
        files.remove(file);
        assert!(!good(files.clone()));
        files.insert(file.into(), "{}\0".into());
        assert!(!good(files));
    }
}

#[test]
fn regression_disabling_plugin_deactivates_its_harness_rules() {
    use deckhand_protocol::{
        command::agents::{AgentRuleApprove, AgentRuleList, AgentRuleSet},
        plugin::PluginCapability,
        text::{HarnessId, Line},
    };

    let mut desk = Desk::with_adapters();
    let mut user = desk.window();
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    let mut agent = desk.agent(1, Level::Free);
    let hash = ask(&mut desk, &mut agent, propose(A)).unwrap().package;
    ask(&mut desk, &mut user, approve(hash)).unwrap();

    // Plugin proposes a harness rule, user approves it.
    let mut plug = desk.plugin("sample", &[PluginCapability::HarnessRules]);
    let codex: HarnessId = "codex".parse().unwrap();
    let set = ask(
        &mut desk,
        &mut plug,
        AgentRuleSet { harness: codex.clone(), row: Line::cleaned("codex"), min_version: Some(Line::cleaned("1.0.0")), install: None, update: None, status: None, why: None },
    )
    .unwrap();
    assert!(set.pending);
    ask(&mut desk, &mut user, AgentRuleApprove { rule: set.rule }).unwrap();
    assert_eq!(ask(&mut desk, &mut user, AgentRuleList {}).unwrap().rules.len(), 1);
    assert!(crate::harness::effective_min_version(desk.model(), &codex, "codex").is_some());

    // Disabling the plugin must immediately deactivate all rules it added.
    ask(&mut desk, &mut user, PluginDisable { which: OrAll::This(OnePlugin { plugin: id() }) }).unwrap();
    assert!(ask(&mut desk, &mut user, AgentRuleList {}).unwrap().rules.is_empty(), "disabling plugin must remove its harness rules");
    assert!(crate::harness::effective_min_version(desk.model(), &codex, "codex").is_none());
}

#[test]
fn regression_promote_retires_plugin_harness_rules() {
    use deckhand_protocol::{
        command::agents::{AgentRuleApprove, AgentRuleList, AgentRuleSet},
        plugin::PluginCapability,
        text::{HarnessId, Line},
    };

    let mut desk = Desk::with_adapters();
    let mut user = desk.window();
    ask(&mut desk, &mut user, PluginSetEnabled { on: true }).unwrap();
    let mut agent = desk.agent(1, Level::Free);
    let hash1 = ask(&mut desk, &mut agent, propose(A)).unwrap().package;
    ask(&mut desk, &mut user, approve(hash1)).unwrap();

    // Plugin proposes a harness rule, user approves it.
    let mut plug = desk.plugin("sample", &[PluginCapability::HarnessRules]);
    let codex: HarnessId = "codex".parse().unwrap();
    let set = ask(
        &mut desk,
        &mut plug,
        AgentRuleSet { harness: codex.clone(), row: Line::cleaned("codex"), min_version: Some(Line::cleaned("1.0.0")), install: None, update: None, status: None, why: None },
    )
    .unwrap();
    ask(&mut desk, &mut user, AgentRuleApprove { rule: set.rule }).unwrap();
    assert_eq!(ask(&mut desk, &mut user, AgentRuleList {}).unwrap().rules.len(), 1);
    assert!(crate::harness::effective_min_version(desk.model(), &codex, "codex").is_some());

    // Promoting an upgrade with `enabled = false` goes through versions::Promote -> holds::retire and must clear prior plugin rules!
    let disabled_v2 = A.replace("version='a'\n", "version='b'\nenabled=false\n");
    let hash2 = ask(&mut desk, &mut agent, propose(&disabled_v2)).unwrap().package;
    ask(&mut desk, &mut user, approve(hash2)).unwrap();
    assert!(ask(&mut desk, &mut user, AgentRuleList {}).unwrap().rules.is_empty(), "versions::Promote / holds::retire must clear prior plugin harness rules");
    assert!(crate::harness::effective_min_version(desk.model(), &codex, "codex").is_none());
}
