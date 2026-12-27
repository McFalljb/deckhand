//! Opening and closing sessions, file-only session pending-open lifecycle,
//! `project.forget_missing`, `worktree.remove`, `worktree.session`, and `dock.create`.

use std::time::Duration;

use deckhand_files::transcript::Harness;
use deckhand_protocol::{
    activity::Exit,
    caller::{AgentRole, Caller},
    command::{
        desk::{ConfirmAccept, ConfirmCancel, DocDecision, ProjectForgetMissing, ProjectRescan, SessionClose, SessionOpen, UnsavedFate, WorktreeRemove, WorktreeSession},
        files::{DocState, DockCreate, DockMethod, DockResource},
    },
    error::ErrorCode,
    id::{AgentId, ConversationId, DocId, TabId},
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    policy::{Level, Reach},
    text::{FileArg, HarnessId, Line},
    view::ViewName,
    which::{Everything, OrAll, TheseProjects, Yes},
};

use super::agents::Hand;
use super::*;
use crate::{
    docs::Docs,
    engine::{
        testing::{Heard::*, always, finished, may, on_disk},
        tokens::{Gets, Token},
    },
    launch,
    model::place::Place,
    terminal::{self, Terminals},
    workspace::{self, OpenIn, Workspace, testing as ws_test},
};

fn finished_reply<C: deckhand_protocol::command::CommandArgs>(desk: &mut Desk, window: &mut Someone) -> C::Reply {
    let mut got = desk.hears(window).into_iter().filter_map(|m| match m {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
        _ => None,
    });
    got.next().expect("expected final or finished reply").read::<C>().expect("reply decoded")
}

#[test]
fn session_close_asks_once_catches_shared_unsaved_docs_and_closes_atomically() {
    let mut desk = Desk::new();
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Tabs, ViewName::Sessions, ViewName::Confirmations]);

    let file = "/w/shared.md";
    desk.there.0.borrow().files.put(file, b"orig");
    let disk = on_disk(desk.there.0.borrow().files.get(file).as_deref());
    let child1 = ChildKey::new(11).unwrap();
    let child2 = ChildKey::new(12).unwrap();

    let mut session = None;
    desk.does(|cx| {
        cx.model[Workspace].allow(Place::new("/w").unwrap(), true, false);
        cx.model[Terminals].put(child1, "vite");
        cx.model[Terminals].put(child2, "cargo");
        let s = begin(cx, false);
        opens_one(cx, s, 1, Tab { session: s, title: Words::new("web"), child: Some(11), kind: Kind::Shell, stays: true, agent: None }, Front::Keys);
        opens_one(cx, s, 2, Tab { session: s, title: Words::new("api"), child: Some(12), kind: Kind::Shell, stays: false, agent: None }, Front::Shown);
        opens_one(cx, s, 3, Tab { session: s, title: Words::new("docA"), child: None, kind: Kind::Doc, stays: false, agent: None }, Front::Shown);
        opens_one(cx, s, 4, Tab { session: s, title: Words::new("docB"), child: None, kind: Kind::Doc, stays: false, agent: None }, Front::Shown);
        // Put the SAME unsaved doc in TWO tabs of this session (neither tab alone would report it as lost!).
        cx.model[Docs].put(DocId::here(1), Place::new(file).unwrap(), "edited-twice", 5, disk.clone(), TabId::here(3));
        // Second tab also shows the same file:
        cx.model[Docs].put(DocId::here(1), Place::new(file).unwrap(), "edited-twice", 5, disk, TabId::here(4));
        session = Some(s);
    });
    let session = session.unwrap();
    assert!(desk.model()[Docs].lost_with(TabId::here(3)).is_empty(), "single tab alone isn't the only view");
    assert_eq!(desk.model()[Docs].lost_with_tabs(&[TabId::here(3), TabId::here(4)]), [DocId::here(1)], "whole session loses the shared doc");

    // 1. Declining confirmation changes NOTHING.
    desk.asks(&mut window, SessionClose { session, comments: None, unsaved: None });
    let Asks(ask, words, Some(_)) = desk.answer(&mut window) else { panic!("expected combined warning") };
    assert!(words.contains("vite still runs in web") && words.contains("cargo still runs in api"), "single warning combines all tabs: {words}");
    desk.asks(&mut window, ConfirmCancel { ask });
    assert_eq!(desk.heard(&mut window), [Done, finished(Refused(ErrorCode::Declined))]);
    assert!(desk.model()[Sessions].session(session).is_ok());

    // 2. Confirming WITHOUT unsaved decision refuses BEFORE stopping any program or closing any tab!
    desk.asks(&mut window, SessionClose { session, comments: None, unsaved: None });
    let Asks(ask, _, Some(token)) = desk.answer(&mut window) else { panic!("expected ask") };
    desk.asks(&mut window, ConfirmAccept { ask, token });
    let said = desk.heard(&mut window);
    let [Done, Called(call1)] = said[..] else { panic!("expected first DocState call: {said:?}") };
    let state_json = r#"{"doc":"doc_1","path":"/w/shared.md","rev":5,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":12}"#;
    desk.answers(&window, call1, Final::ok::<DocState>(&serde_json::from_str(state_json).unwrap()));
    let said = desk.heard(&mut window);
    let [Called(call2)] = said[..] else { panic!("expected second DocState call: {said:?}") };
    desk.answers(&window, call2, Final::ok::<DocState>(&serde_json::from_str(state_json).unwrap()));
    assert_eq!(desk.answer(&mut window), finished(Refused(ErrorCode::UnsavedChanges)));
    assert!(!desk.model()[Terminals].is_stopping(child1) && !desk.model()[Terminals].is_stopping(child2), "refusal before first act stops nothing");
    assert!(desk.model()[Sessions].session(session).is_ok(), "session stays intact");

    // 3. Confirming WITH Save decision flushes, saves, stops both programs, and closes atomically!
    let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 5_u32.into(), then: UnsavedFate::Save }]);
    desk.asks(&mut window, SessionClose { session, comments: None, unsaved });
    let Asks(ask, _, Some(token)) = desk.answer(&mut window) else { panic!("expected ask") };
    desk.asks(&mut window, ConfirmAccept { ask, token });
    let said = desk.heard(&mut window);
    let [Done, Called(call1)] = said[..] else { panic!("{said:?}") };
    desk.answers(&window, call1, Final::ok::<DocState>(&serde_json::from_str(state_json).unwrap()));
    let said = desk.heard(&mut window);
    let [Called(call2)] = said[..] else { panic!("{said:?}") };
    desk.answers(&window, call2, Final::ok::<DocState>(&serde_json::from_str(state_json).unwrap()));
    desk.works("Save");
    assert_eq!(desk.there.0.borrow().files.get(file).unwrap(), b"edited-twice");
    assert!(desk.model()[Terminals].is_stopping(child1));
    desk.does(|cx| terminal::exited(cx, child1, Exit::Code(0)));
    assert!(desk.model()[Terminals].is_stopping(child2));
    desk.does(|cx| terminal::exited(cx, child2, Exit::Code(0)));
    assert_eq!(desk.answer(&mut window), finished(Done));
    assert!(desk.model()[Sessions].session(session).is_err(), "session closed");
    assert!(desk.model()[Sessions].tabs.is_empty(), "all tabs closed");
}

#[test]
fn session_close_refuses_atlas_and_own_session_for_non_user() {
    let mut desk = Desk::new();
    let mut window = looks(&mut desk);
    let mut pair = None;
    desk.does(|cx| {
        may(cx, 7, Level::Free, Some(Reach::AllLocal));
        pair = Some((begin(cx, true), opens(cx, [1])));
    });
    let (atlas, normal) = pair.unwrap();

    // Atlas can never be closed, not even by the user.
    desk.asks(&mut window, SessionClose { session: atlas, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::NotNow));

    // An agent inside its own session cannot close its own session.
    let mut own = desk.program(Token { caller: Caller::Agent { agent: AgentId::here(7), role: AgentRole::TabAgent }, gets: Gets::Nothing, tab: None, session: Some(normal), good: always() });
    desk.asks(&mut own, SessionClose { session: normal, comments: None, unsaved: None });
    assert!(matches!(desk.answer(&mut own), Refused(ErrorCode::NotNow | ErrorCode::UserOnly)));
}

#[test]
fn file_only_session_stays_alive_during_open_reaps_after_30s_and_never_resurrects() {
    let mut desk = Desk::new();
    let mut session = None;
    desk.does(|cx| {
        let s = begin(cx, false);
        cx.model[Sessions].sessions.change(&s).unwrap().unkept = true;
        opens_one(cx, s, 1, a_tab(s, Kind::Doc, false), Front::Keys);
        session = Some(s);
    });
    let session = session.unwrap();

    // Start an in-flight open into the file-only session, then close its only tab.
    let mut ticket = None;
    desk.does(|cx| ticket = Some(begin_open(cx, session).unwrap()));
    let ticket = ticket.unwrap();
    desk.does(|cx| {
        let closes = Closes { tabs: vec![tab(1)], session: None, comments: None, after: cx.unit() };
        change(cx, session, Change::Close(closes)).unwrap();
    });
    assert!(desk.model()[Sessions].session(session).is_ok(), "file-only session stays alive while an open is under way");

    // Advance 31s -> 30s reaper closes the abandoned empty session.
    desk.later(Duration::from_secs(31));
    assert!(desk.model()[Sessions].session(session).is_err(), "abandoned empty file-only session reaped after 30s");

    // Late answer after session closed NEVER resurrects the session!
    let mut late = None;
    desk.does(|cx| late = Some(finish_open(cx, session, ticket)));
    assert_eq!(late.unwrap().unwrap_err().code(), ErrorCode::NotFound);
    assert!(desk.model()[Sessions].session(session).is_err());
}

#[test]
fn session_open_resumes_from_history_and_focuses_live_conversation() {
    let mut hand = Hand::new();
    let disk = ws_test::files(&hand.desk);
    disk.folder("/work/site");
    let project = ws_test::adds(&mut hand.desk, &mut hand.window, "/work/site").unwrap();
    let header = "{\"type\":\"session\",\"id\":\"hist1\",\"cwd\":\"/work/site\",\"timestamp\":\"2026-02-03T01:02:03Z\"}\n";
    disk.put("/accounts/main/sessions/site/hist1.jsonl", header);
    disk.put("/home/ada/.scripted/talks/hist1", "1");
    let root = ConversationsIn { harness: "scripted".parse().unwrap(), account: None, folder: Place::new("/accounts/main/sessions").unwrap(), format: Harness::Pi };
    hand.desk.does(|cx| conversations_in(cx, vec![root]));
    hand.desk.works("Discover(");
    while hand.desk.is_at_work("ReadChats(") {
        hand.desk.works("ReadChats(");
    }
    ws_test::looks(&mut hand.desk);

    let conv = ConversationId::named("hist1").unwrap();
    // 1. First SessionOpen resumes the conversation from history into a new session!
    hand.desk.asks(&mut hand.window, SessionOpen { conversation: conv.clone(), project: Some(project), size: None });
    hand.looked();
    let child = hand.runs();
    let _ = child;
    let opened = finished_reply::<SessionOpen>(&mut hand.desk, &mut hand.window);
    assert!(opened.tab.is_some());

    // 2. Second SessionOpen on the now-live conversation focuses it without starting a second agent!
    let before_sessions = hand.desk.model()[Sessions].sessions.len();
    hand.desk.asks(&mut hand.window, SessionOpen { conversation: conv, project: Some(project), size: None });
    let again = finished_reply::<SessionOpen>(&mut hand.desk, &mut hand.window);
    assert_eq!(again, opened);
    assert_eq!(hand.desk.model()[Sessions].sessions.len(), before_sessions);
}

#[test]
fn project_forget_missing_forgets_only_unused_missing_projects() {
    let mut desk = Desk::new();
    let [gone_unused, gone_open] = ws_test::projects(&mut desk, ["/w/gone1", "/w/gone2"]);
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Projects]);

    // Open a session in `gone_open` so it is in use.
    desk.does(|cx| {
        let s = begin(cx, false);
        works_in(cx, s, OpenIn { folder: Place::new("/w/gone2").unwrap(), project: Some(gone_open), alone: false });
    });
    // Remove both folders on disk and rescan so both are marked missing.
    desk.there.0.borrow().files.delete("/w/gone1");
    desk.there.0.borrow().files.delete("/w/gone2");
    desk.asks(&mut window, ProjectRescan {});
    assert_eq!(desk.answer(&mut window), Pending);
    ws_test::looks(&mut desk);
    assert_eq!(desk.answer(&mut window), finished(Done));
    desk.hears(&mut window);

    // Forget missing (all) -> forgets only `gone_unused`, keeps `gone_open`!
    desk.asks(&mut window, ProjectForgetMissing { which: OrAll::All(Everything { all: Yes }) });
    let reply = desk.reply::<ProjectForgetMissing>(&mut window);
    assert_eq!(reply.count.get(), 1);
    assert!(workspace::is_listed(desk.model(), gone_unused).is_err());
    assert!(workspace::is_listed(desk.model(), gone_open).is_ok());

    // Named list on already-forgotten returns 0.
    desk.asks(&mut window, ProjectForgetMissing { which: OrAll::This(TheseProjects { projects: vec![gone_unused].try_into().unwrap() }) });
    let reply2 = desk.reply::<ProjectForgetMissing>(&mut window);
    assert_eq!(reply2.count.get(), 0);
}

#[test]
fn worktree_session_starts_default_or_explicit_harness_in_checkout() {
    let mut hand = Hand::new();
    let disk = ws_test::files(&hand.desk);
    disk.folder("/work/repo");
    let project = ws_test::adds(&mut hand.desk, &mut hand.window, "/work/repo").unwrap();
    disk.folder("/work/repo/sub");

    // WorktreeSession without explicit harness picks the default registered harness (`scripted`).
    hand.desk.asks(&mut hand.window, WorktreeSession { project, path: FileArg::new("/work/repo/sub").unwrap(), harness: None, use_default_for_now: None, size: None });
    hand.looked();
    let _child = hand.runs();
    let reply = finished_reply::<WorktreeSession>(&mut hand.desk, &mut hand.window);
    assert!(reply.tab.is_some());
    assert_eq!(hand.desk.model()[Sessions].session(reply.session).unwrap().works_in().unwrap().folder.told().as_str(), "/work/repo/sub");

    // Path outside the project is refused with OutsideProject!
    disk.folder("/work/other");
    hand.desk.does(|cx| cx.model[Workspace].allow(Place::new("/work/other").unwrap(), true, false));
    hand.desk
        .asks(&mut hand.window, WorktreeSession { project, path: FileArg::new("/work/other").unwrap(), harness: Some(HarnessId::new("scripted").unwrap()), use_default_for_now: None, size: None });
    hand.desk.works("LooksIn {");
    assert_eq!(hand.desk.heard(&mut hand.window), [Pending, finished(Refused(ErrorCode::OutsideProject))]);
}

#[test]
fn dock_create_with_open_true_opens_a_session_in_the_dock() {
    let mut desk = Desk::new();
    let disk = ws_test::files(&desk);
    disk.put("/w/site/a.txt", "hello");
    desk.does(|cx| {
        launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into());
        cx.model[Workspace].allow(Place::new("/w/site").unwrap(), true, false);
    });
    let mut window = desk.window();
    desk.watch(&mut window, &[ViewName::Sessions, ViewName::Projects]);
    desk.asks(
        &mut window,
        DockCreate {
            name: Some(Line::cleaned("Lab")),
            resources: Some(vec![DockResource { alias: Line::cleaned("site"), method: DockMethod::Copy, source: FileArg::new("/w/site").unwrap(), branch: None }]),
            recipe: None,
            open: Some(true),
        },
    );
    loop {
        let next = desk.there.0.borrow().jobs.values().next().map(|j| format!("{j:?}"));
        let Some(job) = next else { break };
        desk.works(&job);
    }
    let reply = finished_reply::<DockCreate>(&mut desk, &mut window);
    assert!(reply.project.is_some(), "dock project added");
    let session = reply.session.expect("dock.create open=true opened a session");
    let row = desk.model()[Sessions].session(session).unwrap();
    assert_eq!(row.works_in().unwrap().project, reply.project);
    assert_eq!(row.works_in().unwrap().folder.told().as_str(), reply.folder.unwrap().as_str());
}

#[test]
fn worktree_remove_closes_open_sessions_with_confirmation_before_cleanup() {
    let mut desk = Desk::new();
    let disk = ws_test::files(&desk);
    ws_test::repository(&disk, "/w/repo", &["/w/wt-fix"]);
    desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into()));
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Sessions, ViewName::Confirmations]);
    let _project = ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();

    let child = ChildKey::new(77).unwrap();
    let wt = "/w/wt-fix";
    let mut session = None;
    desk.does(|cx| {
        cx.model[Terminals].put(child, "npm");
        let s = begin(cx, false);
        works_in(cx, s, OpenIn { folder: Place::new(wt).unwrap(), project: None, alone: true });
        opens_one(cx, s, 1, Tab { session: s, title: Words::new("dev"), child: Some(77), kind: Kind::Shell, stays: true, agent: None }, Front::Keys);
        session = Some(s);
    });
    let session = session.unwrap();

    // 1. WorktreeRemove warns about the running program in the open session; declining changes nothing!
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new(wt).unwrap(), unsaved: None });
    let Asks(ask, words, Some(_)) = desk.answer(&mut window) else { panic!("expected warning about open session") };
    assert!(words.contains("npm still runs in dev"), "{words}");
    desk.asks(&mut window, ConfirmCancel { ask });
    assert_eq!(desk.heard(&mut window), [Done, finished(Refused(ErrorCode::Declined))]);
    assert!(desk.model()[Sessions].session(session).is_ok(), "declining leaves session open");

    // 2. Confirming stops the running program and closes the session before delegating to workspace::clean_up!
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new(wt).unwrap(), unsaved: None });
    let Asks(ask, _, Some(token)) = desk.answer(&mut window) else { panic!("expected warning") };
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    assert!(desk.model()[Terminals].is_stopping(child), "open session's running program is stopped first");
    desk.does(|cx| terminal::exited(cx, child, Exit::Code(0)));
    // Session is now closed cleanly, and workspace::clean_up started InspectCheckout!
    assert!(desk.model()[Sessions].session(session).is_err(), "open session closed before git cleanup");
    assert!(desk.is_at_work("InspectCheckout"), "workspace::clean_up inspecting checkout after closing session");
}
