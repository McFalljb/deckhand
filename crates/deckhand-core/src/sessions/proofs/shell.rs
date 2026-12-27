//! Shells in tabs and split panes, `terminal.send_text`, `terminal.copy_selection`,
//! prompt/folder tracking, close confirmation rules, and core restart survival.

use std::time::Duration;

use deckhand_holder_wire::{launch::Role, record};
use deckhand_protocol::{
    caller::{AgentRole, Caller},
    command::desk::{ConfirmAccept, Direction, Done, NewShell, PaneContent, PaneResize, PaneSplit, SettingSet, ShellOpen, StartSize, TabClose, TabReply, TerminalCopySelection, TerminalSendText},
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

    // Before OSC 133: Unknown.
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

    // Outside agent cannot type while shell prompt is Unknown!
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("echo hi").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Refused(ErrorCode::NotNow));

    // User CAN type even when shell state is Unknown, and submit appends '\r'.
    desk.asks(&mut window, TerminalSendText { tab: shell.tab, text: Text::new("echo user").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut window), Done);
    desk.holder(|h| h.reads_all());
    assert_eq!(desk.there.0.borrow().holder.got(child).0, b"echo user\r");

    // Once shell reports OSC 133;A (AtPrompt), outside agent CAN type.
    // While earlier input has not yet been read by the program, SendTextWait queues until Accepted!
    desk.holder(|h| {
        h.prints(child, b"\x1b]133;A\x07");
        h.sends(child)
    });
    desk.hears(&mut window);
    desk.asks(&mut other_agent, TerminalSendText { tab: shell.tab, text: Text::new("ls").unwrap(), submit: Some(true), generated: None });
    assert_eq!(desk.answer(&mut other_agent), Pending);
    desk.holder(|h| h.reads_input(child, 1024));
    assert_eq!(desk.answer(&mut other_agent), finished(Done));
    desk.holder(|h| h.reads_all());
    desk.holder(|h| h.reads_input(child, 1024));
    assert_eq!(desk.there.0.borrow().holder.got(child).0, b"echo user\rls\r");

    // Once shell enters Running (OSC 133;C), outside agent is refused again!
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
    // Open a shell, keep it in Starting (before holder confirms Runs), and even simulate a
    // startup rc foreground child (`Terminals::put(child, "brew")`).
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    desk.hears(&mut window);
    let (&tab, _) = window.views.views().tabs.as_ref().unwrap().0.iter().next().unwrap();
    let child = {
        let h = &mut desk.there.0.borrow_mut().holder;
        h.reads_all();
        *h.starting().last().expect("starting shell")
    };
    desk.does(|cx| cx.model[terminal::Terminals].put(child, "brew"));

    // Under default CloseRule::Auto, closing a Starting shell asks nothing even with an rc child!
    desk.asks(&mut window, TabClose { tab, comments: None, unsaved: None });
    assert_eq!(desk.answer(&mut window), Pending, "Starting shell stops rc child directly with NO confirmation under Auto");
    assert!(desk.model()[terminal::Terminals].is_stopping(child));
    desk.does(|cx| terminal::exited(cx, child, deckhand_protocol::activity::Exit::Code(0)));
    let said = desk.heard(&mut window);
    assert!(said.contains(&finished(Done)), "Starting shell closes cleanly under Auto: {said:?}");
    assert!(!window.views.views().tabs.as_ref().unwrap().0.contains_key(&tab));

    // Under CloseRule::Always, closing a Starting shell DOES ask!
    desk.asks(&mut window, SettingSet { setting: Setting::CloseConfirm(CloseConfirm { kind: TabKind::Shell, rule: CloseRule::Always, harness: None }) });
    assert_eq!(desk.answer(&mut window), Done);
    desk.asks(&mut window, ShellOpen { session, folder: None, pane: None, size: None });
    desk.hears(&mut window);
    let (&tab2, _) = window.views.views().tabs.as_ref().unwrap().0.iter().next().unwrap();
    desk.asks(&mut window, TabClose { tab: tab2, comments: None, unsaved: None });
    let Asks(ask, words, Some(token)) = desk.answer(&mut window) else { panic!("CloseRule::Always must ask even for Starting shell") };
    assert!(words.contains("still open"), "{words}");
    desk.asks(&mut window, ConfirmAccept { ask, token });
    let said = desk.heard(&mut window);
    assert!(said.contains(&Done) && said.contains(&finished(Done)), "{said:?}");
}
