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
    limits::{ACP_CANCEL_GRACE, ACP_CHAT_ITEMS_MAX},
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
    let PendingServerRequest::Permission { ask, binding, .. } = ch.server_requests.get(&RpcId::Int(42)).unwrap() else { panic!("expected open permission") };
    assert!(binding.displayed_action.contains("cargo test --lib"), "recovered command: {}", binding.displayed_action);
    assert!(binding.displayed_action.contains("/work/Cargo.toml"), "recovered path: {}", binding.displayed_action);
    let ask = *ask;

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
    let (acp_agent, acp_child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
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
    rig.desk.asks(&mut int_link, AgentReport { facts: vec![Fact::Now(NowFact { turn: true, running: vec![], dialogs: vec![] })], conversation: None, began: None, takes_news: None });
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

    // 3. Plain agent without ACP channel or Interrupt integration -> `Unsupported`!
    let plain_agent = AgentId::here(11);
    rig.desk.may(11, Level::Free, None);
    rig.desk.does(|cx| {
        activity::comes(cx, plain_agent, activity::testing::new(11));
    });
    rig.desk.asks(&mut window, AgentInterrupt { agent: AgentRef::Agent(plain_agent) });
    assert_eq!(rig.desk.answer(&mut window), Heard::Refused(ErrorCode::Unsupported));

    // 4. Authority follows `AgentSend`'s row: a muted target refuses another agent with Muted.
    rig.desk.does(|cx| activity::mute(cx, acp_agent, true));
    let mut other_agent = rig.desk.agent(11, Level::Free);
    rig.desk.asks(&mut other_agent, AgentInterrupt { agent: AgentRef::Agent(acp_agent) });
    assert_eq!(rig.desk.answer(&mut other_agent), Heard::Refused(ErrorCode::Muted));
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
                    if let Some(ask) = channel(rig.desk.model(), child).unwrap().server_requests.values().next().map(PendingServerRequest::ask) {
                        let _ = rig.desk.tries(|cx| approve_permission(cx, ask));
                        let _ = rig.take_stdin(child);
                    }
                }
                StepOp::DeclineFirst => {
                    if let Some(ask) = channel(rig.desk.model(), child).unwrap().server_requests.values().next().map(PendingServerRequest::ask) {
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
