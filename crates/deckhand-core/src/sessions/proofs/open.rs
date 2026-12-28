//! Opening and closing sessions, file-only session pending-open lifecycle,
//! `project.forget_missing`, `worktree.remove`, `worktree.session`, and `dock.create`.

use std::time::Duration;

use deckhand_files::transcript::Harness;
use deckhand_protocol::{
    activity::Exit,
    caller::{AgentRole, Caller},
    command::{
        agents::{AgentPlace, AgentStart, AsChild},
        desk::{ConfirmAccept, ConfirmCancel, DocDecision, ProjectForgetMissing, ProjectRescan, SessionClose, SessionOpen, ShellOpen, TabClose, UnsavedFate, WorktreeRemove, WorktreeSession},
        files::{DocState, DockCreate, DockMethod, DockResource, FileOpen},
    },
    error::ErrorCode,
    id::{AgentId, ConversationId, DocId, TabId},
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    policy::{Level, Reach},
    text::{FileArg, HarnessId, Line, Text},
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
    harness::{self, Give, What},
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
fn reservations_survive_last_tab_until_real_file_placement() {
    for (close, inferred) in [(false, false), (true, false), (false, true), (true, true)] {
        let mut desk = Desk::new();
        let mut window = looks(&mut desk);
        desk.there.0.borrow().files.put("/w/next", b"ok");
        let session = desk
            .tries(|cx| {
                cx.model[Workspace].allow(Place::new("/w").unwrap(), true, false);
                let of = workspace::project_for(cx.model, cx.caller, &Place::new("/w/next").unwrap()).unwrap();
                let session = files_session(cx, of);
                opens_one(cx, session, 80, a_tab(session, Kind::Doc, false), Front::Keys);
                Ok(session)
            })
            .unwrap();
        for name in ["/w/missing", "/w/next"] {
            let target = (!inferred).then_some(session);
            desk.asks(&mut window, FileOpen { path: FileArg::new(name).unwrap(), session: target, line: None, column: None, preview: None, background: None, unsaved: None });
            assert_eq!(desk.answer(&mut window), Pending);
        }
        desk.asks(&mut window, TabClose { tab: tab(80), comments: None, unsaved: None });
        assert_eq!(desk.answer(&mut window), Done);
        desk.works("/missing)");
        assert_eq!(desk.answer(&mut window), finished(Refused(ErrorCode::NotFound)));
        assert!(desk.model()[Sessions].session(session).is_ok());
        if close {
            desk.asks(&mut window, SessionClose { session, comments: None, unsaved: None });
            assert_eq!(desk.answer(&mut window), Done);
        }
        desk.works("/next)");
        if close {
            assert_eq!(desk.answer(&mut window), finished(Refused(ErrorCode::NotFound)));
            assert!(desk.model()[Sessions].session(session).is_err());
        } else {
            assert_eq!(finished_reply::<FileOpen>(&mut desk, &mut window).session, session);
            assert_eq!(desk.model()[Sessions].layout(session).unwrap().tabs.len(), 1);
        }
    }
}

#[test]
fn pending_shell_occupies_a_failed_agents_empty_session() {
    let mut hand = Hand::new();
    assert_eq!(hand.asks(super::agents::start(None)), Pending);
    hand.looked();
    hand.desk.holder(|h| h.reads_all());
    let child = hand.desk.there.0.borrow().holder.starting()[0];
    let session = hand.desk.model()[Sessions].tabs.iter().next().unwrap().1.session;
    hand.desk.there.0.borrow().files.folder("/w");
    hand.desk.does(|cx| cx.model[Workspace].allow(Place::new("/w").unwrap(), true, false));
    assert_eq!(hand.asks(ShellOpen { session, folder: Some(FileArg::new("/w").unwrap()), pane: None, size: None }), Pending);
    hand.desk.holder(|h| vec![h.fails(child, deckhand_holder_wire::record::Step::Program, 2)]);
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::NotFound)));
    assert!(hand.desk.model()[Sessions].layout(session).unwrap().tabs.is_empty());
    hand.desk.works("LooksIn {");
    hand.runs();
    assert_eq!(finished_reply::<ShellOpen>(&mut hand.desk, &mut hand.window).session, session);
}

#[test]
fn file_only_session_stays_alive_during_open_reaps_after_30s_and_never_resurrects() {
    let mut desk = Desk::new();
    let mut session = None;
    desk.does(|cx| {
        let s = files_session(cx, OpenIn { folder: Place::new("/w").unwrap(), project: None, alone: true });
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

    // Another ticket keeps the session, not the permission of the first one.
    desk.later(Duration::from_secs(15));
    desk.does(|cx| {
        begin_open(cx, session).unwrap();
    });
    desk.later(Duration::from_secs(16));
    assert_eq!(desk.tries(|cx| finish_open(cx, session, ticket)).unwrap_err().code(), ErrorCode::Stale);
    assert!(desk.model()[Sessions].session(session).is_ok());
    desk.later(Duration::from_secs(15));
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
    ws_test::repository(&disk, "/work/repo", &["/work/wt-fix"]);
    let project = ws_test::adds(&mut hand.desk, &mut hand.window, "/work/repo").unwrap();

    // WorktreeSession without explicit harness picks the default registered harness (`scripted`).
    hand.desk.asks(&mut hand.window, WorktreeSession { project, path: FileArg::new("/work/wt-fix").unwrap(), harness: None, use_default_for_now: None, size: None });
    hand.looked();
    let _child = hand.runs();
    let reply = finished_reply::<WorktreeSession>(&mut hand.desk, &mut hand.window);
    assert!(reply.tab.is_some());
    assert_eq!(hand.desk.model()[Sessions].session(reply.session).unwrap().works_in().unwrap().folder.told().as_str(), "/work/wt-fix");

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

fn git_repo(work_tree: &str, git_dir: &str, common_dir: &str) -> crate::engine::io::git::Found {
    let repository: crate::engine::io::git::Repository = serde_json::from_value(serde_json::json!({ "work_tree": work_tree, "git_dir": git_dir, "common_dir": common_dir })).unwrap();
    crate::engine::io::git::Found { repository, is_redirected: false }
}

fn git_ok(out: &str) -> Result<crate::engine::io::git::Answer, deckhand_protocol::error::Refusal> {
    Ok(crate::engine::io::git::Answer { code: Some(0), out: out.as_bytes().to_vec(), errors: String::new() })
}

fn script_inspect(desk: &Desk, main: &str, wt: &str, branch: &str) {
    inspection(desk, main, wt, branch, "clean");
}
fn inspection(desk: &Desk, main: &str, wt: &str, branch: &str, condition: &'static str) {
    let git = desk.there.0.borrow().answers.clone();
    let wt_git = format!("{main}/.git/worktrees/{branch}");
    let common = format!("{main}/.git");
    let wt_s = wt.to_owned();
    let lock = if condition == "locked" { "locked\0" } else { "" };
    let commit = if condition == "stale" { "cccc" } else { "bbbb" };
    let list = format!("worktree {main}\0HEAD aaaa\0branch refs/heads/main\0\0worktree {wt}\0HEAD {commit}\0branch refs/heads/{branch}\0{lock}\0");
    git.to(&format!("find {wt}"), move || Ok(Some(git_repo(&wt_s, &wt_git, &common))));
    git.to(&format!("{wt}: worktree list --porcelain -z"), move || git_ok(&list));
    let main_s = main.to_owned();
    let common = format!("{main}/.git");
    git.to(&format!("find {main}"), move || Ok(Some(git_repo(&main_s, &common, &common))));
    if matches!(condition, "locked" | "stale") {
        return;
    }
    git.to(&format!("{wt}: status --porcelain=v1 -z --untracked-files=all --ignored=matching"), move || git_ok(if condition == "dirty" { "?? file\0" } else { "" }));
    if condition == "dirty" {
        return;
    }
    git.to(&format!("{wt}: rev-list --count HEAD --not --branches --tags --remotes"), || git_ok("0\n"));
    git.to(&format!("{main}: symbolic-ref -q refs/remotes/origin/HEAD"), || git_ok("refs/remotes/origin/main\n"));
    git.to(&format!("{main}: show-ref --verify -q refs/heads/main"), || git_ok(""));
    git.to(&format!("{main}: merge-base --is-ancestor refs/heads/{branch} refs/heads/main"), move || {
        let mut answer = git_ok("")?;
        if condition == "unmerged" {
            answer.code = Some(1);
        }
        Ok(answer)
    });
}

fn script_remove_checkout(desk: &Desk, main: &str, wt: &str, branch: &str) {
    script_inspect(desk, main, wt, branch);
    let git = desk.there.0.borrow().answers.clone();
    git.to(&format!("{main}: worktree remove -- {wt}"), crate::engine::testing::answers::done);
    git.to(&format!("{main}: rev-parse --verify --quiet refs/heads/{branch}"), || git_ok("bbbb\n"));
    git.to(&format!("{main}: branch -d -- {branch}"), crate::engine::testing::answers::done);
}

#[test]
fn checkout_refuses_unremovable_trees_before_confirmation() {
    for condition in ["dirty", "locked", "unmerged"] {
        let mut desk = Desk::new();
        let mut window = looks(&mut desk);
        ws_test::repository(&ws_test::files(&desk), "/w/repo", &["/w/wt"]);
        desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into()));
        ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();
        inspection(&desk, "/w/repo", "/w/wt", "wt", condition);
        desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt").unwrap(), unsaved: None });
        assert_eq!(desk.answer(&mut window), Pending);
        desk.works("InspectCheckout");
        assert_eq!(desk.heard(&mut window), [finished(Refused(ErrorCode::NotNow))], "{condition}");
        assert!(desk.question(&mut window).is_none());
    }
}

#[test]
fn checkout_busy_and_session_approval_does_not_cover_a_replaced_queue_during_doc_state() {
    let mut hand = Hand::new();
    let disk = ws_test::files(&hand.desk);
    ws_test::repository(&disk, "/w/repo", &["/w/wt"]);
    ws_test::adds(&mut hand.desk, &mut hand.window, "/w/repo").unwrap();
    let started = hand.starts(super::agents::start(None));
    let session = started.session.unwrap();
    hand.turn(started.agent, true);
    let queue = |cx: &mut crate::engine::Cx<'_>, text: &str| harness::give(cx, started.agent, Give { what: What::Prompt(Text::new(text).unwrap()), within: None }).unwrap();
    let held = hand
        .desk
        .tries(|cx| {
            works_in(cx, session, OpenIn { folder: Place::new("/w/wt").unwrap(), project: None, alone: true });
            opens_one(cx, session, 81, a_tab(session, Kind::Doc, false), Front::Keys);
            cx.model[Docs].put(DocId::here(1), Place::new("/w/repo/a").unwrap(), "x", 1, on_disk(None), tab(81));
            Ok(queue(cx, "before"))
        })
        .unwrap();
    let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 1.into(), then: UnsavedFate::Discard }]);
    assert_eq!(hand.asks(WorktreeRemove { path: FileArg::new("/w/wt").unwrap(), unsaved: unsaved.clone() }), Refused(ErrorCode::Busy));
    assert!(!hand.desk.is_at_work("InspectCheckout"));
    let Asks(ask, _, Some(token)) = hand.asks(SessionClose { session, comments: None, unsaved }) else { panic!() };
    hand.desk.asks(&mut hand.window, ConfirmAccept { ask, token });
    let [Done, Called(call)] = hand.desk.heard(&mut hand.window)[..] else { panic!() };
    hand.desk.does(|cx| {
        harness::take_back(cx, held);
        queue(cx, "after");
    });
    let state = r#"{"doc":"doc_1","path":"/w/repo/a","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":1}"#;
    hand.desk.answers(&hand.window, call, Final::ok::<DocState>(&serde_json::from_str(state).unwrap()));
    assert_eq!(hand.desk.heard(&mut hand.window), [finished(Refused(ErrorCode::Stale))]);
    assert_eq!(harness::held_count(hand.desk.model(), started.agent), 1);
    assert!(hand.desk.model()[Sessions].session(session).is_ok() && !hand.desk.is_at_work("Checkout {"));
}

#[test]
fn checkout_rechecks_membership_across_a_save_and_inspection() {
    for late in ["save", "inspect"] {
        let mut desk = Desk::new();
        let mut window = looks(&mut desk);
        let disk = ws_test::files(&desk);
        ws_test::repository(&disk, "/w/repo", &["/w/wt"]);
        desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into()));
        ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();
        let folder = OpenIn { folder: Place::new("/w/wt").unwrap(), project: None, alone: true };
        let session = desk
            .tries(|cx| {
                let id = begin(cx, false);
                works_in(cx, id, folder.clone());
                opens_one(cx, id, 81, a_tab(id, Kind::Doc, false), Front::Keys);
                cx.model[Docs].put(DocId::here(1), Place::new("/w/repo/a").unwrap(), "x", 1, on_disk(None), tab(81));
                Ok(id)
            })
            .unwrap();
        for _ in 0..4 {
            script_inspect(&desk, "/w/repo", "/w/wt", "wt");
        }
        let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 1.into(), then: UnsavedFate::Save }]);
        desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt").unwrap(), unsaved });
        assert_eq!(desk.answer(&mut window), Pending);
        desk.works("InspectCheckout");
        let (ask, _, token) = desk.question(&mut window).unwrap();
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!(desk.answer(&mut window), Done);
        desk.works("InspectCheckout");
        let Called(call) = desk.answer(&mut window) else { panic!() };
        let state = r#"{"doc":"doc_1","path":"/w/repo/a","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":1}"#;
        desk.answers(&window, call, Final::ok::<DocState>(&serde_json::from_str(state).unwrap()));
        desk.works("InspectCheckout");
        if late == "inspect" {
            desk.works("Save");
        }
        let other = desk
            .tries(|cx| {
                let id = begin(cx, false);
                works_in(cx, id, folder);
                Ok(id)
            })
            .unwrap();
        desk.works(if late == "inspect" { "InspectCheckout" } else { "Save" });
        assert_eq!(desk.answer(&mut window), finished(Refused(ErrorCode::Interrupted)));
        assert_eq!(disk.get("/w/repo/a").unwrap(), b"x");
        assert!(!desk.is_at_work("Checkout {") && [session, other].into_iter().all(|id| desk.model()[Sessions].session(id).is_ok()));
    }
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

    // 1. WorktreeRemove inspects checkout first, combines checkout + running session warning; declining changes nothing!
    script_inspect(&desk, "/w/repo", wt, "wt-fix");
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new(wt).unwrap(), unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending);
    desk.works("InspectCheckout");
    let (ask, words, _) = desk.question(&mut window).expect("expected combined warning in Confirmations view");
    assert!(words.contains("npm still runs in dev") && words.contains("wt-fix"), "{words}");
    desk.asks(&mut window, ConfirmCancel { ask });
    assert_eq!(desk.heard(&mut window), [Done, finished(Refused(ErrorCode::Declined))]);
    assert!(desk.model()[Sessions].session(session).is_ok(), "declining leaves session open");

    // 2. Confirming inspects again, closes the session after confirmation, and completes Checkout!
    script_inspect(&desk, "/w/repo", wt, "wt-fix");
    script_inspect(&desk, "/w/repo", wt, "wt-fix");
    script_inspect(&desk, "/w/repo", wt, "wt-fix");
    script_remove_checkout(&desk, "/w/repo", wt, "wt-fix");
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new(wt).unwrap(), unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending);
    desk.works("InspectCheckout");
    let (ask, _, token) = desk.question(&mut window).expect("expected warning");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    desk.works("InspectCheckout");
    assert!(desk.model()[Terminals].is_stopping(child), "open session's running program is stopped after confirmation");
    desk.does(|cx| terminal::exited(cx, child, Exit::Code(0)));
    desk.works("InspectCheckout");
    assert!(desk.model()[Sessions].session(session).is_err(), "open session closed before git cleanup");
    desk.works("Checkout {");
    assert_eq!(desk.answer(&mut window), finished(Done));
}

#[test]
fn repro_worktree_remove_confirms_checkout_and_sessions_together_and_completes_end_to_end() {
    let mut desk = Desk::new();
    let disk = ws_test::files(&desk);
    ws_test::repository(&disk, "/w/repo", &["/w/wt-idle", "/w/wt-busy"]);
    desk.does(|cx| {
        launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into());
    });
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Sessions, ViewName::Confirmations]);
    let project = ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();
    let _ = project;
    ws_test::looks(&mut desk);

    // Case 1: user removing worktree with an open IDLE session (PREFLIGHT = true under AGREED_HERE!)
    let mut idle_session = None;
    desk.does(|cx| {
        let s = begin(cx, false);
        works_in(cx, s, OpenIn { folder: Place::new("/w/wt-idle").unwrap(), project: None, alone: true });
        idle_session = Some(s);
    });
    let idle_session = idle_session.unwrap();
    script_inspect(&desk, "/w/repo", "/w/wt-idle", "wt-idle");
    script_inspect(&desk, "/w/repo", "/w/wt-idle", "wt-idle");
    script_remove_checkout(&desk, "/w/repo", "/w/wt-idle", "wt-idle");
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-idle").unwrap(), unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending, "idle session worktree.remove starts read-only InspectCheckout under PREFLIGHT");
    desk.works("InspectCheckout");
    let (ask, words, token) = desk.question(&mut window).expect("expected checkout confirmation");
    assert!(words.contains("wt-idle"), "{words}");
    assert!(desk.model()[Sessions].session(idle_session).is_ok(), "session stays open until confirmation is accepted");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    desk.works("InspectCheckout");
    assert!(desk.model()[Sessions].session(idle_session).is_err(), "session closed after confirmation");
    desk.works("Checkout {");
    assert_eq!(desk.answer(&mut window), finished(Done));

    // After a program stops the checkout can be dirty. Refuse before closing the session.
    let child = ChildKey::new(78).unwrap();
    let mut busy_session = None;
    desk.does(|cx| {
        cx.model[Terminals].put(child, "npm");
        let s = begin(cx, false);
        works_in(cx, s, OpenIn { folder: Place::new("/w/wt-busy").unwrap(), project: None, alone: true });
        opens_one(cx, s, 1, Tab { session: s, title: Words::new("dev"), child: Some(78), kind: Kind::Shell, stays: true, agent: None }, Front::Keys);
        busy_session = Some(s);
    });
    let busy_session = busy_session.unwrap();
    script_inspect(&desk, "/w/repo", "/w/wt-busy", "wt-busy");
    script_inspect(&desk, "/w/repo", "/w/wt-busy", "wt-busy");
    inspection(&desk, "/w/repo", "/w/wt-busy", "wt-busy", "dirty");
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-busy").unwrap(), unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending, "inspects checkout first without mutating");
    desk.works("InspectCheckout");
    let (ask, words, token) = desk.question(&mut window).expect("expected ONE combined confirmation");
    assert!(words.contains("wt-busy") && words.contains("npm still runs in dev"), "single combined warning: {words}");
    assert!(desk.model()[Sessions].session(busy_session).is_ok(), "session untouched before confirmation");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    desk.works("InspectCheckout");
    assert!(desk.model()[Terminals].is_stopping(child), "running child stopped after confirmation");
    desk.does(|cx| terminal::exited(cx, child, Exit::Code(0)));
    assert!(desk.model()[Sessions].session(busy_session).is_ok(), "a fresh check precedes closing the tabs");
    desk.works("InspectCheckout");
    assert_eq!(desk.answer(&mut window), finished(Refused(ErrorCode::Interrupted)));
    assert!(desk.model()[Sessions].session(busy_session).is_ok() && !desk.is_at_work("Checkout {"));
}

#[test]
fn repro_session_close_confirmation_binds_composer_revision_membership_and_late_docs() {
    // Subcase A: replacing a held text (count stays 1, revision changes) must invalidate old approval.
    let mut hand = Hand::new();
    let started = hand.starts(super::agents::start(None));
    let session_a = started.session.unwrap();
    hand.turn(started.agent, true);
    hand.desk.watch(&mut hand.window, &[ViewName::Confirmations]);
    let mut first_id = None;
    hand.desk.does(|cx| {
        first_id = Some(harness::give(cx, started.agent, Give { what: What::Prompt(Text::new("first queued").unwrap()), within: None }).unwrap());
    });
    hand.desk.asks(&mut hand.window, SessionClose { session: session_a, comments: None, unsaved: None });
    let Asks(ask, _, Some(token)) = hand.desk.answer(&mut hand.window) else { panic!("expected confirmation") };
    // Replace queued text #1 with queued text #2 while confirmation waits (count still 1!).
    hand.desk.does(|cx| {
        harness::take_back(cx, first_id.unwrap());
        harness::give(cx, started.agent, Give { what: What::Prompt(Text::new("second queued").unwrap()), within: None }).unwrap();
    });
    hand.desk.asks(&mut hand.window, ConfirmAccept { ask, token });
    assert_eq!(hand.desk.answer(&mut hand.window), Done);
    let (ask2, _, _) = hand.desk.question(&mut hand.window).expect("replacing queued text must re-confirm instead of closing");
    assert_ne!(ask2, ask, "must issue a fresh confirmation for the new held-text revision");
    assert!(hand.desk.model()[Sessions].session(session_a).is_ok(), "session must NOT close on stale held-text approval");

    // Subcase B: adding a prompt-ready shell while confirmation waits must invalidate old approval.
    let mut desk = Desk::new();
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Sessions, ViewName::Confirmations]);
    let child1 = ChildKey::new(41).unwrap();
    let mut session = None;
    desk.does(|cx| {
        cx.model[Terminals].put(child1, "vite");
        let s = begin(cx, false);
        opens_one(cx, s, 1, Tab { session: s, title: Words::new("web"), child: Some(41), kind: Kind::Shell, stays: true, agent: None }, Front::Keys);
        session = Some(s);
    });
    let session = session.unwrap();
    desk.asks(&mut window, SessionClose { session, comments: None, unsaved: None });
    let Asks(ask, _, Some(token)) = desk.answer(&mut window) else { panic!("expected confirmation") };
    // Add an extra tab while confirmation waits.
    desk.does(|cx| {
        opens_one(cx, session, 2, a_tab(session, Kind::Shell, false), Front::Shown);
    });
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    let (ask2, _, _) = desk.question(&mut window).expect("added tab must invalidate approval and re-confirm");
    assert_ne!(ask2, ask);
    assert!(desk.model()[Sessions].session(session).is_ok(), "session stays open when membership changed");

    // Subcase C: Doc 2 opened while Closing waits on Stopped must NOT be silently closed without flushing DocState!
    let mut desk2 = Desk::new();
    let mut window2 = looks(&mut desk2);
    desk2.watch(&mut window2, &[ViewName::Sessions, ViewName::Confirmations]);
    let child2 = ChildKey::new(42).unwrap();
    let mut session2 = None;
    desk2.does(|cx| {
        cx.model[Terminals].put(child2, "cargo");
        let s = begin(cx, false);
        opens_one(cx, s, 1, Tab { session: s, title: Words::new("api"), child: Some(42), kind: Kind::Shell, stays: true, agent: None }, Front::Keys);
        session2 = Some(s);
    });
    let session2 = session2.unwrap();
    desk2.asks(&mut window2, SessionClose { session: session2, comments: None, unsaved: None });
    let Asks(ask, _, Some(token)) = desk2.answer(&mut window2) else { panic!("expected confirmation") };
    desk2.asks(&mut window2, ConfirmAccept { ask, token });
    assert_eq!(desk2.answer(&mut window2), Done);
    assert!(desk2.model()[Terminals].is_stopping(child2));
    // Open a late Doc tab in the session while waiting on child2 to stop.
    desk2.does(|cx| {
        opens_one(cx, session2, 2, a_tab(session2, Kind::Doc, false), Front::Shown);
    });
    desk2.does(|cx| terminal::exited(cx, child2, Exit::Code(0)));
    assert_eq!(desk2.answer(&mut window2), finished(Refused(ErrorCode::Stale)), "late tab added during close must refuse Stale rather than silently discard");
    assert!(desk2.model()[Sessions].session(session2).is_ok(), "session stays open when late tab appeared");
}

#[test]
fn repro_session_open_with_project_hint_in_subdir_and_may_start_authority() {
    let mut hand = Hand::new();
    let disk = ws_test::files(&hand.desk);
    disk.folder("/work/site/sub");
    let project = ws_test::adds(&mut hand.desk, &mut hand.window, "/work/site").unwrap();
    let header = "{\"type\":\"session\",\"id\":\"hist_sub\",\"cwd\":\"/work/site/sub\",\"timestamp\":\"2026-02-03T01:02:03Z\"}\n";
    disk.put("/accounts/main/sessions/site/hist_sub.jsonl", header);
    disk.put("/home/ada/.scripted/talks/hist_sub", "1");
    let root = ConversationsIn { harness: "scripted".parse().unwrap(), account: None, folder: Place::new("/accounts/main/sessions").unwrap(), format: Harness::Pi };
    hand.desk.does(|cx| conversations_in(cx, vec![root]));
    hand.desk.works("Discover(");
    while hand.desk.is_at_work("ReadChats(") {
        hand.desk.works("ReadChats(");
    }
    ws_test::looks(&mut hand.desk);

    // Subcase A: explicit `project: Some(project)` on a subdir conversation must NOT fail with Stale!
    let conv = ConversationId::named("hist_sub").unwrap();
    disk.folder("/work/unrelated");
    let other = ws_test::adds(&mut hand.desk, &mut hand.window, "/work/unrelated").unwrap();
    assert_eq!(hand.asks(SessionOpen { conversation: conv.clone(), project: Some(other), size: None }), Refused(ErrorCode::OutsideProject));
    // Move the named project (same ID), leaving this conversation under a different folder at the old path.
    assert_eq!(hand.asks(SessionOpen { conversation: conv.clone(), project: Some(project), size: None }), Pending);
    disk.rename("/work/site", "/work/between");
    disk.rename("/work/unrelated", "/work/site");
    disk.rename("/work/between", "/work/unrelated");
    disk.folder("/work/site/sub");
    hand.desk.does(|cx| workspace::seen(cx, vec![]).unwrap());
    ws_test::looks(&mut hand.desk);
    assert_eq!(workspace::folder_of(hand.desk.model(), project).unwrap().told().as_str(), "/work/unrelated");
    hand.desk.works("LooksIn {");
    assert_eq!(hand.desk.answer(&mut hand.window), finished(Refused(ErrorCode::OutsideProject)));
    assert!(hand.desk.there.0.borrow().holder.starting().is_empty());
    let project = other;
    hand.desk.asks(&mut hand.window, SessionOpen { conversation: conv.clone(), project: Some(project), size: None });
    hand.looked();
    let _child = hand.runs();
    let opened = finished_reply::<SessionOpen>(&mut hand.desk, &mut hand.window);
    assert!(opened.tab.is_some());

    // Subcase B: child agent whose profile forbids starting agents must be refused on SessionOpen & WorktreeSession!
    let mut starter_client = hand.agent(None, Level::Free);
    let main_agent = match starter_client.welcome.caller {
        Caller::Agent { agent, .. } => agent,
        _ => panic!("expected agent"),
    };
    hand.turn(main_agent, true);
    hand.turn(main_agent, false);
    let child_start = AgentStart { place: AgentPlace::Child(AsChild {}), profile: Some(Line::new("researcher").unwrap()), prompt: Some(Text::new("check").unwrap()), ..super::agents::start(None) };
    hand.desk.asks(&mut starter_client, child_start);
    assert_eq!(hand.desk.answer(&mut starter_client), Pending);
    hand.looked();
    hand.runs();
    let child_started = finished_reply::<AgentStart>(&mut hand.desk, &mut starter_client);
    let mut child_client = hand.desk.program(Token { caller: Caller::Agent { agent: child_started.agent, role: AgentRole::TabAgent }, gets: Gets::Nothing, tab: None, session: None, good: always() });

    // Put a second unopened conversation in history for child_client to try opening.
    let header2 = "{\"type\":\"session\",\"id\":\"hist_sub2\",\"cwd\":\"/work/site/sub\",\"timestamp\":\"2026-02-03T01:02:04Z\"}\n";
    disk.put("/accounts/main/sessions/site/hist_sub2.jsonl", header2);
    disk.put("/home/ada/.scripted/talks/hist_sub2", "1");
    let root2 = ConversationsIn { harness: "scripted".parse().unwrap(), account: None, folder: Place::new("/accounts/main/sessions").unwrap(), format: Harness::Pi };
    hand.desk.does(|cx| conversations_in(cx, vec![root2]));
    hand.desk.works("Discover(");
    while hand.desk.is_at_work("ReadChats(") {
        hand.desk.works("ReadChats(");
    }

    hand.desk.asks(&mut child_client, SessionOpen { conversation: ConversationId::named("hist_sub2").unwrap(), project: Some(project), size: None });
    assert_eq!(hand.desk.answer(&mut child_client), Refused(ErrorCode::GivenLess), "child forbidden from starting agents must not bypass via SessionOpen");

    hand.desk
        .asks(&mut child_client, WorktreeSession { project, path: FileArg::new("/work/site").unwrap(), harness: Some(HarnessId::new("scripted").unwrap()), use_default_for_now: None, size: None });
    assert_eq!(hand.desk.answer(&mut child_client), Refused(ErrorCode::GivenLess), "child forbidden from starting agents must not bypass via WorktreeSession");
}

#[test]
fn repro_worktree_session_requires_listed_git_checkout() {
    let mut hand = Hand::new();
    let disk = ws_test::files(&hand.desk);
    ws_test::repository(&disk, "/work/repo", &["/work/wt-linked"]);
    let project = ws_test::adds(&mut hand.desk, &mut hand.window, "/work/repo").unwrap();
    disk.folder("/work/repo/sub");

    // Plain subfolder inside repo (NOT a listed git checkout) must be refused!
    hand.desk.asks(&mut hand.window, WorktreeSession { project, path: FileArg::new("/work/repo/sub").unwrap(), harness: None, use_default_for_now: None, size: None });
    if hand.desk.is_at_work("LooksIn {") {
        hand.desk.works("LooksIn {");
    }
    let said = hand.desk.heard(&mut hand.window);
    assert!(
        said.iter().any(|h| matches!(h, Refused(ErrorCode::NotFound)) || matches!(h, Finished(b) if matches!(**b, Refused(ErrorCode::NotFound)))),
        "plain subfolder is not a git checkout: {said:?}"
    );

    // Listed linked worktree succeeds!
    hand.desk.asks(&mut hand.window, WorktreeSession { project, path: FileArg::new("/work/wt-linked").unwrap(), harness: None, use_default_for_now: None, size: None });
    hand.looked();
    let _child = hand.runs();
    let reply = finished_reply::<WorktreeSession>(&mut hand.desk, &mut hand.window);
    assert!(reply.tab.is_some());
    assert_eq!(hand.desk.model()[Sessions].session(reply.session).unwrap().works_in().unwrap().folder.told().as_str(), "/work/wt-linked");
}

#[test]
fn repro_two_pending_opens_in_same_unit_keep_distinct_tickets() {
    let mut desk = Desk::new();
    let mut session = None;
    let mut tickets = None;
    desk.does(|cx| {
        let s = files_session(cx, OpenIn { folder: Place::new("/w").unwrap(), project: None, alone: true });
        opens_one(cx, s, 1, a_tab(s, Kind::Doc, false), Front::Keys);
        let t1 = begin_open(cx, s).unwrap();
        let t2 = begin_open(cx, s).unwrap();
        session = Some(s);
        tickets = Some((t1, t2));
    });
    let session = session.unwrap();
    let (t1, t2) = tickets.unwrap();
    desk.does(|cx| {
        let closes = Closes { tabs: vec![tab(1)], session: None, comments: None, after: cx.unit() };
        change(cx, session, Change::Close(closes)).unwrap();
    });
    // Finishing only t1 must NOT remove t2 or reap the session!
    desk.does(|cx| finish_open(cx, session, t1).unwrap());
    assert!(desk.model()[Sessions].session(session).is_ok(), "second pending open in same unit must keep empty file-only session alive");
    desk.does(|cx| finish_open(cx, session, t2).unwrap());
    assert!(desk.model()[Sessions].session(session).is_err(), "finishing second ticket reaps the empty file-only session");
}

fn finished_refusal<C: deckhand_protocol::command::CommandArgs>(desk: &mut Desk, window: &mut Someone) -> deckhand_protocol::error::Refusal {
    let mut got = desk.hears(window).into_iter().filter_map(|m| match m {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
        _ => None,
    });
    got.next().expect("expected final or finished refusal").read::<C>().expect_err("expected refusal")
}

#[test]
fn worktree_remove_reports_interrupted_on_late_checkout_refusal_after_closing_sessions() {
    let mut desk = Desk::new();
    let disk = ws_test::files(&desk);
    ws_test::repository(&disk, "/w/repo", &["/w/wt-dirty", "/w/wt-stale", "/w/wt-empty"]);
    desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into()));
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Sessions, ViewName::Confirmations]);
    ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();

    // Subcase 1: idle session closed, then Checkout fails late with NotNow (worktree became dirty).
    let mut idle_session = None;
    desk.does(|cx| {
        let s = begin(cx, false);
        works_in(cx, s, OpenIn { folder: Place::new("/w/wt-dirty").unwrap(), project: None, alone: true });
        idle_session = Some(s);
    });
    let idle_session = idle_session.unwrap();
    script_inspect(&desk, "/w/repo", "/w/wt-dirty", "wt-dirty");
    script_inspect(&desk, "/w/repo", "/w/wt-dirty", "wt-dirty");
    inspection(&desk, "/w/repo", "/w/wt-dirty", "wt-dirty", "dirty");
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-dirty").unwrap(), unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending);
    desk.works("InspectCheckout");
    let (ask, _, token) = desk.question(&mut window).expect("expected checkout warning");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    desk.works("InspectCheckout");
    assert!(desk.model()[Sessions].session(idle_session).is_err(), "session closed before Checkout runs");
    desk.works("Checkout {");
    let why = finished_refusal::<WorktreeRemove>(&mut desk, &mut window);
    assert_eq!(why.code(), ErrorCode::Interrupted, "late NotNow after closing session must be Interrupted: {why:?}");
    assert!(why.message().contains("closed 1 session(s)"), "must report closed session count: {}", why.message());
    assert!(why.message().contains("changed, untracked or ignored files"), "must preserve git refusal reason: {}", why.message());

    // Subcase 2: 1 saved doc + 1 stopped program + 1 closed session, then Checkout fails late with Stale.
    let child = ChildKey::new(91).unwrap();
    let mut rich_session = None;
    desk.does(|cx| {
        cx.model[Terminals].put(child, "npm");
        let s = begin(cx, false);
        works_in(cx, s, OpenIn { folder: Place::new("/w/wt-stale").unwrap(), project: None, alone: true });
        opens_one(cx, s, 81, a_tab(s, Kind::Doc, false), Front::Keys);
        opens_one(cx, s, 82, Tab { session: s, title: Words::new("dev"), child: Some(91), kind: Kind::Shell, stays: true, agent: None }, Front::Shown);
        cx.model[Docs].put(DocId::here(1), Place::new("/w/repo/a.md").unwrap(), "saved-text", 1, on_disk(None), tab(81));
        rich_session = Some(s);
    });
    let rich_session = rich_session.unwrap();
    for _ in 0..5 {
        script_inspect(&desk, "/w/repo", "/w/wt-stale", "wt-stale");
    }
    inspection(&desk, "/w/repo", "/w/wt-stale", "wt-stale", "stale");
    let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 1.into(), then: UnsavedFate::Save }]);
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-stale").unwrap(), unsaved });
    assert_eq!(desk.answer(&mut window), Pending);
    desk.works("InspectCheckout");
    let (ask, _, token) = desk.question(&mut window).expect("expected combined warning");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    desk.works("InspectCheckout");
    let Called(call) = desk.answer(&mut window) else { panic!("expected DocState call") };
    let state = r#"{"doc":"doc_1","path":"/w/repo/a.md","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":10}"#;
    desk.answers(&window, call, Final::ok::<DocState>(&serde_json::from_str(state).unwrap()));
    desk.works("InspectCheckout");
    desk.works("Save");
    desk.works("InspectCheckout");
    assert!(desk.model()[Terminals].is_stopping(child));
    desk.does(|cx| terminal::exited(cx, child, Exit::Code(0)));
    desk.works("InspectCheckout");
    assert!(desk.model()[Sessions].session(rich_session).is_err(), "session closed before Checkout runs");
    desk.works("Checkout {");
    let why = finished_refusal::<WorktreeRemove>(&mut desk, &mut window);
    assert_eq!(why.code(), ErrorCode::Interrupted, "late Stale after progress must be Interrupted: {why:?}");
    assert!(
        why.message().contains("Saved 1 document(s)") && why.message().contains("stopped 1 program(s)") && why.message().contains("closed 1 session(s)"),
        "must report saved, stopped, and closed counts: {}",
        why.message()
    );
    assert_eq!(disk.get("/w/repo/a.md").unwrap(), b"saved-text");

    // Subcase 3: zero sessions / zero progress -> late Checkout refusal remains raw NotNow (not Interrupted).
    script_inspect(&desk, "/w/repo", "/w/wt-empty", "wt-empty");
    script_inspect(&desk, "/w/repo", "/w/wt-empty", "wt-empty");
    inspection(&desk, "/w/repo", "/w/wt-empty", "wt-empty", "dirty");
    desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-empty").unwrap(), unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending);
    desk.works("InspectCheckout");
    let (ask, _, token) = desk.question(&mut window).expect("expected checkout warning");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.answer(&mut window), Done);
    desk.works("InspectCheckout");
    desk.works("Checkout {");
    let why = finished_refusal::<WorktreeRemove>(&mut desk, &mut window);
    assert_eq!(why.code(), ErrorCode::NotNow, "with no prior progress, late NotNow must stay raw NotNow: {why:?}");
}

#[test]
fn worktree_remove_reports_interrupted_on_late_save_or_stop_failure_after_progress() {
    // Subcase 1: Saved::go_on fails (Conflict) on doc 2 after doc 1 was saved.
    {
        let mut desk = Desk::new();
        let disk = ws_test::files(&desk);
        ws_test::repository(&disk, "/w/repo", &["/w/wt-save"]);
        disk.put("/w/repo/d2.md", b"base");
        desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into()));
        let mut window = looks(&mut desk);
        desk.watch(&mut window, &[ViewName::Sessions, ViewName::Confirmations]);
        ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();

        let d2_disk = on_disk(disk.get("/w/repo/d2.md").as_deref());
        let mut session = None;
        desk.does(|cx| {
            let s = begin(cx, false);
            works_in(cx, s, OpenIn { folder: Place::new("/w/wt-save").unwrap(), project: None, alone: true });
            opens_one(cx, s, 81, a_tab(s, Kind::Doc, false), Front::Keys);
            opens_one(cx, s, 82, a_tab(s, Kind::Doc, false), Front::Shown);
            cx.model[Docs].put(DocId::here(1), Place::new("/w/repo/d1.md").unwrap(), "one", 1, on_disk(None), tab(81));
            cx.model[Docs].put(DocId::here(2), Place::new("/w/repo/d2.md").unwrap(), "two", 1, d2_disk, tab(82));
            session = Some(s);
        });
        let session = session.unwrap();
        for _ in 0..5 {
            script_inspect(&desk, "/w/repo", "/w/wt-save", "wt-save");
        }
        let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 1.into(), then: UnsavedFate::Save }, DocDecision { doc: DocId::here(2), rev: 1.into(), then: UnsavedFate::Save }]);
        desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-save").unwrap(), unsaved });
        assert_eq!(desk.answer(&mut window), Pending);
        desk.works("InspectCheckout");
        let (ask, _, token) = desk.question(&mut window).expect("expected warning");
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!(desk.answer(&mut window), Done);
        desk.works("InspectCheckout");
        let Called(call1) = desk.answer(&mut window) else { panic!("expected DocState 1") };
        let s1 = r#"{"doc":"doc_1","path":"/w/repo/d1.md","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":3}"#;
        desk.answers(&window, call1, Final::ok::<DocState>(&serde_json::from_str(s1).unwrap()));
        let Called(call2) = desk.answer(&mut window) else { panic!("expected DocState 2") };
        let s2 = r#"{"doc":"doc_2","path":"/w/repo/d2.md","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":3}"#;
        desk.answers(&window, call2, Final::ok::<DocState>(&serde_json::from_str(s2).unwrap()));
        desk.works("InspectCheckout");
        // Doc 1 saves cleanly.
        desk.works("Save");
        assert_eq!(disk.get("/w/repo/d1.md").unwrap(), b"one");
        // External edit conflicts with doc 2 before doc 2's save executes.
        disk.put("/w/repo/d2.md", b"theirs");
        desk.works("InspectCheckout");
        desk.works("Save");
        let why = finished_refusal::<WorktreeRemove>(&mut desk, &mut window);
        assert_eq!(why.code(), ErrorCode::Interrupted, "second doc Save conflict after saving doc 1 must be Interrupted: {why:?}");
        assert!(why.message().contains("Saved 1 document(s)"), "{}", why.message());
        assert!(desk.model()[Sessions].session(session).is_ok() && !desk.is_at_work("Checkout {"));
    }

    // Subcase 2: Closing::go fails (UnsavedChanges) on doc 2 decision after doc 1 was saved.
    {
        let mut desk = Desk::new();
        let disk = ws_test::files(&desk);
        ws_test::repository(&disk, "/w/repo", &["/w/wt-go"]);
        desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into()));
        let mut window = looks(&mut desk);
        desk.watch(&mut window, &[ViewName::Sessions, ViewName::Confirmations]);
        ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();

        let mut session = None;
        desk.does(|cx| {
            let s = begin(cx, false);
            works_in(cx, s, OpenIn { folder: Place::new("/w/wt-go").unwrap(), project: None, alone: true });
            opens_one(cx, s, 81, a_tab(s, Kind::Doc, false), Front::Keys);
            opens_one(cx, s, 82, a_tab(s, Kind::Doc, false), Front::Shown);
            cx.model[Docs].put(DocId::here(1), Place::new("/w/repo/g1.md").unwrap(), "one", 1, on_disk(None), tab(81));
            cx.model[Docs].put(DocId::here(2), Place::new("/w/repo/g2.md").unwrap(), "two", 1, on_disk(None), tab(82));
            session = Some(s);
        });
        let session = session.unwrap();
        for _ in 0..5 {
            script_inspect(&desk, "/w/repo", "/w/wt-go", "wt-go");
        }
        let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 1.into(), then: UnsavedFate::Save }, DocDecision { doc: DocId::here(2), rev: 1.into(), then: UnsavedFate::Save }]);
        desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-go").unwrap(), unsaved });
        assert_eq!(desk.answer(&mut window), Pending);
        desk.works("InspectCheckout");
        let (ask, _, token) = desk.question(&mut window).expect("expected warning");
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!(desk.answer(&mut window), Done);
        desk.works("InspectCheckout");
        let Called(call1) = desk.answer(&mut window) else { panic!("expected DocState 1") };
        let s1 = r#"{"doc":"doc_1","path":"/w/repo/g1.md","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":3}"#;
        desk.answers(&window, call1, Final::ok::<DocState>(&serde_json::from_str(s1).unwrap()));
        let Called(call2) = desk.answer(&mut window) else { panic!("expected DocState 2") };
        let s2 = r#"{"doc":"doc_2","path":"/w/repo/g2.md","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":3}"#;
        desk.answers(&window, call2, Final::ok::<DocState>(&serde_json::from_str(s2).unwrap()));
        desk.works("InspectCheckout");
        desk.works("Save");
        assert_eq!(disk.get("/w/repo/g1.md").unwrap(), b"one");
        // User types more into doc 2 while doc 1 was saving -> doc 2 rev moves past the decision.
        desk.does(|cx| {
            cx.model[Docs].put(DocId::here(2), Place::new("/w/repo/g2.md").unwrap(), "two-more", 2, on_disk(None), tab(82));
        });
        desk.works("InspectCheckout");
        let why = finished_refusal::<WorktreeRemove>(&mut desk, &mut window);
        assert_eq!(why.code(), ErrorCode::Interrupted, "Closing::go UnsavedChanges after saving doc 1 must be Interrupted: {why:?}");
        assert!(why.message().contains("Saved 1 document(s)"), "{}", why.message());
        assert!(desk.model()[Sessions].session(session).is_ok() && !desk.is_at_work("Checkout {"));
    }

    // Subcase 3: Stopped::go_on times out after doc 1 was saved.
    {
        let mut desk = Desk::new();
        let disk = ws_test::files(&desk);
        ws_test::repository(&disk, "/w/repo", &["/w/wt-stop"]);
        desk.does(|cx| launch::users_environment(cx, [("PATH".into(), "/usr/bin:/bin".into())].into()));
        let mut window = looks(&mut desk);
        desk.watch(&mut window, &[ViewName::Sessions, ViewName::Confirmations]);
        ws_test::adds(&mut desk, &mut window, "/w/repo").unwrap();

        let child = ChildKey::new(92).unwrap();
        let mut session = None;
        desk.does(|cx| {
            cx.model[Terminals].put(child, "npm");
            let s = begin(cx, false);
            works_in(cx, s, OpenIn { folder: Place::new("/w/wt-stop").unwrap(), project: None, alone: true });
            opens_one(cx, s, 81, a_tab(s, Kind::Doc, false), Front::Keys);
            opens_one(cx, s, 82, Tab { session: s, title: Words::new("dev"), child: Some(92), kind: Kind::Shell, stays: true, agent: None }, Front::Shown);
            cx.model[Docs].put(DocId::here(1), Place::new("/w/repo/s1.md").unwrap(), "one", 1, on_disk(None), tab(81));
            session = Some(s);
        });
        let session = session.unwrap();
        for _ in 0..4 {
            script_inspect(&desk, "/w/repo", "/w/wt-stop", "wt-stop");
        }
        let unsaved = Some(vec![DocDecision { doc: DocId::here(1), rev: 1.into(), then: UnsavedFate::Save }]);
        desk.asks(&mut window, WorktreeRemove { path: FileArg::new("/w/wt-stop").unwrap(), unsaved });
        assert_eq!(desk.answer(&mut window), Pending);
        desk.works("InspectCheckout");
        let (ask, _, token) = desk.question(&mut window).expect("expected warning");
        desk.asks(&mut window, ConfirmAccept { ask, token });
        assert_eq!(desk.answer(&mut window), Done);
        desk.works("InspectCheckout");
        let Called(call) = desk.answer(&mut window) else { panic!("expected DocState") };
        let s1 = r#"{"doc":"doc_1","path":"/w/repo/s1.md","rev":1,"line_end":"lf","readonly":false,"disk":"same","lines":1,"bytes":3}"#;
        desk.answers(&window, call, Final::ok::<DocState>(&serde_json::from_str(s1).unwrap()));
        desk.works("InspectCheckout");
        desk.works("Save");
        assert_eq!(disk.get("/w/repo/s1.md").unwrap(), b"one");
        desk.works("InspectCheckout");
        assert!(desk.model()[Terminals].is_stopping(child));
        // Program fails to stop within STOP_WAIT (10s).
        desk.later(Duration::from_secs(11));
        let why = finished_refusal::<WorktreeRemove>(&mut desk, &mut window);
        assert_eq!(why.code(), ErrorCode::Interrupted, "Stopped::go_on timeout after saving doc 1 must be Interrupted: {why:?}");
        assert!(why.message().contains("Saved 1 document(s)"), "{}", why.message());
        assert!(desk.model()[Sessions].session(session).is_ok() && !desk.is_at_work("Checkout {"));
    }
}
