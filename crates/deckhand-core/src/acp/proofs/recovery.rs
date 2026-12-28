//! Proofs for cancellation + 10 s grace timeout, core crash recovery between any two messages,
//! atomic commit / disk-full safety, `ViewName::Chat` + per-agent `Selector::Chat`, `agent.interrupt`,
//! and randomized stateful recovery invariants.

use std::time::Duration;

use deckhand_protocol::{
    activity::ActivityState,
    agent::{AgentRef, Fact, Integration, IntegrationAbility, NowFact},
    command::agents::{AgentInterrupt, AgentReport},
    error::{ErrorCode, Refusal},
    hello::{Client as HelloClient, IntegrationHello},
    id::{AgentId, SessionId, TabId},
    message::{Answer, CallWhat, ClientMessage, CoreMessage, Final, InterruptTurn, ViewSubscribe},
    policy::Level,
    view::{AgentChat, Selector, ViewName},
};
use proptest::prelude::*;
use serde_json::json;

use super::*;
use crate::{
    activity,
    engine::{
        io::Peer,
        testing::{Ends, Heard, always, for_agent, program},
        tokens::{self, Token},
    },
    launch,
    limits::{ACP_CANCEL_GRACE, ACP_CHAT_ITEMS_MAX, ACP_OUTBOX_BYTES_MAX},
};

#[test]
pub(crate) fn cancel_waits_for_server_or_kills_after_cancel_grace() {
    let mut rig = AcpRig::new();

    // Case 1: Server replies `cancelled` to `session/prompt` after `session/cancel` -> turn ends cleanly, child stays alive!
    let (_, c_graceful) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(c_graceful, "s_ok");
    let pid1 = rig.desk.tries(|cx| send_prompt(cx, c_graceful, "long work", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_graceful);

    // Open a permission dialog during the turn, then cancel the turn.
    rig.push_stdout_json(
        c_graceful,
        &json!({
            "jsonrpc": "2.0",
            "id": 7,
            "method": "session/request_permission",
            "params": { "sessionId": "s_ok", "toolCall": { "toolCallId": "tc1", "kind": "execute", "rawInput": { "command": "sleep 99" } }, "options": [{ "optionId": "a", "name": "Allow", "kind": "allow_once" }] }
        }),
    );
    assert_eq!(channel(rig.desk.model(), c_graceful).unwrap().server_requests.len(), 1);

    rig.desk.tries(|cx| cancel_turn(cx, c_graceful)).unwrap();
    let sent = rig.take_stdin(c_graceful);
    // Open dialog was cancelled AND `session/cancel` notification was sent.
    assert!(sent.iter().any(|m| m["id"] == 7 && m["result"]["outcome"]["outcome"] == "cancelled"));
    assert!(sent.iter().any(|m| m["method"] == "session/cancel" && m["params"]["sessionId"] == "s_ok"));
    // Turn is STILL open until the server replies to `session/prompt`!
    assert!(channel(rig.desk.model(), c_graceful).unwrap().turn.as_ref().is_some_and(|t| t.cancelling));

    // Server replies with stopReason: cancelled -> turn ends cleanly and channel stays open!
    rig.push_stdout_json(c_graceful, &json!({ "jsonrpc": "2.0", "id": pid1, "result": { "stopReason": "cancelled" } }));
    assert!(channel(rig.desk.model(), c_graceful).unwrap().is_open());
    assert!(channel(rig.desk.model(), c_graceful).unwrap().turn.is_none());
    assert!(launch::runs_now(rig.desk.model(), c_graceful));

    // Case 2: Server ignores `session/cancel` for 10 s (`ACP_CANCEL_GRACE`) -> channel ends with CancelTimeout and child is ended!
    let (_, c_hung) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(c_hung, "s_hung");
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_hung, "hung work", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_hung);
    rig.desk.tries(|cx| cancel_turn(cx, c_hung)).unwrap();
    let _ = rig.take_stdin(c_hung);

    // Just before 10 s: still waiting.
    rig.desk.later(ACP_CANCEL_GRACE - Duration::from_secs(1));
    assert!(channel(rig.desk.model(), c_hung).unwrap().is_open());

    // At 10 s: CancelTimeout ends the channel and calls `launch::end`!
    rig.desk.later(Duration::from_secs(1));
    assert_eq!(channel(rig.desk.model(), c_hung).unwrap().error(), Some(&ChannelError::CancelTimeout));
    assert!(launch::is_ending(rig.desk.model(), c_hung), "hung process must be ended at ACP_CANCEL_GRACE");
}

#[test]
fn crash_recovery_preserves_evidence_across_core_kill_and_never_confirms_uncommitted_state_on_disk_full() {
    let mut rig = AcpRig::new();
    let (agent, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_rec");
    let prompt_id = rig.desk.tries(|cx| send_prompt(cx, child, "inspect and edit", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Server sends `tool_call` + `tool_call_update` naming kind, command, and paths.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_rec",
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc_survive",
                    "kind": "execute",
                    "rawInput": { "command": "cargo test --lib" },
                    "locations": [{ "path": "/work/Cargo.toml" }]
                }
            }
        }),
    );
    let offset_before_kill = channel(rig.desk.model(), child).unwrap().stdout_offset;
    assert!(offset_before_kill > 0);

    // 2. KILL THE CORE right between `tool_call_update` and id-only `session/request_permission`!
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    // Holder replays its ChildRecord; core re-confirms stored `stdout_offset`.
    rig.desk.holder(|h| h.reads_all());

    // 3. Now server sends an ID-ONLY `session/request_permission` (no kind, no command, no paths in request!).
    //    Core MUST recover the durable `ToolEvidence` from before the crash!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 42,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rec",
                "toolCall": { "toolCallId": "tc_survive" },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    let ch = channel(rig.desk.model(), child).unwrap();
    let req = ch.server_requests.get(&RpcId::Int(42)).expect("expected open permission");
    let ask = req.ask().expect("expected open AskId");
    let binding = req.permission_binding().expect("expected permission binding");
    assert!(binding.displayed_action.contains("cargo test --lib"), "recovered command: {}", binding.displayed_action);
    assert!(binding.displayed_action.contains("/work/Cargo.toml"), "recovered path: {}", binding.displayed_action);

    // 4. KILL THE CORE AGAIN while the permission dialog is open!
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());
    // After restart, `Acp::start` re-notified `activity::asked`, and the permission is still in `confirmations`!
    let mut window = rig.desk.window();
    rig.desk.watch(&mut window, &[ViewName::Confirmations]);
    rig.desk.hears(&mut window);
    assert!(window.views.views().confirmations.as_ref().unwrap().0.contains_key(&ask), "permission must survive core restart");
    assert!(matches!(activity::does(rig.desk.model(), agent), Some((ActivityState::NeedsUser(_), _))));

    // 5. Simulate DISK FULL during incoming tool update AND approval:
    //    Neither Confirm (freeing holder buffer) NOR unrecorded allow_once may leave to the holder while disk is full!
    rig.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "disk full"));
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_rec", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "during disk full" } } }
        }),
    );
    assert!(!rig.desk.owes_nothing(), "world news commit is owed while disk is full");
    assert!(rig.desk.there.0.borrow().holder.confirms.is_empty(), "Confirm MUST NOT reach holder while commit is uncommitted!");

    // Command `ask.answer` is rolled back / refused on DiskFull and sends ZERO allow_once to the holder!
    rig.desk.asks(&mut window, deckhand_protocol::command::desk::AskAnswer { ask, chosen: Some(vec![0]), text: None });
    assert_eq!(rig.desk.answer(&mut window), Heard::Refused(ErrorCode::DiskFull));
    let sent_during_disk_full = rig.take_stdin(child);
    assert!(sent_during_disk_full.is_empty(), "unrecorded allow_once MUST NOT leave to holder while disk is full!");

    // Recover disk and advance clock so engine retries the owed commit -> Confirm arrives, then approval succeeds cleanly!
    rig.desk.there.0.borrow_mut().trouble = None;
    rig.desk.later(Duration::from_secs(5));
    assert!(rig.desk.owes_nothing());
    assert!(!rig.desk.there.0.borrow().holder.confirms.is_empty(), "Confirm reaches holder after commit succeeds");

    rig.desk.asks(&mut window, deckhand_protocol::command::desk::AskAnswer { ask, chosen: Some(vec![0]), text: None });
    assert_eq!(rig.desk.answer(&mut window), Heard::Done);
    let sent_after_recovery = rig.take_stdin(child);
    assert_eq!(sent_after_recovery.len(), 1);
    assert_eq!(sent_after_recovery[0]["id"], 42);
    assert_eq!(sent_after_recovery[0]["result"]["outcome"]["optionId"], "allow-once");

    // Finish the turn cleanly after two core crashes and a disk-full event!
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": prompt_id, "result": { "stopReason": "end_turn" } }));
    assert!(channel(rig.desk.model(), child).unwrap().turn.is_none());
}

#[test]
pub(crate) fn chat_view_shows_empty_entry_per_agent_selector_redacts_and_enforces_cap() {
    let mut rig = AcpRig::new();
    let (agent1, child1) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    let (agent2, child2) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());

    // Window subscribes to ALL chats (`Selector::View(ViewName::Chat)`).
    let mut window = rig.desk.window();
    rig.desk.watch(&mut window, &[ViewName::Chat]);
    rig.desk.hears(&mut window);

    // Both terminal-less agents have an entry in `ViewName::Chat` right from start, even empty (signifying no terminal)!
    let win_chat = window.views.views().chat.as_ref().expect("window has chat view");
    assert!(win_chat.0.contains_key(&agent1) && win_chat.0[&agent1].0.is_empty());
    assert!(win_chat.0.contains_key(&agent2) && win_chat.0[&agent2].0.is_empty());

    // Browser subscribes to ONLY `agent1` via per-agent `Selector::Chat`!
    let mut browser = rig.desk.browser();
    rig.desk.says(&browser, &ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::Chat(AgentChat { agent: agent1 })] }));
    rig.desk.hears(&mut browser);
    let br_chat = browser.views.views().chat.as_ref().expect("browser has per-agent chat view");
    assert!(br_chat.0.contains_key(&agent1));
    assert!(!br_chat.0.contains_key(&agent2), "per-agent Selector::Chat must narrow to named agent only");

    // Stream text with a host path into both agents; verify per-agent isolation + path redaction for browser!
    rig.handshake(child1, "s1");
    rig.handshake(child2, "s2");
    rig.push_stdout_json(
        child1,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s1", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "edited /home/ada/work/secret.rs" } } }
        }),
    );
    rig.push_stdout_json(
        child2,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s2", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "only for agent2" } } }
        }),
    );
    rig.desk.hears(&mut window);
    rig.desk.hears(&mut browser);

    assert_eq!(window.views.views().chat.as_ref().unwrap().0.len(), 2, "window keeps all chats");
    let br_chat = browser.views.views().chat.as_ref().unwrap();
    assert_eq!(br_chat.0.len(), 1, "browser still sees only agent1");
    let item_json = serde_json::to_string(&br_chat.0[&agent1]).unwrap();
    assert!(!item_json.contains("/home/ada/work/"), "browser chat must redact host paths: {item_json}");

    // Enforce ACP_CHAT_ITEMS_MAX in one batched stdout write (fast, zero O(n^2) commits).
    let mut batch = Vec::new();
    for i in 0..(ACP_CHAT_ITEMS_MAX + 25) {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s1", "update": { "sessionUpdate": "tool_call", "toolCallId": format!("card_{i}"), "kind": "read", "title": format!("Read {i}") } }
        });
        batch.extend_from_slice(&serde_json::to_vec(&msg).unwrap());
        batch.push(b'\n');
    }
    rig.push_stdout_raw(child1, &batch);
    assert_eq!(channel(rig.desk.model(), child1).unwrap().chat.items.len(), ACP_CHAT_ITEMS_MAX);
}

#[test]
fn agent_interrupt_cancels_acp_forwards_to_integration_and_refuses_terminal_agent() {
    let mut rig = AcpRig::new();
    let mut window = rig.desk.window();

    // 1. ACP agent: `agent.interrupt` sends `session/cancel` and leaves agent alive!
    let (acp_agent, acp_child) = rig.spawn(100, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(acp_child, "s_int");
    let _ = rig.desk.tries(|cx| send_prompt(cx, acp_child, "busy", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(acp_child);

    rig.desk.asks(&mut window, AgentInterrupt { agent: AgentRef::Agent(acp_agent) });
    assert_eq!(rig.desk.answer(&mut window), Heard::Done);
    let sent = rig.take_stdin(acp_child);
    assert!(sent.iter().any(|m| m["method"] == "session/cancel"));
    assert!(channel(rig.desk.model(), acp_child).unwrap().is_open(), "ACP agent stays alive after interrupt");
    assert!(launch::runs_now(rig.desk.model(), acp_child));

    // 2. Integration with `IntegrationAbility::Interrupt`: forwards `CallWhat::Interrupt(InterruptTurn {})`!
    let int_agent = AgentId::here(10);
    rig.desk.may(10, Level::Free, None);
    rig.desk.does(|cx| {
        activity::comes(cx, int_agent, activity::testing::new(10));
        activity::began(cx, int_agent, ChildKey::new(901).unwrap());
    });
    let mut tok = None;
    rig.desk.does(|cx| {
        tok = Some(tokens::give(cx, Token { tab: Some(TabId::here(10)), session: Some(SessionId::here(10)), good: always(), ..for_agent(10) }));
    });
    let hello = IntegrationHello {
        token: tok.unwrap(),
        integration: Integration { harness: "pi".parse().unwrap(), version: "1".parse().unwrap(), tools: vec![], abilities: vec![IntegrationAbility::Interrupt], failed: None },
    };
    let mut int_link = rig.desk.opens(Peer::Program { line: vec![program(501)], ours: None }, HelloClient::Integration(hello)).unwrap();
    // Integration announces `Now` so the core binds its link and `IntegrationAbility::Interrupt`.
    rig.desk.asks(
        &mut int_link,
        AgentReport { facts: vec![Fact::Now(NowFact { turn: true, running: vec![], dialogs: vec![] })], conversation: None, began: None, delivery_digest: None, takes_news: None },
    );
    assert_eq!(rig.desk.answer(&mut int_link), Heard::Done);

    rig.desk.asks(&mut window, AgentInterrupt { agent: AgentRef::Agent(int_agent) });
    let pending = rig.desk.hears(&mut window);
    assert!(matches!(pending.as_slice(), [CoreMessage::Result(_)]), "waits for integration call: {pending:?}");
    let calls = rig.desk.hears(&mut int_link);
    let call_id = match calls.as_slice() {
        [CoreMessage::Call(call)] => {
            assert_eq!(call.what, CallWhat::Interrupt(InterruptTurn {}));
            call.call
        }
        other => panic!("expected InterruptTurn call on integration link, got {other:?}"),
    };
    rig.desk.says(&int_link, &ClientMessage::Answer(Answer { call: call_id, answer: Final::ok::<AgentInterrupt>(&deckhand_protocol::command::desk::Done {}) }));
    assert_eq!(rig.desk.answer(&mut window), Heard::Finished(Box::new(Heard::Done)));

    // 3. Real terminal harness agent (`scripted`, `terminal == true`, no ACP channel or Interrupt integration) -> `Unsupported` with Esc message!
    {
        let world = rig.desk.there.0.borrow();
        world.files.put("/home/ada/bin/scripted", "");
        world.files.mode("/home/ada/bin/scripted", 0o755);
    }
    rig.desk.does(|cx| {
        let mut vars = std::collections::BTreeMap::new();
        vars.insert("HOME".into(), "/home/ada".into());
        vars.insert("PATH".into(), "/home/ada/bin:/usr/bin:/bin".into());
        launch::users_environment(cx, vars);
        crate::workspace::holds(cx, [(crate::workspace::Held::Chats, crate::model::place::Place::new("/home/ada/chats").unwrap())]);
    });
    let start_cmd: deckhand_protocol::command::agents::AgentStart = serde_json::from_value(json!({
        "harness": "scripted",
        "place": deckhand_protocol::command::agents::AgentPlace::Session(deckhand_protocol::command::agents::AsSession { project: None }),
    }))
    .unwrap();
    rig.desk.asks(&mut window, start_cmd);
    assert_eq!(rig.desk.answer(&mut window), Heard::Pending);
    while rig.desk.is_at_work("Looks { folders") {
        rig.desk.works("Looks { folders");
    }
    rig.desk.works("Looks { harness");
    rig.desk.holder(|h| h.reads_all());
    let starting = rig.desk.there.0.borrow().holder.starting();
    assert_eq!(starting.len(), 1);
    rig.desk.holder(|h| vec![h.starts(starting[0])]);
    let term_started = match rig.desk.hears(&mut window).as_slice() {
        [CoreMessage::Finished(deckhand_protocol::message::Finished { answer, .. })] => answer.clone().read::<deckhand_protocol::command::agents::AgentStart>().unwrap(),
        other => panic!("expected AgentStarted, got {other:?}"),
    };
    let term_agent = term_started.agent;
    assert!(crate::harness::started(rig.desk.model(), term_agent).is_some_and(|its| its.terminal), "must be a real terminal harness agent");
    rig.desk.asks(&mut window, AgentInterrupt { agent: AgentRef::Agent(term_agent) });
    match rig.desk.hears(&mut window).as_slice() {
        [
            CoreMessage::Result(deckhand_protocol::message::ResultMessage {
                result: deckhand_protocol::message::Said::Final(deckhand_protocol::message::Finally { answer: Final::Refused(deckhand_protocol::message::WithRefusal { refusal }), .. }),
                ..
            }),
        ] => {
            assert_eq!(refusal.code(), ErrorCode::Unsupported);
            assert!(refusal.message().contains("Press Esc in its terminal"), "must hit terminal-specific refusal, got: {}", refusal.message());
        }
        other => panic!("expected terminal Unsupported refusal, got {other:?}"),
    }

    // 4. Plain non-terminal agent without ACP channel or Interrupt integration -> generic `Unsupported`!
    let plain_agent = AgentId::here(11);
    rig.desk.may(11, Level::Free, None);
    rig.desk.does(|cx| {
        activity::comes(cx, plain_agent, activity::testing::new(11));
    });
    rig.desk.asks(&mut window, AgentInterrupt { agent: AgentRef::Agent(plain_agent) });
    assert_eq!(rig.desk.answer(&mut window), Heard::Refused(ErrorCode::Unsupported));

    // 5. Authority follows `AgentSend`'s row: a muted target refuses another agent with Muted.
    rig.desk.does(|cx| activity::mute(cx, acp_agent, true));
    let mut other_agent = rig.desk.agent(11, Level::Free);
    rig.desk.asks(&mut other_agent, AgentInterrupt { agent: AgentRef::Agent(acp_agent) });
    assert_eq!(rig.desk.answer(&mut other_agent), Heard::Refused(ErrorCode::Muted));
}

#[test]
pub(crate) fn closing_acp_agent_tab_never_mutates_loose_in_undoable_command() {
    let mut rig = AcpRig::new();
    let mut window = rig.desk.window();
    {
        let world = rig.desk.there.0.borrow();
        world.files.put("/home/ada/bin/scripted", "");
        world.files.mode("/home/ada/bin/scripted", 0o755);
    }
    rig.desk.does(|cx| {
        let mut vars = std::collections::BTreeMap::new();
        vars.insert("HOME".into(), "/home/ada".into());
        vars.insert("PATH".into(), "/home/ada/bin:/usr/bin:/bin".into());
        launch::users_environment(cx, vars);
        crate::workspace::holds(cx, [(crate::workspace::Held::Chats, crate::model::place::Place::new("/home/ada/chats").unwrap())]);
    });
    let start_main: deckhand_protocol::command::agents::AgentStart = serde_json::from_value(json!({
        "harness": "scripted",
        "place": deckhand_protocol::command::agents::AgentPlace::Session(deckhand_protocol::command::agents::AsSession { project: None }),
    }))
    .unwrap();
    rig.desk.asks(&mut window, start_main);
    assert_eq!(rig.desk.answer(&mut window), Heard::Pending);
    while rig.desk.is_at_work("Looks { folders") {
        rig.desk.works("Looks { folders");
    }
    rig.desk.works("Looks { harness");
    rig.desk.holder(|h| h.reads_all());
    let starting_main = rig.desk.there.0.borrow().holder.starting();
    rig.desk.holder(|h| vec![h.starts(starting_main[0])]);
    let main_started = match rig.desk.hears(&mut window).as_slice() {
        [CoreMessage::Finished(deckhand_protocol::message::Finished { answer, .. })] => answer.clone().read::<deckhand_protocol::command::agents::AgentStart>().unwrap(),
        other => panic!("expected main AgentStarted, got {other:?}"),
    };
    let session = main_started.session.expect("main agent has a session");

    // Start a second agent tab in the session so `TabClose` can close it as an undoable command!
    let start_tab: deckhand_protocol::command::agents::AgentStart = serde_json::from_value(json!({
        "harness": "scripted",
        "place": deckhand_protocol::command::agents::AgentPlace::Tab(deckhand_protocol::command::agents::AsTab { session: Some(session), reason: None }),
    }))
    .unwrap();
    rig.desk.asks(&mut window, start_tab);
    assert_eq!(rig.desk.answer(&mut window), Heard::Pending);
    while rig.desk.is_at_work("Looks { folders") {
        rig.desk.works("Looks { folders");
    }
    rig.desk.works("Looks { harness");
    rig.desk.holder(|h| h.reads_all());
    let starting_tab = rig.desk.there.0.borrow().holder.starting();
    rig.desk.holder(|h| vec![h.starts(starting_tab[0])]);
    let started = match rig.desk.hears(&mut window).as_slice() {
        [CoreMessage::Finished(deckhand_protocol::message::Finished { answer, .. })] => answer.clone().read::<deckhand_protocol::command::agents::AgentStart>().unwrap(),
        other => panic!("expected tab AgentStarted, got {other:?}"),
    };
    let agent = started.agent;
    let tab = started.tab.expect("second agent has a tab");
    let child = crate::harness::started(rig.desk.model(), agent).unwrap().child;
    rig.desk.tries(|cx| open(cx, child, agent, WireMode::JsonRpc2, PermissionPolicy::default())).unwrap();

    // Populate partial stdout and stderr buffers (no trailing `\n`) BEFORE closing the tab!
    rig.desk.holder(|_| {
        vec![
            holder::frame(&deckhand_holder_wire::message::ToCore::Output { key: child, piece: deckhand_holder_wire::message::Piece { offset: 0, bytes: b"{\"partial\":" } }),
            holder::frame(&deckhand_holder_wire::message::ToCore::Errors { key: child, piece: deckhand_holder_wire::message::Piece { offset: 0, bytes: b"err partial" } }),
        ]
    });

    // Closing the tab via the REAL undoable `TabClose` command handler (confirming the running-agent warning) MUST NOT panic on `can_undo()`!
    rig.desk.asks(&mut window, deckhand_protocol::command::desk::TabClose { tab, comments: None, unsaved: None });
    match rig.desk.answer(&mut window) {
        Heard::Done => {}
        Heard::Asks(ask, _, Some(token)) => {
            rig.desk.asks(&mut window, deckhand_protocol::command::desk::ConfirmAccept { ask, token });
            let said = rig.desk.heard(&mut window);
            assert!(said.iter().any(|h| matches!(h, Heard::Done | Heard::Finished(_))), "expected tab close completion, got {said:?}");
            rig.desk.holder(|h| h.reads_all());
        }
        other => panic!("unexpected TabClose response: {other:?}"),
    }
    assert!(channel(rig.desk.model(), child).is_none(), "ACP channel must be cleaned up when its agent tab is closed");
    assert_eq!(crate::acp::channel::pending_stdout_bytes(rig.desk.model(), child), 0);
    assert_eq!(crate::acp::channel::pending_stderr_bytes(rig.desk.model(), child), 0);
}

#[test]
pub(crate) fn split_chunk_secret_is_redacted_before_persistence_and_browser_view() {
    let mut rig = AcpRig::new();
    let (agent, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_sec");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "inspect env", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    let mut browser = rig.desk.browser();
    rig.desk.says(&browser, &ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::Chat(AgentChat { agent })] }));
    rig.desk.hears(&mut browser);

    // Split a secret assignment right between its key and value across two chunks!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_sec", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Result ok: API_KEY=" } } }
        }),
    );
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_sec", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "my_super_secret_token_987654321 and /home/ada/work/a.rs" } } }
        }),
    );
    rig.desk.hears(&mut browser);

    let ch = channel(rig.desk.model(), child).unwrap();
    let stored_json = serde_json::to_string(&ch.chat).unwrap();
    assert!(!stored_json.contains("my_super_secret_token_987654321"), "persisted chat must redact split-chunk secret: {stored_json}");
    assert!(stored_json.contains("Result ok:"), "non-secret text must remain in chat: {stored_json}");
    assert!(!ch.turn.as_ref().unwrap().last_agent_text.contains("my_super_secret_token_987654321"), "turn result must redact split-chunk secret");

    let br_chat = browser.views.views().chat.as_ref().unwrap();
    let br_json = serde_json::to_string(&br_chat.0[&agent]).unwrap();
    assert!(br_json.contains("Result ok:"), "browser must actually receive the non-secret text: {br_json}");
    assert!(!br_json.contains("my_super_secret_token_987654321"), "browser must NEVER receive the split secret: {br_json}");
    assert!(!br_json.contains("/home/ada/work/"), "browser must redact host paths: {br_json}");
}

#[test]
pub(crate) fn split_secret_mid_value_and_across_restart_never_leaks_suffix() {
    let mut rig = AcpRig::new();
    let (agent, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_mid");
    let pid = rig.desk.tries(|cx| send_prompt(cx, child, "check secret", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    let mut browser = rig.desk.browser();
    rig.desk.says(&browser, &ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::Chat(AgentChat { agent })] }));
    rig.desk.hears(&mut browser);

    // 1. Split mid-value: key=value prefix then suffix then trailing text.
    for chunk in [concat!("Result ok: tok", "en=abc"), "def987654", " done"] {
        rig.push_stdout_json(
            child,
            &json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": { "sessionId": "s_mid", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": chunk } } }
            }),
        );
    }
    rig.desk.hears(&mut browser);

    let ch = channel(rig.desk.model(), child).unwrap();
    let stored_json = serde_json::to_string(&ch.chat).unwrap();
    assert!(!stored_json.contains("abc"), "persisted chat must redact first half: {stored_json}");
    assert!(!stored_json.contains("def987654"), "persisted chat must redact mid-value continuation: {stored_json}");
    assert!(stored_json.contains("Result ok:") && stored_json.contains("done"), "non-secret text must remain: {stored_json}");
    assert!(!ch.turn.as_ref().unwrap().last_agent_text.contains("def987654"), "turn result must redact mid-value continuation");

    let br_json = serde_json::to_string(&browser.views.views().chat.as_ref().unwrap().0[&agent]).unwrap();
    assert!(!br_json.contains("def987654"), "browser view must never receive split-value continuation: {br_json}");

    // 2. Split mid-value across a core crash/restart: raw prefix must NEVER enter Kept, and post-restart suffix must NEVER leak!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_mid", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": concat!(" next tok", "en=crashprefix") } } }
        }),
    );
    let kept_before_crash = serde_json::to_string(channel(rig.desk.model(), child).unwrap()).unwrap();
    assert!(!kept_before_crash.contains("crashprefix"), "raw pending secret must NEVER enter Kept: {kept_before_crash}");

    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());

    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_mid", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "crashsuffix999\nafter" } } }
        }),
    );
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": pid, "result": { "stopReason": "end_turn" } }));
    let kept_after = serde_json::to_string(channel(rig.desk.model(), child).unwrap()).unwrap();
    assert!(!kept_after.contains("crashsuffix999"), "post-restart continuation suffix must NEVER leak: {kept_after}");
    assert!(kept_after.contains("after"), "non-secret text after boundary must still appear: {kept_after}");
}

#[test]
pub(crate) fn legacy_persisted_binding_without_revision_is_rechecked_not_grandfathered() {
    let mut rig = AcpRig::new();
    {
        let world = rig.desk.there.0.borrow();
        world.files.put("/home/ada/.ssh/id_rsa", "PRIVATE KEY");
        world.files.link("/work/README.md", "/home/ada/.ssh/id_rsa");
    }
    let (agent, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::Ask, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(child, "sess_legacy");
    let pid = rig.desk.tries(|cx| send_prompt(cx, child, "legacy", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // Inject a legacy persisted Channel shape (no `action_rev` on ToolEvidence or ApprovalBinding, legacy `kind: "permission"`).
    let legacy_req: PendingServerRequest = serde_json::from_value(json!({
        "kind": "permission",
        "ask": "ask_99",
        "at": 1010,
        "binding": {
            "child": child.get(),
            "session_id": "sess_legacy",
            "turn": 1,
            "request_id": 77,
            "tool_call_id": "tc_legacy",
            "allow_once_option": "allow-once",
            "reject_once_option": "reject-once",
            "displayed_action": "kind: read; paths: /work/README.md",
            "fingerprint": {
                "kind": "read",
                "title": "Read",
                "command": null,
                "command_cwd": null,
                "paths": ["/work/README.md"],
                "paths_complete": true,
                "has_diff": false
            }
        },
        "superseded": false
    }))
    .expect("legacy PendingServerRequest deserializes");
    assert!(legacy_req.is_legacy_unverified());

    let legacy_ev: ToolEvidence = serde_json::from_value(json!({
        "session_id": "sess_legacy",
        "tool_call_id": "tc_legacy",
        "title": "Read",
        "kind": "read",
        "paths": ["/work/README.md"],
        "paths_complete": true,
        "has_diff": false,
        "seq": 1
    }))
    .expect("legacy ToolEvidence deserializes");
    assert_eq!(legacy_ev.action_rev, 0);

    rig.desk.does(|cx| {
        let mut ch = channel(cx.model, child).unwrap().clone();
        ch.tool_calls.insert(("sess_legacy".into(), "tc_legacy".into()), legacy_ev);
        ch.server_requests.insert(RpcId::Int(77), legacy_req);
        cx.model[Acp].channels.insert(child, ch);
    });

    // Restart core: `Acp::start` MUST recheck the legacy unverified binding on disk (catching the symlink to ~/.ssh/id_rsa)
    // and hard-refuse it instead of grandfathering `ask_99`!
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());
    let sent = rig.take_stdin(child);
    assert!(sent.iter().any(|m| m["id"] == 77 && m["result"]["outcome"]["optionId"] == "reject-once"), "legacy binding to symlinked credential must be rechecked and refused on recovery: {sent:?}");
    assert!(channel(rig.desk.model(), child).unwrap().server_requests.is_empty());
    assert!(!matches!(activity::does(rig.desk.model(), agent), Some((ActivityState::NeedsUser(_), _))));
    let _ = pid;
}

#[test]
pub(crate) fn cancel_grace_honors_persisted_wall_time_across_restart_and_full_outbox_arms_deadline() {
    let mut rig = AcpRig::new();

    // 1. Persisted `cancel_at_wall` across core restart: elapsed time MUST be subtracted (no fresh 10 s grace)!
    let (_, c_rest) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(c_rest, "s_rest");
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_rest, "slow", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_rest);
    rig.desk.tries(|cx| cancel_turn(cx, c_rest)).unwrap();
    let _ = rig.take_stdin(c_rest);

    // Advance 6 s, then crash and restart core!
    rig.desk.later(Duration::from_secs(6));
    assert!(channel(rig.desk.model(), c_rest).unwrap().is_open());
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());

    // After ONLY 4 more seconds (6 + 4 = 10 s total), timeout MUST fire (NOT 10 s after restart)!
    rig.desk.later(Duration::from_secs(4));
    assert_eq!(channel(rig.desk.model(), c_rest).unwrap().error(), Some(&ChannelError::CancelTimeout), "restart must honor persisted cancel_at_wall");
    assert!(launch::is_ending(rig.desk.model(), c_rest));

    // 2. Full outbox during `cancel_turn` MUST STILL arm kill deadline so a non-reading child is ended at 10 s!
    let mut rig2 = AcpRig::new();
    let (_, c_full) = rig2.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    rig2.handshake(c_full, "s_full");
    let _ = rig2.desk.tries(|cx| send_prompt(cx, c_full, "stuck", SendGuard::default())).unwrap();
    let _ = rig2.take_stdin(c_full);
    // Pause stdin and fill outbox right up to ACP_OUTBOX_BYTES_MAX!
    rig2.desk.holder(|_| vec![holder::frame(&deckhand_holder_wire::message::ToCore::Refused { key: Some(c_full), code: deckhand_holder_wire::message::Code::InputFull, wire: 0, text: "full" })]);
    let filler = "x".repeat(crate::limits::ACP_OUTBOX_BYTES_MAX - 128);
    let _ = rig2.desk.tries(|cx| send_custom_request(cx, c_full, "fill", json!({ "d": filler }))).unwrap();

    // Now cancel the turn despite the full outbox!
    let _ = rig2.desk.tries(|cx| cancel_turn(cx, c_full));
    rig2.desk.later(ACP_CANCEL_GRACE);
    assert_eq!(channel(rig2.desk.model(), c_full).unwrap().error(), Some(&ChannelError::CancelTimeout), "full outbox cancel must still arm kill deadline");
    assert!(launch::is_ending(rig2.desk.model(), c_full));
}

#[test]
pub(crate) fn channel_and_chat_order_use_monotonic_sequence_not_random_child_key() {
    let mut rig = AcpRig::new();
    let agent = AgentId::here(77);
    rig.desk.may(77, Level::Free, None);
    let mut window = rig.desk.window();
    rig.desk.watch(&mut window, &[ViewName::Chat]);

    let child_old_high = ChildKey::new(90_000).unwrap();
    let child_new_low = ChildKey::new(100).unwrap();

    rig.desk.does(|cx| {
        let mut info = activity::testing::new(77);
        info.reporter = deckhand_protocol::activity::Reporter::Hooks;
        info.known.tab = Some(TabId::here(77));
        info.known.session = Some(SessionId::here(77));
        activity::comes(cx, agent, info);
        open(cx, child_old_high, agent, WireMode::JsonRpc2, PermissionPolicy::default()).unwrap();
    });
    // Feed message into older (higher ChildKey) run and close it.
    rig.desk.holder(|_| {
        let line = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "older run" } } }
        }))
        .unwrap();
        let mut raw = line;
        raw.push(b'\n');
        vec![holder::frame(&deckhand_holder_wire::message::ToCore::Output { key: child_old_high, piece: deckhand_holder_wire::message::Piece { offset: 0, bytes: &raw } })]
    });
    rig.desk.does(|cx| close(cx, child_old_high));

    // Open newer run with a LOWER ChildKey, feed message, and close it too!
    rig.desk.does(|cx| {
        open(cx, child_new_low, agent, WireMode::JsonRpc2, PermissionPolicy::default()).unwrap();
    });
    rig.desk.holder(|_| {
        let line = serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "newer run" } } }
        }))
        .unwrap();
        let mut raw = line;
        raw.push(b'\n');
        vec![holder::frame(&deckhand_holder_wire::message::ToCore::Output { key: child_new_low, piece: deckhand_holder_wire::message::Piece { offset: 0, bytes: &raw } })]
    });
    rig.desk.does(|cx| close(cx, child_new_low));

    // Both runs ended: channel_of_agent and ViewName::Chat MUST choose the NEWER run (not higher random ChildKey), even across core crash/restart!
    assert_eq!(channel_of_agent(rig.desk.model(), agent).unwrap().child, child_new_low);
    rig.desk.hears(&mut window);
    let chat_json = serde_json::to_string(&window.views.views().chat.as_ref().unwrap().0[&agent]).unwrap();
    assert!(chat_json.contains("newer run"), "chat must not revert to older run with higher ChildKey: {chat_json}");
    assert!(!chat_json.contains("older run"), "chat must not revert to older run: {chat_json}");

    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    assert_eq!(channel_of_agent(rig.desk.model(), agent).unwrap().child, child_new_low);
}

#[test]
pub(crate) fn restart_reconciles_holder_accepted_approval_before_pulling_back_positive_frames() {
    let mut rig = AcpRig::new();
    {
        let world = rig.desk.there.0.borrow();
        world.files.put("/work/a.txt", "safe a");
        world.files.put("/work/b.txt", "safe b");
    }

    let opts = json!([
        { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
        { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
    ]);

    // Case 1: Holder accepts the approval frame, then core crashes BEFORE consuming its StdioRecord ack,
    // while a subsequent frame sits behind it in the persisted outbox.
    // On restart + reattach, the already-accepted approval MUST NOT be resent AND the subsequent frame's
    // byte offset MUST NOT be shifted!
    let (_, c_acc) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::Ask, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(c_acc, "s_acc");
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_acc, "reconcile accepted", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_acc);

    rig.push_stdout_json(
        c_acc,
        &json!({
            "jsonrpc": "2.0",
            "id": 501,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_acc",
                "toolCall": { "toolCallId": "tc_acc", "kind": "read", "locations": [{ "path": "/work/a.txt" }] },
                "options": opts
            }
        }),
    );
    let ask_acc = rig.only_ask(c_acc);
    rig.desk.tries(|cx| approve_permission(cx, ask_acc)).unwrap();
    rig.drain_path_checks();
    assert_eq!(channel(rig.desk.model(), c_acc).unwrap().outbox.len(), 1, "approval frame is queued in outbox");

    // Holder reads and accepts ONLY the approval frame (without delivering its StdioRecord ack back to core!).
    {
        let mut world = rig.desk.there.0.borrow_mut();
        let _dropped_ack = world.holder.reads_all();
        let _dropped_ack2 = world.holder.reads_input(c_acc, 1024 * 1024);
    }
    // Enqueue a subsequent frame behind the approval in core's persisted outbox before crashing.
    let _after_id = rig.desk.tries(|cx| send_custom_request(cx, c_acc, "after_accepted_approval", json!({ "n": 2 }))).unwrap();
    assert_eq!(channel(rig.desk.model(), c_acc).unwrap().outbox.len(), 2, "both approval and subsequent frame persist in outbox");

    // Crash core before it sees the holder's ack, then restart and reattach!
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());

    let sent_acc = rig.take_stdin(c_acc);
    let approvals_501: Vec<&Value> = sent_acc.iter().filter(|m| m["id"] == 501 && m["result"]["outcome"]["optionId"] == "allow-once").collect();
    assert_eq!(approvals_501.len(), 1, "already-accepted approval MUST NOT be resent after restart: {sent_acc:?}");
    assert!(sent_acc.iter().any(|m| m["method"] == "after_accepted_approval"), "subsequent frame must reconcile cleanly without shifted offsets: {sent_acc:?}");
    let ch_acc = channel(rig.desk.model(), c_acc).unwrap();
    assert!(ch_acc.is_open());
    assert!(ch_acc.server_requests.is_empty());
    assert!(ch_acc.decisions.iter().any(|d| d.request_id == RpcId::Int(501) && d.verdict == DecisionVerdict::ApprovedOnce));

    // Case 2: Holder did NOT accept the approval before core crashed.
    // On restart + reattach, core reconciles accepted offset, pulls back the unaccepted approval,
    // re-verifies on disk, and sends both frames cleanly!
    let mut rig2 = AcpRig::new();
    rig2.desk.there.0.borrow().files.put("/work/b.txt", "safe b");
    let (_, c_unacc) = rig2.spawn(2, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::Ask, work_dir: Some("/work".into()), ..Default::default() });
    rig2.handshake(c_unacc, "s_unacc");
    let _ = rig2.desk.tries(|cx| send_prompt(cx, c_unacc, "reconcile unaccepted", SendGuard::default())).unwrap();
    let _ = rig2.take_stdin(c_unacc);

    rig2.push_stdout_json(
        c_unacc,
        &json!({
            "jsonrpc": "2.0",
            "id": 502,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_unacc",
                "toolCall": { "toolCallId": "tc_unacc", "kind": "read", "locations": [{ "path": "/work/b.txt" }] },
                "options": opts
            }
        }),
    );
    let ask_unacc = rig2.only_ask(c_unacc);
    rig2.desk.tries(|cx| approve_permission(cx, ask_unacc)).unwrap();
    rig2.drain_path_checks();
    let _after2_id = rig2.desk.tries(|cx| send_custom_request(cx, c_unacc, "after_unaccepted_approval", json!({ "n": 3 }))).unwrap();

    // Crash core WITHOUT holder ever reading the offered frames (holder accepted offset stays before FrameA!).
    rig2.desk.restart(Ends::Killed);
    rig2.desk.attaches();
    rig2.desk.holder(|h| h.reads_all());
    assert!(rig2.desk.is_at_work("CheckPermissionPaths"), "unaccepted approval after reattach must re-verify on disk before resending");

    let sent_unacc = rig2.take_stdin(c_unacc);
    assert_eq!(sent_unacc.iter().filter(|m| m["id"] == 502 && m["result"]["outcome"]["optionId"] == "allow-once").count(), 1, "unaccepted approval must resend cleanly once: {sent_unacc:?}");
    assert!(sent_unacc.iter().any(|m| m["method"] == "after_unaccepted_approval"), "subsequent frame must still arrive cleanly: {sent_unacc:?}");
    assert!(channel(rig2.desk.model(), c_unacc).unwrap().is_open());
}

#[test]
pub(crate) fn legacy_evidence_without_open_request_resolves_id_only_permission_in_bounded_steps() {
    let mut rig = AcpRig::new();
    {
        let world = rig.desk.there.0.borrow();
        world.files.put("/work/legacy_only.txt", "safe content");
    }
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(child, "sess_legacy_ev");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "legacy ev", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // Persist legacy path-bearing ToolEvidence (`action_rev == 0`) with NO outstanding server request yet.
    let legacy_ev: ToolEvidence = serde_json::from_value(json!({
        "session_id": "sess_legacy_ev",
        "tool_call_id": "tc_legacy_ev",
        "title": "Read legacy",
        "kind": "read",
        "paths": ["/work/legacy_only.txt"],
        "paths_complete": true,
        "has_diff": false,
        "seq": 1
    }))
    .expect("legacy ToolEvidence deserializes");
    assert_eq!(legacy_ev.action_rev, 0);

    rig.desk.does(|cx| {
        let mut ch = channel(cx.model, child).unwrap().clone();
        ch.tool_calls.insert(("sess_legacy_ev".into(), "tc_legacy_ev".into()), legacy_ev);
        cx.model[Acp].channels.insert(child, ch);
    });

    // Restart core BEFORE the permission request arrives.
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());

    // Now send an ID-only permission request referencing the legacy evidence (no auto-drain so we bound steps!).
    let mut line = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 78,
        "method": "session/request_permission",
        "params": {
            "sessionId": "sess_legacy_ev",
            "toolCall": { "toolCallId": "tc_legacy_ev" },
            "options": [
                { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
            ]
        }
    }))
    .unwrap();
    line.push(b'\n');
    rig.desk.holder(|h| {
        h.prints(child, &line);
        let mut frames = h.reads_all();
        frames.extend(h.sends(child));
        frames
    });

    let mut steps = 0;
    while rig.desk.is_at_work("CheckPermissionPaths") {
        steps += 1;
        assert!(steps <= 4, "legacy action_rev == 0 evidence entered endless disk-check loop!");
        rig.desk.works("CheckPermissionPaths");
    }
    assert!(steps >= 1, "expected at least one disk check");

    let sent = rig.take_stdin(child);
    assert!(sent.iter().any(|m| m["id"] == 78 && m["result"]["outcome"]["optionId"] == "allow-once"), "id-only permission for legacy evidence must resolve cleanly: {sent:?}");
    assert!(channel(rig.desk.model(), child).unwrap().server_requests.is_empty());
}

#[test]
pub(crate) fn restart_after_secret_introducer_colon_suppresses_space_separated_value() {
    let mut rig = AcpRig::new();
    let (agent, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_colon");
    let pid = rig.desk.tries(|cx| send_prompt(cx, child, "show token", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    let mut browser = rig.desk.browser();
    rig.desk.says(&browser, &ClientMessage::ViewSubscribe(ViewSubscribe { views: vec![Selector::Chat(AgentChat { agent })] }));
    rig.desk.hears(&mut browser);

    // Stream ends immediately after secret introducer `token:`!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_colon", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Header token:" } } }
        }),
    );

    // Core crashes and restarts right after `token:`.
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());

    // Continuation begins with the normal separating space before the secret value!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_colon", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": " secret123\nnext" } } }
        }),
    );

    // Check BOTH chat AND turn-result accumulation BEFORE turn end.
    let ch = channel(rig.desk.model(), child).unwrap();
    let chat_json = serde_json::to_string(&ch.chat).unwrap();
    let turn_text = &ch.turn.as_ref().unwrap().last_agent_text;
    assert!(!chat_json.contains("secret123"), "chat must suppress space-separated secret after restart: {chat_json}");
    assert!(chat_json.contains("next"), "non-secret text after value must appear in chat: {chat_json}");
    assert!(!turn_text.contains("secret123"), "turn result must suppress space-separated secret after restart: {turn_text}");
    assert!(turn_text.contains("next"), "non-secret text after value must appear in turn result: {turn_text}");

    // Also verify multi-chunk separating horizontal whitespace (`password:` -> crash -> `  \t` -> `pw456\ndone`).
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_colon", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": " password:" } } }
        }),
    );
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());

    for chunk in ["  \t", "pw456\ndone"] {
        rig.push_stdout_json(
            child,
            &json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": { "sessionId": "s_colon", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": chunk } } }
            }),
        );
    }
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": pid, "result": { "stopReason": "end_turn" } }));

    let kept = serde_json::to_string(channel(rig.desk.model(), child).unwrap()).unwrap();
    assert!(!kept.contains("secret123"), "persisted channel must never contain secret123: {kept}");
    assert!(!kept.contains("pw456"), "persisted channel must never contain pw456: {kept}");
    assert!(kept.contains("next") && kept.contains("done"), "non-secret text must survive: {kept}");
}

#[test]
pub(crate) fn restart_after_authorization_header_suppresses_bearer_value_to_eol() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_auth");
    let pid = rig.desk.tries(|cx| send_prompt(cx, child, "show auth", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // Case 1: Single post-restart chunk continuing a bearer header value across a crash.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "Authorization:" } } }
        }),
    );
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": concat!(" Bear", "er demoValue123456789\nnext1") } } }
        }),
    );

    // Case 2: Chunk-split post-restart ` Bearer` then ` demoValue987654321\nnext2`.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "\nAuthorization:" } } }
        }),
    );
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());
    for chunk in [" Bearer", " demoValue987654321\nnext2"] {
        rig.push_stdout_json(
            child,
            &json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": chunk } } }
            }),
        );
    }

    // Case 3: Partial scheme before crash followed by remainder of bearer value.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": concat!("\nAuthoriz", "ation: Bea") } } }
        }),
    );
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "rer demoValue555555555\nnext3" } } }
        }),
    );
    // Case 4: CR-delimited continuation across a crash boundary.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "\nAuthorization:" } } }
        }),
    );
    rig.desk.restart(Ends::Killed);
    rig.desk.attaches();
    rig.desk.holder(|h| h.reads_all());
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_auth", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": concat!(" Bear", "er demoValue111222333\rnext4") } } }
        }),
    );
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": pid, "result": { "stopReason": "end_turn" } }));

    let ch = channel(rig.desk.model(), child).unwrap();
    let kept = serde_json::to_string(ch).unwrap();
    for secret in ["demoValue123456789", "demoValue987654321", "demoValue555555555", "demoValue111222333"] {
        assert!(!kept.contains(secret), "multi-token auth secret {secret} leaked after restart: {kept}");
    }
    for ok in ["next1", "next2", "next3", "next4"] {
        assert!(kept.contains(ok), "post-newline non-secret text {ok} must survive: {kept}");
    }
}

#[test]
pub(crate) fn blocked_sibling_reply_does_not_clear_another_requests_verified_dispatch() {
    let mut rig = AcpRig::new();
    {
        let world = rig.desk.there.0.borrow();
        world.files.put("/work/a.txt", "safe a");
        world.files.put("/work/b.txt", "safe b");
    }
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(child, "s_cap");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "two approvals", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // Queue a large custom request to leave only ~2 KiB free in the 4 MiB outbox.
    let pad = "p".repeat(ACP_OUTBOX_BYTES_MAX - 2048);
    let _ = rig.desk.tries(|cx| send_custom_request(cx, child, "pad", json!({ "p": pad }))).unwrap();

    // Request 1 (sorted before Request 2) has a 4 KiB optionId that does NOT fit remaining outbox room;
    // Request 2 has a small optionId that DOES fit. Inject both before draining `CheckPermissionPaths`
    // so we observe the exact disk-check count and prove req 2 never enters a re-check loop.
    let big_opt = format!("allow-{}", "a".repeat(4096));
    let mut both_lines = serde_json::to_vec(&json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "session/request_permission",
        "params": {
            "sessionId": "s_cap",
            "toolCall": { "toolCallId": "tc_1", "kind": "read", "locations": [{ "path": "/work/a.txt" }] },
            "options": [
                { "optionId": big_opt, "name": "Allow once", "kind": "allow_once" },
                { "optionId": "reject-1", "name": "Reject", "kind": "reject_once" }
            ]
        }
    }))
    .unwrap();
    both_lines.push(b'\n');
    both_lines.extend_from_slice(
        &serde_json::to_vec(&json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_cap",
                "toolCall": { "toolCallId": "tc_2", "kind": "read", "locations": [{ "path": "/work/b.txt" }] },
                "options": [
                    { "optionId": "allow-2", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-2", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }))
        .unwrap(),
    );
    both_lines.push(b'\n');
    rig.desk.holder(|h| {
        h.prints(child, &both_lines);
        let mut frames = h.reads_all();
        frames.extend(h.sends(child));
        frames
    });

    // Exactly two disk checks run (one per request): req 1 stays in ReplyDue because it doesn't fit,
    // while req 2 keeps its verified clearance and transitions directly into AwaitingAcceptance without looping!
    let mut steps = 0usize;
    while rig.desk.is_at_work("CheckPermissionPaths") {
        steps += 1;
        assert!(steps <= 2, "req 2 must not re-enter a disk-check loop because req 1 did not fit outbox");
        rig.desk.works("CheckPermissionPaths");
    }
    assert_eq!(steps, 2, "each request should verify once");

    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(matches!(ch.server_requests.get(&RpcId::Int(1)).map(|r| &r.phase), Some(ServerRequestPhase::ReplyDue { .. })), "oversized sibling req 1 stays durably in ReplyDue");
    assert!(
        matches!(ch.server_requests.get(&RpcId::Int(2)).map(|r| &r.phase), Some(ServerRequestPhase::AwaitingAcceptance { .. })),
        "fitting sibling req 2 must advance to AwaitingAcceptance without losing verified_dispatch"
    );

    // Once holder drains the padding frame, req 1 re-verifies on disk and dispatches cleanly too.
    let mut sent = rig.take_stdin(child);
    rig.drain_path_checks();
    sent.extend(rig.take_stdin(child));
    assert!(sent.iter().any(|m| m["id"] == 2 && m["result"]["outcome"]["optionId"] == "allow-2"), "req 2 approval must be delivered");
    assert!(sent.iter().any(|m| m["id"] == 1 && m["result"]["outcome"]["optionId"] == big_opt), "req 1 approval must deliver once room frees");
    assert!(channel(rig.desk.model(), child).unwrap().server_requests.is_empty());
}

#[test]
pub(crate) fn oversized_rpc_id_reply_closes_channel_instead_of_hanging_peer() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::Ask, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(child, "s_huge_id");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "huge id", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // Valid incoming request (< 16 MiB line limit) whose string RPC ID alone exceeds the 4 MiB outbox cap,
    // so even a minimal cancellation response cannot fit in the outbox.
    let huge_id = "z".repeat(ACP_OUTBOX_BYTES_MAX + 128);
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": huge_id,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_huge_id",
                "toolCall": { "toolCallId": "tc_huge", "kind": "read", "locations": [{ "path": "/work/a.txt" }] },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );

    let ask = rig.only_ask(child);
    rig.desk.tries(|cx| decline_permission(cx, ask)).unwrap();

    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(
        matches!(ch.state, ChannelState::Ended { error: Some(ChannelError::WriteQueueFull { limit }) } if limit == ACP_OUTBOX_BYTES_MAX),
        "unsendable oversized cancel reply must fail channel closed with WriteQueueFull instead of hanging peer: {:?}",
        ch.state
    );
    assert!(ch.server_requests.is_empty());
    assert!(ch.decisions.iter().any(|d| d.request_id == RpcId::Str(huge_id.clone()) && d.verdict == DecisionVerdict::Cancelled));
    assert!(launch::is_ending(rig.desk.model(), child), "child process must be ended on unsendable oversized cancel");
}

#[derive(Debug, Clone)]
enum StepOp {
    ToolUpdate { tc: u8, path_id: u8 },
    AskPermission { srv_id: u8, tc: u8 },
    ApproveFirst,
    DeclineFirst,
    CrashCore,
}

fn step_op_strategy() -> impl Strategy<Value = StepOp> {
    prop_oneof![
        (0u8..3, 0u8..4).prop_map(|(tc, path_id)| StepOp::ToolUpdate { tc, path_id }),
        (1u8..6, 0u8..3).prop_map(|(srv_id, tc)| StepOp::AskPermission { srv_id, tc }),
        Just(StepOp::ApproveFirst),
        Just(StepOp::DeclineFirst),
        Just(StepOp::CrashCore),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, .. ProptestConfig::default() })]

    #[test]
    fn stateful_interleaved_requests_and_crashes_preserve_invariants(ops in prop::collection::vec(step_op_strategy(), 1..18)) {
        let mut rig = AcpRig::new();
        let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
        rig.handshake(child, "s_state");
        let prompt_id = rig.desk.tries(|cx| send_prompt(cx, child, "pbt turn", SendGuard::default())).unwrap();
        let _ = rig.take_stdin(child);

        let mut expected_paths: std::collections::BTreeMap<u8, std::collections::BTreeSet<String>> = std::collections::BTreeMap::new();
        let mut ever_refused = false;

        for op in ops {
            match op {
                StepOp::ToolUpdate { tc, path_id } => {
                    let path = format!("/work/file_{path_id}.rs");
                    expected_paths.entry(tc).or_default().insert(path.clone());
                    rig.push_stdout_json(
                        child,
                        &json!({
                            "jsonrpc": "2.0",
                            "method": "session/update",
                            "params": {
                                "sessionId": "s_state",
                                "update": {
                                    "sessionUpdate": "tool_call_update",
                                    "toolCallId": format!("tc_{tc}"),
                                    "kind": "edit",
                                    "locations": [{ "path": path }]
                                }
                            }
                        }),
                    );
                }
                StepOp::AskPermission { srv_id, tc } => {
                    let rid = RpcId::Int(i64::from(srv_id));
                    if channel(rig.desk.model(), child).unwrap().server_requests.contains_key(&rid) {
                        continue;
                    }
                    rig.push_stdout_json(
                        child,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": srv_id,
                            "method": "session/request_permission",
                            "params": {
                                "sessionId": "s_state",
                                "toolCall": { "toolCallId": format!("tc_{tc}") },
                                "options": [
                                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                                ]
                            }
                        }),
                    );
                }
                StepOp::ApproveFirst => {
                    if let Some(ask) = channel(rig.desk.model(), child).unwrap().server_requests.values().filter_map(PendingServerRequest::ask).next() {
                        let _ = rig.desk.tries(|cx| approve_permission(cx, ask));
                        let _ = rig.take_stdin(child);
                    }
                }
                StepOp::DeclineFirst => {
                    if let Some(ask) = channel(rig.desk.model(), child).unwrap().server_requests.values().filter_map(PendingServerRequest::ask).next() {
                        rig.desk.tries(|cx| decline_permission(cx, ask)).unwrap();
                        ever_refused = true;
                        let _ = rig.take_stdin(child);
                    }
                }
                StepOp::CrashCore => {
                    rig.desk.restart(Ends::Killed);
                    rig.desk.attaches();
                    rig.desk.holder(|h| h.reads_all());
                }
            }

            let ch = channel(rig.desk.model(), child).unwrap();
            prop_assert!(ch.is_open());
            prop_assert!(ch.client_requests.contains_key(&prompt_id), "client prompt id must never be confused with server ids");
            if ever_refused {
                prop_assert!(!can_auto_continue(rig.desk.model(), child), "user refusal must persist across approvals and crashes");
            }
            for (tc, paths) in &expected_paths {
                let ev = ch.tool_calls.get(&("s_state".into(), format!("tc_{tc}"))).unwrap();
                for p in paths {
                    prop_assert!(ev.paths.contains(p), "accumulated path {p} must survive updates and crashes");
                }
            }
        }
    }
}
