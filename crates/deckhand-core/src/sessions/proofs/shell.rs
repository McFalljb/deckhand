//! Shells in tabs and split panes, `terminal.send_text`, `terminal.copy_selection`,
//! prompt/folder tracking, close confirmation rules, and core restart survival.

use std::time::Duration;

use deckhand_holder_wire::{launch::Role, record};
use deckhand_protocol::{
    caller::{AgentRole, Caller},
    command::desk::{
        ConfirmAccept, Direction, Done, NewShell, PaneContent, PaneResize, PaneSplit, SessionClose, SettingSet, ShellOpen, StartSize, TabClose, TabReply, TerminalCopySelection, TerminalSendText,
    },
    error::ErrorCode,
    id::{AgentId, SessionId, TabId},
    message::{ClientMessage, Final, PaneRoom, Panes},
    policy::{Level, Reach},
    settings::{CloseConfirm, CloseRule, Setting, TabKind},
    text::Text,
    view::{ShellState, TabShows, ViewName},
};

use super::*;
use crate::{
    engine::{
        testing::{Heard::*, always, finished, for_agent, may},
        tokens::{Gets, Token},
    },
    launch,
    model::place::Place,
    terminal,
    workspace::{self, OpenIn},
};

fn shell_desk() -> (Desk, Someone, SessionId) {
    let mut desk = Desk::new();
    desk.attaches();
    let users = [("HOME", "/home/ada"), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")];
    desk.does(|cx| {
        launch::users_environment(cx, users.map(|(k, v)| (k.into(), v.into())).into());
        cx.model[workspace::Workspace].allow(Place::new("/w").unwrap(), true, false);
    });
    desk.there.0.borrow().files.folder("/w");
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Tabs, ViewName::Panes, ViewName::Sessions, ViewName::Confirmations]);
    let mut session = None;
    desk.does(|cx| {
        let s = begin(cx, false);
        works_in(cx, s, OpenIn { folder: Place::new("/w").unwrap(), project: None, alone: true });
        session = Some(s);
    });
    let session = session.unwrap();
    desk.hears(&mut window);
    (desk, window, session)
}

fn finished_reply<C: deckhand_protocol::command::CommandArgs>(desk: &mut Desk, window: &mut Someone) -> C::Reply {
    let mut got = desk.hears(window).into_iter().filter_map(|m| match m {
        deckhand_protocol::message::CoreMessage::Result(deckhand_protocol::message::ResultMessage {
            result: deckhand_protocol::message::Said::Final(deckhand_protocol::message::Finally { answer }),
            ..
        })
        | deckhand_protocol::message::CoreMessage::Finished(deckhand_protocol::message::Finished { answer, .. }) => Some(answer),
        _ => None,
    });
    let answer = got.next().expect("expected final or finished reply");
    answer.read::<C>().expect("reply decoded")
}

fn finish_shell_start(desk: &mut Desk, window: &mut Someone) -> (TabReply, ChildKey) {
    let child = {
        let h = &mut desk.there.0.borrow_mut().holder;
        h.reads_all();
        *h.starting().last().expect("a shell is starting in the holder")
    };
    desk.holder(|h| vec![h.starts(child)]);
    let reply = finished_reply::<ShellOpen>(desk, window);
    (reply, child)
}

#[test]
fn shell_open_starts_as_starting_runs_with_login_env_and_tracks_osc_prompt_and_folder() {
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    desk.hears(&mut window);

    // Tab appears immediately as Starting before the holder confirms the process ran.
    let tabs = &window.views.views().tabs.as_ref().unwrap().0;
    assert_eq!(tabs.len(), 1);
    let (&tab, row) = tabs.iter().next().unwrap();
    assert!(matches!(&row.shows, TabShows::Shell(s) if s.state == ShellState::Starting), "{:?}", row.shows);

    // Verify login shell argv & CWD sent to holder.
    let child = {
        let h = &mut desk.there.0.borrow_mut().holder;
        h.reads_all();
        let child = *h.starting().last().expect("starting");
        let launch = h.launch(child);
        assert_eq!(launch.argv, ["/bin/zsh", "-l"]);
        assert_eq!(launch.cwd, "/w");
        child
    };

    desk.holder(|h| vec![h.starts(child)]);
    let reply = finished_reply::<ShellOpen>(&mut desk, &mut window);
    assert_eq!((reply.tab, reply.session), (tab, session));
    desk.hears(&mut window);

    // Immediately after Runs (within STARTUP_LIMIT, before any prompt): Starting.
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::Starting), "{shows:?}");

    // Once STARTUP_LIMIT elapses with no OSC 133 and no line_editing: Unknown.
    desk.later(Duration::from_secs(4));
    desk.holder(|h| h.reads_all());
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::Unknown), "{shows:?}");

    // Emit OSC 133;A (prompt shown) + OSC 7 (folder) -> AtPrompt + folder populated.
    desk.holder(|h| {
        h.reads_all();
        h.prints(child, b"\x1b]7;file:///w/sub\x07\x1b]133;A\x07$ ");
        h.sends(child)
    });
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::AtPrompt && s.folder.as_ref().map(|f| f.as_str()) == Some("/w/sub")), "{shows:?}");

    // Emit OSC 133;C (command executing) -> Running.
    desk.holder(|h| {
        h.prints(child, b"\x1b]133;C\x07");
        h.sends(child)
    });
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::Running), "{shows:?}");
}

#[test]
fn shell_open_failed_start_takes_back_only_its_tab_and_keeps_if_user_typed() {
    let (mut desk, mut window, session) = shell_desk();
    // Open an existing shell first so the session stays alive.
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (first, _) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);

    // Case A: nobody typed -> failed start takes back ONLY the failed tab.
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let failed_child = {
        let h = &mut desk.there.0.borrow_mut().holder;
        h.reads_all();
        *h.starting().last().expect("second shell starting")
    };
    desk.holder(|h| vec![h.fails(failed_child, record::Step::Program, 2)]);
    let said = desk.heard(&mut window);
    assert!(said.iter().any(|h| matches!(h, Finished(b) if matches!(**b, Refused(_)))), "{said:?}");
    desk.hears(&mut window);
    let tabs = &window.views.views().tabs.as_ref().unwrap().0;
    assert_eq!(tabs.len(), 1, "only the first tab remains");
    assert!(tabs.contains_key(&first.tab));

    // Case B: user typed into the starting shell before failure -> tab is kept with failure reason.
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let typed_child = {
        let h = &mut desk.there.0.borrow_mut().holder;
        h.reads_all();
        *h.starting().last().expect("third shell starting")
    };
    desk.does(|cx| {
        cx.tell(terminal::News::Typed { child: typed_child, by: Caller::UserHere {}, sent_off: None });
    });
    desk.holder(|h| vec![h.fails(typed_child, record::Step::Program, 2)]);
    let said = desk.heard(&mut window);
    assert!(said.iter().any(|h| matches!(h, Finished(b) if matches!(**b, Refused(_)))), "{said:?}");
    desk.hears(&mut window);
    let tabs = &window.views.views().tabs.as_ref().unwrap().0;
    assert_eq!(tabs.len(), 2, "tab where user typed is kept");
    let kept = *tabs.keys().find(|&&t| t != first.tab).unwrap();
    assert!(desk.model()[Sessions].why.get(&kept).is_some(), "failure reason recorded");
}

#[test]
fn pane_split_shell_refuses_files_side_and_computes_leaf_size_at_start_time() {
    let (mut desk, mut window, session) = shell_desk();
    // Put a doc tab on Side::Files and a shell on Side::Main using monotonic IDs.
    let mut panes_pair = None;
    desk.does(|cx| {
        let t1: TabId = cx.new_id();
        let t2: TabId = cx.new_id();
        change(cx, session, Change::New { tab: t1, row: a_tab(session, Kind::Shell, true), to: To::Side(Side::Main), front: Front::Keys, preview: false }).unwrap();
        change(cx, session, Change::New { tab: t2, row: a_tab(session, Kind::Doc, false), to: To::Side(Side::Files), front: Front::Shown, preview: false }).unwrap();
        let layout = cx.model[Sessions].layout(session).unwrap();
        panes_pair = Some((layout.pane_of(t1).unwrap(), layout.pane_of(t2).unwrap()));
    });
    let (main_pane, files_pane) = panes_pair.unwrap();

    // Refuse splitting Side::Files with a shell.
    desk.asks(&mut window, PaneSplit { direction: Direction::Right, content: PaneContent::Shell(NewShell { size: None }), pane: Some(files_pane), focus: None });
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::WrongKind));

    // Tell core the total pane room (160x40), and request PaneSplit(Shell) with StartSize::NotLaidOut.
    desk.says(&window, &ClientMessage::Panes(Panes { panes: vec![], room: Some(PaneRoom { width: 1600, height: 800, cell_w: 10., cell_h: 20., around_w: 0., around_h: 0. }) }));
    desk.asks(&mut window, PaneSplit { direction: Direction::Right, content: PaneContent::Shell(NewShell { size: Some(StartSize::NotLaidOut) }), pane: Some(main_pane), focus: Some(true) });
    desk.hears(&mut window);

    // While waiting on NotLaidOut, resize the split to 250/750 so the new right leaf gets 75% width (~120 cols)!
    let split_id = desk.model()[Sessions].layout(session).unwrap().main.split_ids().next().expect("split exists");
    desk.asks(&mut window, PaneResize { split: split_id, per_mille: 250 });
    assert_eq!(desk.answer(&mut window), Done);

    // Advance past LAID_OUT_WAIT so the start computes tree::size_of(leaf) at START time (after the resize!).
    desk.later(Duration::from_secs(3));
    let (child, size) = {
        let h = &mut desk.there.0.borrow_mut().holder;
        h.reads_all();
        let child = *h.starting().last().expect("split shell started");
        let Role::Terminal(size) = h.launch(child).role else { panic!("expected terminal role") };
        (child, size)
    };
    // 75% of 160 cols minus 1px divider = 119 cols (not 160 full width, not 80 default, not 79 from request-time 50/50 split!).
    assert_eq!(size.columns, 119, "computed from resized leaf at start time: {size:?}");
    assert_eq!(size.rows, 40, "computed from room height: {size:?}");

    desk.holder(|h| vec![h.starts(child)]);
    let reply = finished_reply::<PaneSplit>(&mut desk, &mut window);
    assert!(reply.tab.is_some());
}

#[test]
fn terminal_send_text_enforces_self_atlas_agent_and_prompt_protection() {
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);

    // Create an Atlas session with a shell tab too.
    let mut atlas_tab = None;
    desk.does(|cx| {
        let atlas = begin(cx, true);
        let t = TabId::here(901);
        let row = Tab { session: atlas, title: Words::new("Atlas Shell"), child: Some(child.get()), kind: Kind::Shell, stays: false, agent: None };
        change(cx, atlas, Change::New { tab: t, row, to: To::Side(Side::Main), front: Front::Shown, preview: false }).unwrap();
        atlas_tab = Some(t);
    });
    let atlas_tab = atlas_tab.unwrap();

    // Give agent 10 Free + AllLocal rights, and put agent 10 in the SAME session as `shell`!
    desk.does(|cx| {
        may(cx, 10, Level::Free, Some(Reach::AllLocal));
        may(cx, 20, Level::Free, Some(Reach::AllLocal));
    });
    let mut own_agent = desk.program(Token { caller: Caller::Agent { agent: AgentId::here(10), role: AgentRole::TabAgent }, gets: Gets::Nothing, tab: None, session: Some(session), good: always() });
    let mut other_agent = desk.program(for_agent(20));

    // Own-session agent cannot type into sibling shell tab!
    desk.asks(&mut own_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo hi").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut own_agent), Refused(ErrorCode::UserOnly));

    // Outside agent cannot type into Atlas's tab!
    desk.asks(&mut other_agent, TerminalSendText { tab: atlas_tab, text: Text::new("echo hi").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Refused(ErrorCode::UserOnly));

    // Outside agent waits while shell is Starting, and is refused if user types first!
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo wait").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Pending, "command waits during Starting");
    desk.does(|cx| cx.tell(terminal::News::Typed { child, by: Caller::UserHere {}, sent_off: None }));
    assert_eq!(desk.answer(&mut other_agent), finished(Refused(ErrorCode::NotNow)), "user typing first refuses waiting command");

    // User CAN type even when shell is Starting/Unknown, and submit appends '\r'.
    desk.asks(&mut window, TerminalSendText { tab: shell.tab, text: Text::new("echo user").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut window), Done);
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.there.0.borrow().holder.got(child).0, b"echo user\r");

    // Once shell reports OSC 133;A (AtPrompt), outside agent CAN type via holder InputIfIdle!
    // While earlier input has not yet been read by the program, SendTextWait queues until Accepted!
    desk.holder(|h| {
        h.prints(child, b"\x1b]133;A\x07");
        h.sends(child)
    });
    desk.hears(&mut window);
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("ls").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Pending);
    desk.holder(|h| h.reads_input(child, 1024));
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.answer(&mut other_agent), finished(Done));
    assert_eq!(desk.there.0.borrow().holder.got(child).0, b"echo user\rls\r");

    // The accepted conditional Enter consumes this prompt too, including while Front is in flight.
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("too soon").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Refused(ErrorCode::NotNow));
    desk.holder(|h| {
        h.reads_all();
        h.prints(child, b"\x1b]133;A\x07");
        h.sends(child)
    });

    // Even if shell only emitted OSC 133;A (prompt-only OSC shell without 133;C!),
    // when a foreground program runs (`own: false`), holder's InputIfIdle returns Busy -> refused!
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 2, own: false, same_program: true, line_editing: false });
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("rm -rf").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Pending);
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.answer(&mut other_agent), finished(Refused(ErrorCode::NotNow)), "holder InputIfIdle refuses foreground program even on prompt-only OSC shell");

    assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::Running, "a refused write cannot resurrect a consumed prompt");
    // Once shell enters Running (OSC 133;C), outside agent is refused immediately!
    desk.holder(|h| {
        h.prints(child, b"\x1b]133;C\x07");
        h.sends(child)
    });
    desk.hears(&mut window);
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("ls").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Refused(ErrorCode::NotNow));
}

#[test]
fn terminal_copy_selection_calls_window_and_protects_atlas() {
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, _) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);

    // User calls terminal.copy_selection -> window receives CallWhat::CopySelection.
    desk.asks(&mut window, TerminalCopySelection { tab: shell.tab });
    let said = desk.heard(&mut window);
    let [Called(call), Pending] = said[..] else { panic!("expected CopySelection call: {said:?}") };
    desk.answers(&window, call, Final::ok::<TerminalCopySelection>(&Done {}));
    assert_eq!(desk.answer(&mut window), finished(Done));

    // Atlas tab is unreachable for non-user TerminalCopySelection!
    let mut atlas_tab = None;
    desk.does(|cx| {
        may(cx, 25, Level::Free, Some(Reach::AllLocal));
        let atlas = begin(cx, true);
        let t = TabId::here(889);
        opens_one(cx, atlas, 889, a_tab(atlas, Kind::Shell, false), Front::Shown);
        atlas_tab = Some(t);
    });
    let mut outside_agent = desk.program(for_agent(25));
    desk.asks(&mut outside_agent, TerminalCopySelection { tab: atlas_tab.unwrap() });
    assert_eq!(desk.answer(&mut outside_agent), Refused(ErrorCode::UserOnly), "non-user cannot copy selection from Atlas tab");

    // Doc tab has no terminal -> WrongKind.
    let mut doc_tab = None;
    desk.does(|cx| {
        let t = TabId::here(888);
        opens_one(cx, session, 888, a_tab(session, Kind::Doc, false), Front::Shown);
        doc_tab = Some(t);
    });
    let doc_tab = doc_tab.unwrap();
    desk.asks(&mut window, TerminalCopySelection { tab: doc_tab });
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::WrongKind));
}

#[test]
fn shell_survives_core_restart_and_respects_close_confirm_rules() {
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);

    // Restart core while shell runs in holder -> shell tab still shows and accepts input!
    desk.restart(Ends::Killed);
    desk.attaches();
    desk.does(|cx| launch::users_environment(cx, [("HOME".into(), "/home/ada".into()), ("SHELL".into(), "/bin/zsh".into())].into()));
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Tabs, ViewName::Confirmations]);
    desk.hears(&mut window);
    assert!(window.views.views().tabs.as_ref().unwrap().0.contains_key(&shell.tab));
    assert!(desk.model()[terminal::Terminals].has_tab(shell.tab), "shell re-attached to terminal after core restart");

    // Emit OSC 133;A (AtPrompt) -> under default CloseRule::Auto, closes immediately with NO confirmation!
    desk.holder(|h| {
        h.reads_all();
        h.prints(child, b"\x1b]133;A\x07");
        h.sends(child)
    });
    desk.hears(&mut window);
    desk.asks(&mut window, TabClose { tab: shell.tab, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window), Done, "AtPrompt shell closes without confirmation under Auto");

    // Open another shell, leave it in Unknown/Running -> Auto asks confirmation!
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell2, child2) = finish_shell_start(&mut desk, &mut window);
    desk.holder(|h| {
        h.reads_all();
        h.prints(child2, b"\x1b]133;C\x07");
        h.sends(child2)
    });
    desk.hears(&mut window);
    desk.asks(&mut window, TabClose { tab: shell2.tab, comments: None, unsaved: None });
    let Asks(ask, words, Some(token)) = desk.answer(&mut window) else { panic!("expected close confirmation for running shell") };
    assert!(words.contains("still runs"), "{words}");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.heard(&mut window), [Done, finished(Done)]);

    // Set CloseConfirm(Shell) = Never -> Running shell closes immediately with NO confirmation!
    desk.asks(&mut window, SettingSet { setting: Setting::CloseConfirm(CloseConfirm { kind: TabKind::Shell, rule: CloseRule::Never, harness: None }) });
    assert_eq!(desk.answer(&mut window), Done);
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell3, child3) = finish_shell_start(&mut desk, &mut window);
    desk.holder(|h| {
        h.reads_all();
        h.prints(child3, b"\x1b]133;C\x07");
        h.sends(child3)
    });
    desk.hears(&mut window);
    desk.asks(&mut window, TabClose { tab: shell3.tab, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window), Done, "CloseRule::Never closes running shell without asking");
}

#[test]
fn closing_a_starting_shell_asks_nothing_under_auto_but_asks_under_always() {
    let (mut desk, mut window, session) = shell_desk();
    // 1. Open a shell, let the holder confirm `Runs`, and simulate a startup file (e.g. `.zshrc`)
    // running a foreground program (`front: own = false`) before any prompt appears!
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 2, own: false, same_program: true, line_editing: false });
    desk.holder(|h| h.reads_all());
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&shell.tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::Starting), "startup rc child must remain Starting within STARTUP_LIMIT: {shows:?}");

    // Under default CloseRule::Auto, closing this post-Runs Starting shell asks NOTHING!
    desk.asks(&mut window, TabClose { tab: shell.tab, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window), Done, "post-Runs Starting shell closes with NO confirmation under Auto");
    desk.hears(&mut window);
    assert!(!window.views.views().tabs.as_ref().unwrap().0.contains_key(&shell.tab));

    // 2. If the foreground program is STILL running after STARTUP_LIMIT expires, it becomes Running and Auto DOES ask!
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell_late, child_late) = finish_shell_start(&mut desk, &mut window);
    desk.there.0.borrow_mut().holder.set_front(child_late, record::Front { group: 3, own: false, same_program: true, line_editing: false });
    desk.later(Duration::from_secs(4));
    desk.holder(|h| h.reads_all());
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&shell_late.tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::Running), "after STARTUP_LIMIT, foreground child becomes Running: {shows:?}");
    desk.asks(&mut window, TabClose { tab: shell_late.tab, comments: None, unsaved: None });
    let Asks(ask, words, Some(token)) = desk.answer(&mut window) else { panic!("Auto must ask once startup limit elapsed with foreground child") };
    assert!(words.contains("still runs"), "{words}");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    assert_eq!(desk.heard(&mut window), [Done, finished(Done)]);

    // 3. Under CloseRule::Always, closing a post-Runs Starting shell DOES ask!
    desk.asks(&mut window, SettingSet { setting: Setting::CloseConfirm(CloseConfirm { kind: TabKind::Shell, rule: CloseRule::Always, harness: None }) });
    assert_eq!(desk.answer(&mut window), Done);
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell2, _) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);
    desk.asks(&mut window, TabClose { tab: shell2.tab, comments: None, unsaved: None });
    let Asks(ask, words, Some(token)) = desk.answer(&mut window) else { panic!("CloseRule::Always must ask even for Starting shell") };
    assert!(words.contains("still open"), "{words}");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    let said = desk.heard(&mut window);
    assert!(said.contains(&Done) && said.contains(&finished(Done)), "{said:?}");
}

#[test]
fn repro_shell_open_focuses_tab_and_osc7_uses_setup_hostname() {
    let (mut desk, mut window, session) = shell_desk();
    // Move user to a different session first so we verify ShellOpen brings the user back and focuses the shell tab!
    let mut other_session = None;
    desk.does(|cx| {
        let s2 = begin(cx, false);
        shown::goes_to(cx, s2, None);
        other_session = Some(s2);
    });
    let other_session = other_session.unwrap();
    desk.hears(&mut window);
    assert_eq!(shown::at(desk.model(), Viewer::Window).session, Some(other_session));

    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);

    // 1. User-opened shell must take keyboard focus and reveal its session!
    assert_eq!(shown::at(desk.model(), Viewer::Window).session, Some(session), "ShellOpen must reveal its session for the user");
    let pane = desk.model()[Sessions].layout(session).unwrap().pane_of(shell.tab).unwrap();
    assert_eq!(desk.model()[Sessions].sight(session, Viewer::Window).unwrap().keyboard(), pane, "ShellOpen must give keyboard focus");

    // 2. OSC 7 with host matching setup.name must populate ShellTab.folder!
    let host = desk.model().engine.setup().name.clone();
    let osc7 = format!("\x1b]7;file://{host}/w/sub\x07");
    desk.holder(|h| {
        h.reads_all();
        h.prints(child, osc7.as_bytes());
        h.sends(child)
    });
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&shell.tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.folder.as_ref().map(|f| f.as_str()) == Some("/w/sub")), "OSC 7 with hostname {host} must populate folder: {shows:?}");
}

#[test]
fn repro_terminal_send_text_file_drop_paste_sanitization_and_retry_needs_user() {
    for (blocked, question) in [(false, true), (true, true), (false, false), (true, false)] {
        let mut hand = super::agents::Hand::new();
        let main = hand.starts(super::agents::start(None));
        let started = hand.starts(super::agents::start(main.session));
        let child = crate::harness::started(hand.desk.model(), started.agent).unwrap().child;
        hand.turn(started.agent, true);
        hand.turn(started.agent, false);
        hand.desk.holder(|h| {
            h.reads_all();
            h.prints(child, b"\x1b[?2004h");
            h.sends(child)
        });
        let drop_file = TerminalSendText { tab: started.tab.unwrap(), text: Text::new("src/main.rs").unwrap(), submit: None, generated: Some(true) };
        if blocked {
            hand.desk.there.0.borrow_mut().holder.full = true;
            assert_eq!(hand.asks(drop_file.clone()), Pending);
        }
        if question {
            let fact = serde_json::from_value(serde_json::json!({"fact":"dialog_opened", "dialog":"confirm", "question":"Proceed?"})).unwrap();
            hand.desk.does(|cx| drop(crate::activity::saw(cx, started.agent, child, deckhand_protocol::activity::Seen { began: None, conversation: None, facts: vec![fact] }).unwrap()));
        }
        let answer = if blocked {
            hand.desk.hears(&mut hand.window); // The question can also ring the bell.
            hand.desk.there.0.borrow_mut().holder.full = false;
            hand.desk.happens(terminal::holder_has_room);
            hand.desk.answer(&mut hand.window)
        } else {
            hand.asks(drop_file)
        };
        hand.desk.holder(|h| h.reads_all());
        let world = hand.desk.there.0.borrow();
        let bytes = world.holder.got(child).0;
        if question {
            assert!(bytes.is_empty(), "{bytes:?}");
            assert_eq!(answer, if blocked { finished(Refused(ErrorCode::NotNow)) } else { Refused(ErrorCode::NotNow) });
        } else {
            assert_eq!(answer, if blocked { finished(Done) } else { Done });
            assert_eq!(bytes, b"\x1b[200~src/main.rs\x1b[201~");
            assert!(!crate::harness::line_is_free(hand.desk.model(), started.agent));
        }
    }

    // Subcase B: bracketed-paste mode wraps `\r` even without `\n` and rejects embedded `\x1b[201~`!
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.holder(|h| {
        h.reads_all();
        h.prints(child, b"\x1b[?2004h\x1b]133;A\x07");
        h.sends(child)
    });
    desk.hears(&mut window);

    // Embedded bracketed-paste end sequence must be refused!
    desk.asks(&mut window, TerminalSendText { tab: shell.tab, text: Text::new("hi\x1b[201~rm -rf\r").unwrap(), submit: Some(false), generated: None });
    assert_eq!(desk.answer(&mut window), Refused(ErrorCode::BadArguments), "embedded ESC[201~ must be refused");

    // Standalone CR with submit=false must be wrapped inside bracketed paste!
    desk.asks(&mut window, TerminalSendText { tab: shell.tab, text: Text::new("foo\rbar").unwrap(), submit: Some(false), generated: None });
    assert_eq!(desk.answer(&mut window), Done);
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.there.0.borrow().holder.got(child).0, b"\x1b[200~foo\rbar\x1b[201~", "CR without LF must be bracketed when takes_pastes is on");

    // Subcase C: SendTextWait must re-check main agent ActivityState::NeedsUser on retry!
    let mut hand2 = super::agents::Hand::new();
    let main = hand2.starts(super::agents::start(None));
    let main_session = main.session.unwrap();
    hand2.desk.does(|cx| {
        may(cx, 50, Level::Free, Some(Reach::AllLocal));
        cx.model[workspace::Workspace].allow(Place::new("/w").unwrap(), true, false);
    });
    hand2.desk.asks(&mut hand2.window, ShellOpen { session: main_session, folder: None, pane: None, size: None });
    let (sh, sh_child) = finish_shell_start(&mut hand2.desk, &mut hand2.window);
    hand2.desk.holder(|h| {
        h.reads_all();
        h.prints(sh_child, b"\x1b]133;A\x07");
        h.sends(sh_child)
    });
    // Put unread user input in holder so other_agent's TerminalSendText queues in SendTextWait.
    hand2.desk.asks(&mut hand2.window, TerminalSendText { tab: sh.tab, text: Text::new("x").unwrap(), submit: Some(false), generated: None });
    assert_eq!(hand2.desk.answer(&mut hand2.window), Done);
    hand2.desk.holder(|h| h.reads_all());
    let mut other = hand2.desk.program(for_agent(50));
    hand2.desk.asks(&mut other, TerminalSendText { tab: sh.tab, text: Text::new("echo late").unwrap(), submit: Some(true), generated: None });
    assert_eq!(hand2.desk.answer(&mut other), Pending);
    // Main agent now enters NeedsUser BEFORE input drains!
    let main_child = crate::harness::started(hand2.desk.model(), main.agent).unwrap().child;
    let fact: deckhand_protocol::agent::Fact = serde_json::from_value(serde_json::json!({ "fact": "dialog_opened", "dialog": "confirm", "question": "Proceed?" })).unwrap();
    hand2.desk.does(|cx| drop(crate::activity::saw(cx, main.agent, main_child, deckhand_protocol::activity::Seen { began: None, conversation: None, facts: vec![fact] }).unwrap()));
    hand2.desk.holder(|h| h.reads_input(sh_child, 1024));
    assert_eq!(hand2.desk.answer(&mut other), finished(Refused(ErrorCode::NotNow)), "SendTextWait must re-check NeedsUser on retry");
}

#[test]
fn repro_installer_only_here_preserved_and_childless_shell_cleaned_on_restart() {
    // Subcase A: installer terminal registered with only_here=true must NOT be overwritten to only_here=false on restart!
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);
    // Simulate installer having registered this shell tab as only_here=true before shell::begins runs.
    desk.does(|cx| {
        terminal::shows(cx, shell.tab, Some(child), true);
        crate::sessions::shell::begins(cx);
    });
    // A browser client must NOT be allowed to attach to an only_here=true terminal!
    let mut browser = desk.browser();
    let attach: deckhand_protocol::message::TerminalAttach = serde_json::from_value(serde_json::json!({
        "tab": shell.tab,
        "attach": 1,
        "formats": ["vt"],
    }))
    .unwrap();
    desk.says(&browser, &ClientMessage::TerminalAttach(attach));
    let browser_msgs = desk.hears(&mut browser);
    assert!(
        browser_msgs.iter().any(|m| matches!(m, deckhand_protocol::message::CoreMessage::TerminalGone(_))),
        "shell::begins must not overwrite installer's only_here=true registration: {browser_msgs:?}"
    );

    // Subcase B: core crash while waiting in LaidOutShell (child: None) must clean up tab instead of orphaning NotStarted!
    let (mut desk2, mut window2, session2) = shell_desk();
    desk2.asks(&mut window2, ShellOpen { session: session2, folder: None, pane: None, size: Some(StartSize::NotLaidOut) });
    desk2.hears(&mut window2);
    let (&orphan_tab, _) = window2.views.views().tabs.as_ref().unwrap().0.iter().next().unwrap();
    assert_eq!(desk2.model()[Sessions].tab(orphan_tab).unwrap().child(), None);
    desk2.restart(Ends::Killed);
    desk2.attaches();
    let mut window2 = looks(&mut desk2);
    desk2.watch(&mut window2, &[ViewName::Tabs]);
    desk2.hears(&mut window2);
    assert!(!window2.views.views().tabs.as_ref().unwrap().0.contains_key(&orphan_tab), "childless shell tab must not survive crash as NotStarted orphan");
}

#[test]
fn repro_split_shell_keeps_surviving_child_and_binds_layout_to_requester() {
    let (mut desk, mut window1, session) = shell_desk();
    desk.asks(&mut window1, ShellOpen { session, folder: None, pane: None, size: None });
    let (first, _) = finish_shell_start(&mut desk, &mut window1);
    desk.hears(&mut window1);
    let main_pane = desk.model()[Sessions].layout(session).unwrap().pane_of(first.tab).unwrap();

    // Subcase A: another client's Panes frame must NOT wake window1's LaidOutShell wait!
    let window2 = desk.browser();
    desk.asks(&mut window1, PaneSplit { direction: Direction::Right, content: PaneContent::Shell(NewShell { size: Some(StartSize::NotLaidOut) }), pane: Some(main_pane), focus: Some(true) });
    desk.hears(&mut window1);
    let new_tab = desk.model()[Sessions].tabs.iter().map(|(id, _)| *id).find(|&t| t != first.tab).unwrap();
    let new_pane = desk.model()[Sessions].layout(session).unwrap().pane_of(new_tab).unwrap();
    desk.says(
        &window2,
        &ClientMessage::Panes(Panes {
            panes: vec![deckhand_protocol::message::PaneSize { pane: new_pane, grid: deckhand_protocol::frame::Grid { cols: 90, rows: 30, width: 900, height: 600 } }],
            room: None,
        }),
    );
    assert!(desk.there.0.borrow().holder.starting().is_empty(), "unrelated client's Panes must not wake window1's LaidOutShell");

    // Now let window1 report the pane layout -> shell starts.
    desk.says(
        &window1,
        &ClientMessage::Panes(Panes {
            panes: vec![deckhand_protocol::message::PaneSize { pane: new_pane, grid: deckhand_protocol::frame::Grid { cols: 90, rows: 30, width: 900, height: 600 } }],
            room: None,
        }),
    );
    let split_child = {
        let h = &mut desk.there.0.borrow_mut().holder;
        h.reads_all();
        *h.starting().last().expect("split shell started after requester reported layout")
    };

    // Subcase B: close/join the original `main_pane` BEFORE holder confirms `Runs`!
    // When `Runs` arrives, `PaneSplit::about` fails on missing `main_pane`, triggering `StartingShell::given_up`.
    // The surviving running shell tab MUST NOT be killed/removed!
    let first_child = desk.model()[Sessions].tab(first.tab).unwrap().child().unwrap();
    desk.holder(|h| {
        h.prints(first_child, b"\x1b]133;A\x07");
        h.sends(first_child)
    });
    desk.asks(&mut window1, TabClose { tab: first.tab, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window1), Done);
    assert!(desk.model()[Sessions].layout(session).unwrap().side_of(main_pane).is_none(), "original pane is gone");

    desk.holder(|h| vec![h.starts(split_child)]);
    desk.hears(&mut window1);
    assert!(desk.model()[Sessions].tab(new_tab).is_ok(), "surviving running shell tab must NOT be removed when PaneSplit::about fails in given_up");
    assert!(desk.model()[terminal::Terminals].is_live(split_child), "surviving shell child must NOT be released");
}

#[test]
fn repro_reach_same_project_and_atlas_copy_selection() {
    let mut desk = Desk::new();
    desk.attaches();
    let users = [("HOME", "/home/ada"), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")];
    desk.does(|cx| {
        launch::users_environment(cx, users.map(|(k, v)| (k.into(), v.into())).into());
        cx.model[workspace::Workspace].allow(Place::new("/w").unwrap(), true, false);
    });
    desk.there.0.borrow().files.folder("/w");
    let mut window = looks(&mut desk);
    desk.watch(&mut window, &[ViewName::Tabs, ViewName::Sessions]);
    let project = crate::workspace::testing::adds(&mut desk, &mut window, "/w").unwrap();

    // Two sessions in the SAME project, plus Atlas.
    let mut ids = None;
    desk.does(|cx| {
        let s1 = begin(cx, false);
        let s2 = begin(cx, false);
        let atlas = begin(cx, true);
        works_in(cx, s1, OpenIn { folder: Place::new("/w").unwrap(), project: Some(project), alone: false });
        works_in(cx, s2, OpenIn { folder: Place::new("/w").unwrap(), project: Some(project), alone: false });
        let atlas_tab = TabId::here(950);
        change(cx, atlas, Change::New { tab: atlas_tab, row: a_tab(atlas, Kind::Shell, false), to: To::Side(Side::Main), front: Front::Shown, preview: false }).unwrap();
        // Agent 30 has ONLY Reach::SameProject (NOT AllLocal!), and sits in session s1!
        may(cx, 30, Level::Free, Some(Reach::SameProject));
        ids = Some((s1, s2, atlas_tab));
    });
    let (s1, s2, atlas_tab) = ids.unwrap();

    desk.asks(&mut window, ShellOpen { session: s2, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.holder(|h| {
        h.reads_all();
        h.prints(child, b"\x1b]133;A\x07");
        h.sends(child)
    });
    desk.hears(&mut window);

    let mut same_project_agent =
        desk.program(Token { caller: Caller::Agent { agent: AgentId::here(30), role: AgentRole::TabAgent }, gets: Gets::Nothing, tab: None, session: Some(s1), good: always() });

    // 1. Non-user TerminalCopySelection on Atlas tab MUST be refused with UserOnly!
    desk.asks(&mut same_project_agent, TerminalCopySelection { tab: atlas_tab });
    assert_eq!(desk.answer(&mut same_project_agent), Refused(ErrorCode::UserOnly));

    // 2. Reach::SameProject agent CAN send text to sibling session s2 in the SAME project!
    desk.asks(&mut same_project_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo ok").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut same_project_agent), Pending);
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.answer(&mut same_project_agent), finished(Done), "SameProject agent must reach sibling session in same project for TerminalSendText");

    // 3. Reach::SameProject agent CAN copy selection from sibling session s2 in the SAME project!
    desk.asks(&mut same_project_agent, TerminalCopySelection { tab: shell.tab });
    let said = desk.heard(&mut window);
    let [Called(call)] = said[..] else { panic!("expected CopySelection call for SameProject agent: {said:?}") };
    desk.answers(&window, call, Final::ok::<TerminalCopySelection>(&Done {}));
    assert_eq!(desk.heard(&mut same_project_agent), [Pending, finished(Done)]);

    desk.holder(|h| {
        h.reads_all();
        h.prints(child, b"\x1b]133;A\x07");
        h.sends(child)
    });
    // 4. Reach::SameProject agent CAN close sibling session s2 in the SAME project!
    desk.asks(&mut same_project_agent, SessionClose { session: s2, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut same_project_agent), Done, "SameProject agent must reach sibling session in same project for SessionClose");
}

#[test]
fn repro_post_runs_starting_shell_stays_starting_under_auto_close() {
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);
    // Right after `Runs` (within STARTUP_LIMIT, before any prompt), shell must STILL be Starting!
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&shell.tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::Starting), "shell must stay Starting immediately after Runs before prompt/timeout: {shows:?}");

    // Closing it under CloseRule::Auto must ask NOTHING even if a startup file program runs!
    desk.does(|cx| cx.model[terminal::Terminals].put(child, "brew"));
    desk.asks(&mut window, TabClose { tab: shell.tab, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending, "post-Runs starting shell closes without confirmation under Auto");
}

#[test]
fn repro_prompt_only_osc_shell_running_command_and_restart_startup_clock() {
    let (mut desk, mut window, session) = shell_desk();
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    // Shell emits OSC 133;A (prompt shown) but NEVER emits 133;C.
    desk.holder(|h| {
        h.reads_all();
        h.prints(child, b"\x1b]133;A\x07$ ");
        h.sends(child)
    });
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&shell.tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::AtPrompt), "{shows:?}");

    // The holder samples before the shell hands the terminal over, and no more output comes.
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 1, own: true, same_program: true, line_editing: true });
    desk.asks(&mut window, TerminalSendText { tab: shell.tab, text: Text::new("sleep 30").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut window), Done);
    desk.holder(|h| h.reads_all());
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 99, own: false, same_program: true, line_editing: false });
    desk.hears(&mut window);
    let shows = &window.views.views().tabs.as_ref().unwrap().0[&shell.tab].shows;
    assert!(matches!(shows, TabShows::Shell(s) if s.state == ShellState::Running), "Enter must consume the previous prompt despite a delayed foreground handoff: {shows:?}");

    // CloseRule::Auto MUST ask confirmation (cannot silently kill running command in prompt-only OSC shell!).
    desk.asks(&mut window, TabClose { tab: shell.tab, comments: None, unsaved: None });
    let Asks(_, words, Some(_)) = desk.answer(&mut window) else { panic!("Auto must confirm closing prompt-only shell with foreground program") };
    assert!(words.contains("still runs"), "{words}");

    desk.holder(|h| {
        h.set_front(child, record::Front { group: 1, own: true, same_program: true, line_editing: true });
        h.prints(child, b"\x1b]133;A\x07$ ");
        h.sends(child)
    });
    desk.hears(&mut window);
    assert!(matches!(&window.views.views().tabs.as_ref().unwrap().0[&shell.tab].shows,TabShows::Shell(s) if s.state==ShellState::AtPrompt));

    // Restart core when holder reports child age_ms >= 3000ms -> restarted core must NOT reset startup clock!
    let (mut desk2, mut window2, session2) = shell_desk();
    desk2.asks(&mut window2, ShellOpen { session: session2, folder: None, pane: None, size: None });
    let (shell2, child2) = finish_shell_start(&mut desk2, &mut window2);
    desk2.there.0.borrow_mut().now += 5_000;
    desk2.restart(Ends::Killed);
    desk2.attaches();
    desk2.does(|cx| launch::users_environment(cx, [("HOME".into(), "/home/ada".into()), ("SHELL".into(), "/bin/zsh".into())].into()));
    let mut window2 = looks(&mut desk2);
    desk2.watch(&mut window2, &[ViewName::Tabs]);
    desk2.holder(|h| h.reads_all());
    desk2.hears(&mut window2);
    let shows2 = &window2.views.views().tabs.as_ref().unwrap().0[&shell2.tab].shows;
    assert!(matches!(shows2, TabShows::Shell(s) if s.state == ShellState::Unknown), "restarted core with age_ms=5000 must NOT restart Starting clock: {shows2:?}");

    // Line-editing prompt without OSC 133 -> AtPrompt!
    desk2.there.0.borrow_mut().holder.set_front(child2, record::Front { group: 1, own: true, same_program: true, line_editing: true });
    desk2.does(|cx| _ = terminal::ask_front(cx, child2));
    desk2.holder(|h| h.reads_all());
    desk2.hears(&mut window2);
    let shows3 = &window2.views.views().tabs.as_ref().unwrap().0[&shell2.tab].shows;
    assert!(matches!(shows3, TabShows::Shell(s) if s.state == ShellState::AtPrompt), "own+same_program+line_editing must report AtPrompt without OSC 133: {shows3:?}");
}

#[test]
fn viewer_enter_fences_prompt_replay_and_stale_front_after_restart() {
    for lost in [false, true] {
        let (mut desk, mut window, session) = shell_desk();
        desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
        let (shell, child) = finish_shell_start(&mut desk, &mut window);
        desk.holder(|h| {
            h.reads_all();
            h.prints(child, b"\x1b]133;A\x07");
            h.sends(child)
        });
        desk.happens(|cx| terminal::testing::user_types(cx, child, "run\r"));
        desk.holder(|h| h.reads_all());
        assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::Running);
        assert_eq!(desk.there.0.borrow().holder.got(child).0, b"run\r");
        if lost {
            // As when the drive could not record viewer input already accepted by the holder.
            assert!(desk.there.0.borrow_mut().store.remove(&("shell_submitted".into(), child.get().to_string())).is_some());
        }
        desk.restart(Ends::Killed);
        desk.attaches();
        desk.holder(|h| h.reads_all());
        assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::Running);
        desk.holder(|h| {
            h.prints(child, b"\x1b]133;A\x07");
            h.sends(child)
        });
        assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::AtPrompt);
    }
}

#[test]
fn controlled_send_text_refuses_unknown_shell_state() {
    let (mut desk, mut window, session) = shell_desk();
    desk.does(|cx| may(cx, 20, Level::Free, Some(Reach::AllLocal)));
    let mut other_agent = desk.program(for_agent(20));

    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    let (shell, child) = finish_shell_start(&mut desk, &mut window);
    desk.hears(&mut window);

    // Non-OSC shell running a builtin/script (`own: true, same_program: true, line_editing: false`).
    // Expire STARTUP_LIMIT without draining the holder's FrontIs answer yet so core has front == None -> Unknown.
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 1, own: true, same_program: true, line_editing: false });
    desk.later(Duration::from_secs(4));
    assert_eq!(desk.model()[terminal::Terminals].front(child), None);
    assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::Unknown);

    // Case 1: front == None (ShellState::Unknown) -> controlled send MUST be refused, nothing written.
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo injected-no-front").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Refused(ErrorCode::NotNow), "controlled send must refuse ShellState::Unknown when front == None");
    desk.holder(|h| h.reads_all());
    assert!(desk.there.0.borrow().holder.got(child).0.is_empty(), "nothing may be written when front == None");

    // Case 2: front == Some(own=true, same_program=true, line_editing=false) (ShellState::Unknown) -> controlled send MUST be refused, nothing written.
    assert_eq!(desk.model()[terminal::Terminals].front(child), Some(record::Front { group: 1, own: true, same_program: true, line_editing: false }));
    assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::Unknown);
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo injected-no-line-edit").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Refused(ErrorCode::NotNow), "controlled send must refuse ShellState::Unknown when line_editing == false");
    desk.holder(|h| h.reads_all());
    assert!(desk.there.0.borrow().holder.got(child).0.is_empty(), "nothing may be written when line_editing == false");

    // Contrast: once the non-OSC shell enters line_editing == true (ShellState::AtPrompt),
    // controlled send requires Needs::LineEditing on the holder and succeeds when line editing holds.
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 1, own: true, same_program: true, line_editing: true });
    desk.does(|cx| _ = terminal::ask_front(cx, child));
    desk.holder(|h| h.reads_all());
    assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::AtPrompt);

    // Flip line_editing to false on the holder right before InputIfIdle runs -> Needs::LineEditing refuses!
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 1, own: true, same_program: true, line_editing: false });
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo raced").unwrap(), submit: Some(false), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Pending);
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.answer(&mut other_agent), finished(Refused(ErrorCode::NotNow)), "non-OSC AtPrompt must require Needs::LineEditing");
    assert!(desk.there.0.borrow().holder.got(child).0.is_empty());

    // Restore line_editing == true on the holder -> controlled send succeeds on non-OSC AtPrompt.
    desk.there.0.borrow_mut().holder.set_front(child, record::Front { group: 1, own: true, same_program: true, line_editing: true });
    assert_eq!(super::super::shell::state(desk.model(), shell.tab), ShellState::AtPrompt);
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo ok").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Pending);
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.answer(&mut other_agent), finished(Done));
    assert_eq!(desk.there.0.borrow().holder.got(child).0, b"echo ok\r");
}
