//! Proofs for bidirectional directional request ids, accumulated tool-call evidence, unknown action safety,
//! `allow_once`-only enforcement, approval binding recheck, refusal persistence, questions, elicitations, and send guards.

use std::collections::BTreeMap;

use deckhand_protocol::{command::desk::AskAnswer, error::ErrorCode, text::Text, view::ViewName};
use serde_json::{Value, json};

use super::*;
use crate::limits::{ACP_PENDING_REQUESTS_MAX, ACP_TOOL_CALLS_MAX, ACP_TOOL_PATHS_MAX};

#[test]
pub(crate) fn bidirectional_requests_out_of_order_and_pending_limit() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_bi");

    // Start a prompt -> client request id 3 (after initialize=1, session/new=2).
    let prompt_id = rig.desk.tries(|cx| send_prompt(cx, child, "do two tools", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // Server sends TWO permission requests using server ids that COLLIDE with client's id `prompt_id` and `1`!
    for (srv_id, tc_id, cmd) in [(prompt_id as i64, "tc_a", "echo one"), (1i64, "tc_b", "echo two")] {
        rig.push_stdout_json(
            child,
            &json!({
                "jsonrpc": "2.0",
                "id": srv_id,
                "method": "session/request_permission",
                "params": {
                    "sessionId": "s_bi",
                    "toolCall": { "toolCallId": tc_id, "kind": "execute", "rawInput": { "command": cmd } },
                    "options": [
                        { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                        { "optionId": "allow-always", "name": "Allow always", "kind": "allow_always" },
                        { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                    ]
                }
            }),
        );
    }

    // Streaming updates STILL arrive cleanly while both dialogs wait!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_bi", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "waiting for user" } } }
        }),
    );

    let ch = channel(rig.desk.model(), child).unwrap();
    assert_eq!(ch.client_requests.len(), 1, "client prompt request still open");
    assert_eq!(ch.server_requests.len(), 2, "both server requests open alongside client request");
    let ask_first = ch.server_requests.get(&RpcId::Int(prompt_id as i64)).unwrap().ask().unwrap();
    let ask_second = ch.server_requests.get(&RpcId::Int(1)).unwrap().ask().unwrap();

    // Answer OUT OF ORDER: second (id 1) BEFORE first (id prompt_id)!
    rig.desk.tries(|cx| approve_permission(cx, ask_second)).unwrap();
    let sent_second = rig.take_stdin(child);
    assert_eq!(sent_second.len(), 1);
    assert_eq!(sent_second[0]["id"], 1);
    assert_eq!(sent_second[0]["result"]["outcome"]["optionId"], "allow-once");

    // Client prompt request id `prompt_id` MUST STILL be open (never mixed with server id `prompt_id`!).
    assert!(channel(rig.desk.model(), child).unwrap().client_requests.contains_key(&prompt_id));

    rig.desk.tries(|cx| approve_permission(cx, ask_first)).unwrap();
    let sent_first = rig.take_stdin(child);
    assert_eq!(sent_first.len(), 1);
    assert_eq!(sent_first[0]["id"], prompt_id);
    assert_eq!(sent_first[0]["result"]["outcome"]["optionId"], "allow-once");

    // Now finish the client prompt using the SAME integer id `prompt_id`.
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": prompt_id, "result": { "stopReason": "end_turn" } }));
    assert!(channel(rig.desk.model(), child).unwrap().turn.is_none());

    // Now prove ACP_PENDING_REQUESTS_MAX is enforced on server requests.
    let (_, c_lim) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(c_lim, "s_lim");
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_lim, "many perms", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_lim);
    for i in 0..ACP_PENDING_REQUESTS_MAX {
        rig.push_stdout_json(
            c_lim,
            &json!({
                "jsonrpc": "2.0",
                "id": format!("req_{i}"),
                "method": "session/request_permission",
                "params": {
                    "sessionId": "s_lim",
                    "toolCall": { "toolCallId": format!("tc_{i}"), "kind": "execute", "rawInput": { "command": "ls" } },
                    "options": [{ "optionId": "a", "name": "Allow", "kind": "allow_once" }]
                }
            }),
        );
    }
    assert!(channel(rig.desk.model(), c_lim).unwrap().is_open());
    // One more over the limit ends ONLY c_lim with TooManyServerRequests.
    rig.push_stdout_json(
        c_lim,
        &json!({
            "jsonrpc": "2.0",
            "id": "req_overflow",
            "method": "session/request_permission",
            "params": { "sessionId": "s_lim", "toolCall": { "toolCallId": "tc_over", "kind": "execute", "rawInput": { "command": "ls" } }, "options": [] }
        }),
    );
    assert_eq!(channel(rig.desk.model(), c_lim).unwrap().error(), Some(&ChannelError::TooManyServerRequests { limit: ACP_PENDING_REQUESTS_MAX }));
    assert!(channel(rig.desk.model(), child).unwrap().is_open());
}

#[test]
pub(crate) fn accumulated_evidence_adds_paths_and_enforces_tool_limits() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(child, "s_ev");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "edit files", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Earlier tool_call names path A (`/work/a.rs`) + kind `edit`.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_ev",
                "update": {
                    "sessionUpdate": "tool_call",
                    "toolCallId": "tc_merge",
                    "kind": "edit",
                    "locations": [{ "path": "/work/a.rs" }]
                }
            }
        }),
    );

    // 2. Permission request names ONLY path B (`/outside/b.rs`) and omits `kind`:
    //    Must ADD path B (keeping path A), keep kind `edit`, and because path B is outside `/work`, AllowKnown must ASK (not auto-allow)!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 10,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_ev",
                "toolCall": { "toolCallId": "tc_merge", "locations": [{ "path": "/outside/b.rs" }] },
                "options": [{ "optionId": "a1", "name": "Allow once", "kind": "allow_once" }]
            }
        }),
    );
    let ch = channel(rig.desk.model(), child).unwrap();
    let ev = ch.tool_calls.get(&("s_ev".into(), "tc_merge".into())).unwrap();
    assert_eq!(ev.kind.as_deref(), Some("edit"));
    assert_eq!(ev.paths, vec!["/work/a.rs", "/outside/b.rs"], "request paths ADDED, never substituted");
    assert_eq!(ch.server_requests.len(), 1, "outside work_dir must ask user");

    // 3. Path limit ACP_TOOL_PATHS_MAX: overflow marks paths_complete = false -> hard-refused immediately (never auto-allowed or bypassable)!
    let many_locs: Vec<Value> = (0..(ACP_TOOL_PATHS_MAX + 5)).map(|i| json!({ "path": format!("/work/f{i}.rs") })).collect();
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 11,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_ev",
                "toolCall": { "toolCallId": "tc_many_paths", "kind": "edit", "locations": many_locs },
                "options": [
                    { "optionId": "a1", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "r1", "name": "Reject once", "kind": "reject_once" }
                ]
            }
        }),
    );
    let ch = channel(rig.desk.model(), child).unwrap();
    let ev_many = ch.tool_calls.get(&("s_ev".into(), "tc_many_paths".into())).unwrap();
    assert_eq!(ev_many.paths.len(), ACP_TOOL_PATHS_MAX);
    assert!(!ev_many.paths_complete, "overflow marks paths incomplete");
    assert!(!ev_many.is_known(), "incomplete paths are unknown");
    assert!(!ch.server_requests.contains_key(&RpcId::Int(11)), "incomplete evidence past ACP_TOOL_PATHS_MAX must be hard-refused immediately");
    let sent_over = rig.take_stdin(child);
    assert_eq!(sent_over.len(), 1);
    assert_eq!(sent_over[0]["id"], 11);
    assert_eq!(sent_over[0]["result"]["outcome"]["optionId"], "r1");

    // 4. Tool call eviction cap ACP_TOOL_CALLS_MAX (while protecting open server_requests' tool calls!).
    let mut batch = Vec::new();
    for i in 0..(ACP_TOOL_CALLS_MAX + 15) {
        let msg = json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_ev",
                "update": { "sessionUpdate": "tool_call", "toolCallId": format!("tc_evict_{i}"), "kind": "read", "locations": [{ "path": "/work/x.rs" }] }
            }
        });
        batch.extend_from_slice(&serde_json::to_vec(&msg).unwrap());
        batch.push(b'\n');
    }
    rig.push_stdout_raw(child, &batch);
    let ch = channel(rig.desk.model(), child).unwrap();
    assert_eq!(ch.tool_calls.len(), ACP_TOOL_CALLS_MAX);
    assert!(ch.tool_calls.contains_key(&("s_ev".into(), "tc_merge".into())), "pending permission evidence must never be evicted");
}

#[test]
fn unknown_action_never_auto_allows_interaction_with_action_shape_is_action_and_only_allow_once() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: None, blocked_commands: vec!["rm -rf".into()] });
    rig.handshake(child, "s_rules");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "test rules", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Unknown action (id-only permission with no prior tool_call) -> NEVER auto-allowed, question says "not known"!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 20,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rules",
                "toolCall": { "toolCallId": "tc_mystery" },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    let ch = channel(rig.desk.model(), child).unwrap();
    let PendingServerRequest::Permission { binding, .. } = ch.server_requests.get(&RpcId::Int(20)).unwrap() else { panic!("must ask user") };
    assert!(binding.displayed_action.contains("not known"), "{}", binding.displayed_action);

    // 2. `interaction_` id WITH action shape (command) is STILL judged as an action (NOT a harmless question)!
    //    When it only offers `allow_always`, it is rejected/cancelled IMMEDIATELY without opening any dialog!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 21,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rules",
                "toolCall": { "toolCallId": "interaction_sneaky", "rawInput": { "command": "rm -rf /tmp/x" } },
                "options": [{ "optionId": "allow-always-only", "name": "Allow always", "kind": "allow_always" }]
            }
        }),
    );
    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(!ch.server_requests.contains_key(&RpcId::Int(21)), "allow_always-only request must be cancelled immediately");
    let sent_21 = rig.take_stdin(child);
    assert_eq!(sent_21.len(), 1);
    assert_eq!(sent_21[0]["id"], 21);
    assert_eq!(sent_21[0]["result"]["outcome"]["outcome"], "cancelled", "never select allow_always");

    // 2b. ID-only permission is judged by its prior tool_call_update: blocked command (`rm -rf build`) is denied, safe command (`ls`) is allowed once!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_rules",
                "update": { "sessionUpdate": "tool_call_update", "toolCallId": "tc_blocked_cmd", "kind": "execute", "rawInput": { "command": "rm -rf build" } }
            }
        }),
    );
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 210,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rules",
                "toolCall": { "toolCallId": "tc_blocked_cmd" },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_rules",
                "update": { "sessionUpdate": "tool_call_update", "toolCallId": "tc_safe_cmd", "kind": "execute", "rawInput": { "command": "ls" } }
            }
        }),
    );
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 211,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rules",
                "toolCall": { "toolCallId": "tc_safe_cmd" },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    let sent_id_only = rig.take_stdin(child);
    assert_eq!(sent_id_only.len(), 2);
    assert_eq!(sent_id_only[0]["id"], 210);
    assert_eq!(sent_id_only[0]["result"]["outcome"]["optionId"], "reject-once", "id-only blocked command must be denied by guardrail");
    assert_eq!(sent_id_only[1]["id"], 211);
    assert_eq!(sent_id_only[1]["result"]["outcome"]["optionId"], "allow-once", "id-only safe command must be allowed once");

    // 3. `switch_mode` and credential files (`.env`, `.ssh/id_rsa`) are ALWAYS auto-refused even in AllowKnown mode!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 22,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rules",
                "toolCall": { "toolCallId": "tc_mode", "kind": "switch_mode" },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 23,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rules",
                "toolCall": { "toolCallId": "tc_cred", "kind": "read", "locations": [{ "path": "/home/ada/.ssh/id_rsa" }] },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    let sent = rig.take_stdin(child);
    assert_eq!(sent.len(), 2);
    assert_eq!(sent[0]["id"], 22);
    assert_eq!(sent[0]["result"]["outcome"]["optionId"], "reject-once");
    assert_eq!(sent[1]["id"], 23);
    assert_eq!(sent[1]["result"]["outcome"]["optionId"], "reject-once");

    // 4. ReadOnly mode allows known non-secret `read` (via allow_once) and refuses `edit` inside an active turn.
    let (_, c_ro) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::ReadOnly, work_dir: None, ..Default::default() });
    rig.handshake(c_ro, "s_ro");
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_ro, "read only turn", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_ro);
    rig.push_stdout_json(
        c_ro,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_ro",
                "toolCall": { "toolCallId": "tc_read", "kind": "read", "locations": [{ "path": "/work/README.md" }] },
                "options": [{ "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" }, { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }]
            }
        }),
    );
    rig.push_stdout_json(
        c_ro,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_ro",
                "toolCall": { "toolCallId": "tc_edit", "kind": "edit", "locations": [{ "path": "/work/README.md" }] },
                "options": [{ "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" }, { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }]
            }
        }),
    );
    let sent_ro = rig.take_stdin(c_ro);
    assert_eq!(sent_ro[0]["result"]["outcome"]["optionId"], "allow-once");
    assert_eq!(sent_ro[1]["result"]["outcome"]["optionId"], "reject-once");
}

#[test]
fn binding_recheck_reasks_when_tool_changes_and_refusal_persists_across_sibling_approvals() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_bind");
    let prompt_id = rig.desk.tries(|cx| send_prompt(cx, child, "run tools", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Permission asks to run `ls`.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 1,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_bind",
                "toolCall": { "toolCallId": "tc_mut", "kind": "execute", "rawInput": { "command": "ls" } },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    let old_ask = rig.only_ask(child);

    // 2. Before user approves, a `tool_call_update` mutates the command to `rm -rf build`!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_bind",
                "update": { "sessionUpdate": "tool_call_update", "toolCallId": "tc_mut", "rawInput": { "command": "rm -rf build" } }
            }
        }),
    );
    let new_ask = rig.only_ask(child);
    assert_ne!(old_ask, new_ask, "changed action must mint a fresh AskId");
    // Approving stale `old_ask` MUST fail!
    assert_eq!(rig.desk.tries(|cx| approve_permission(cx, old_ask)).unwrap_err().code(), ErrorCode::AlreadyAnswered);
    // New ask displays the mutated command; user REFUSES it.
    let ch = channel(rig.desk.model(), child).unwrap();
    let PendingServerRequest::Permission { binding, .. } = ch.server_requests.get(&RpcId::Int(1)).unwrap() else { panic!() };
    assert!(binding.displayed_action.contains("rm -rf build"));
    rig.desk.tries(|cx| decline_permission(cx, new_ask)).unwrap();
    assert!(!can_auto_continue(rig.desk.model(), child), "user refusal blocks auto-continue");

    // 3. Sibling permission arrives and user APPROVES it: must NOT erase the earlier refusal or re-enable auto-continue!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 2,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_bind",
                "toolCall": { "toolCallId": "tc_sib", "kind": "read", "locations": [{ "path": "/work/ok.rs" }] },
                "options": [{ "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" }]
            }
        }),
    );
    let sib_ask = rig.only_ask(child);
    rig.desk.tries(|cx| approve_permission(cx, sib_ask)).unwrap();

    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(ch.decisions.iter().any(|d| d.verdict == DecisionVerdict::Refused && d.tool_call_id.as_deref() == Some("tc_mut")));
    assert!(ch.decisions.iter().any(|d| d.verdict == DecisionVerdict::ApprovedOnce && d.tool_call_id.as_deref() == Some("tc_sib")));
    assert!(!can_auto_continue(rig.desk.model(), child), "sibling approval must NEVER erase refusal");

    // Finish turn: refusal STILL blocks auto-continue after turn ends, until a fresh user prompt starts!
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": prompt_id, "result": { "stopReason": "end_turn" } }));
    assert!(!can_auto_continue(rig.desk.model(), child));
}

#[test]
fn questions_disambiguate_duplicate_labels_and_elicitations_distinguish_accept_decline_cancel() {
    let mut rig = AcpRig::new();
    let mut window = rig.desk.window();
    rig.desk.watch(&mut window, &[ViewName::Confirmations]);
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_qe");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "ask questions", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Question (`interaction_` without action shape) with duplicate option labels.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": "q1",
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_qe",
                "toolCall": { "toolCallId": "interaction_pick", "title": "Pick deployment" },
                "options": [
                    { "optionId": "opt_us", "name": "Deploy" },
                    { "optionId": "opt_eu", "name": "Deploy" }
                ]
            }
        }),
    );
    let ask_q = rig.only_ask(child);
    rig.desk.hears(&mut window);
    let conf = window.views.views().confirmations.as_ref().unwrap().0.get(&ask_q).expect("published in confirmations");
    let deckhand_protocol::view::Asked::Question(q_view) = &conf.asked else { panic!("expected Asked::Question") };
    assert_eq!(q_view.options[0].label.as_str(), "Deploy (1)");
    assert_eq!(q_view.options[1].label.as_str(), "Deploy (2)");

    // Answer via `ask.answer` choosing index 1 -> selects `opt_eu`!
    rig.desk.asks(&mut window, AskAnswer { ask: ask_q, chosen: Some(vec![1]), text: None });
    assert_eq!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done);
    let sent = rig.take_stdin(child);
    assert_eq!(sent[0]["id"], "q1");
    assert_eq!(sent[0]["result"]["outcome"]["optionId"], "opt_eu");

    // 2. Non-form elicitation -> immediate `decline` (NOT `cancel`).
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": "e_url",
            "method": "session/elicitation",
            "params": { "sessionId": "s_qe", "mode": "url", "message": "Open link" }
        }),
    );
    let sent = rig.take_stdin(child);
    assert_eq!(sent[0]["id"], "e_url");
    assert_eq!(sent[0]["result"]["action"], "decline");

    // 3. Valid form elicitation: invalid required number -> `decline`.
    let form_req = |id: &str| {
        json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": "session/elicitation",
            "params": {
                "sessionId": "s_qe",
                "mode": "form",
                "message": "Enter port",
                "requestedSchema": {
                    "type": "object",
                    "properties": { "port": { "type": "integer", "title": "Port" } },
                    "required": ["port"]
                }
            }
        })
    };
    rig.push_stdout_json(child, &form_req("e_bad_num"));
    let ask_bad = rig.only_ask(child);
    rig.desk.asks(&mut window, AskAnswer { ask: ask_bad, chosen: None, text: Some(Text::new("not-a-number").unwrap()) });
    assert_eq!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done);
    let sent = rig.take_stdin(child);
    assert_eq!(sent[0]["id"], "e_bad_num");
    assert_eq!(sent[0]["result"]["action"], "decline");

    // 4. User dismisses form elicitation -> `cancel`.
    rig.push_stdout_json(child, &form_req("e_cancel"));
    let ask_cancel = rig.only_ask(child);
    rig.desk.asks(&mut window, AskAnswer { ask: ask_cancel, chosen: None, text: None });
    assert_eq!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done);
    let sent = rig.take_stdin(child);
    assert_eq!(sent[0]["id"], "e_cancel");
    assert_eq!(sent[0]["result"]["action"], "cancel");

    // 5. Valid submission -> `accept` with typed integer content.
    rig.push_stdout_json(child, &form_req("e_ok"));
    let ask_ok = rig.only_ask(child);
    let mut content = BTreeMap::new();
    content.insert("port".into(), json!(8080));
    rig.desk.tries(|cx| answer_elicitation(cx, ask_ok, ElicitationAnswer::Accept { content })).unwrap();
    let sent = rig.take_stdin(child);
    assert_eq!(sent[0]["id"], "e_ok");
    assert_eq!(sent[0]["result"], json!({ "action": "accept", "content": { "port": 8080 } }));
}

#[test]
fn send_guard_tracks_updates_outside_turns_and_refuses_mode_or_model_mismatch() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_guard");

    // Outside any turn, server sends `current_mode_update` switching mode from `code` -> `plan`.
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_guard", "update": { "sessionUpdate": "current_mode_update", "currentModeId": "plan" } }
        }),
    );

    // SendGuard expecting old mode `code` refuses (Stale).
    let err = rig.desk.tries(|cx| send_prompt(cx, child, "hi", SendGuard { expected_mode: Some("code".into()), ..Default::default() })).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Stale);

    // SendGuard requesting unavailable / inactive model `model-b` refuses (Conflict) — NEVER silently substitutes `model-a`!
    let err = rig.desk.tries(|cx| send_prompt(cx, child, "hi", SendGuard { expected_model: Some("model-b".into()), ..Default::default() })).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Conflict);

    // Matching mode `plan` + active model `model-a` succeeds.
    let _ =
        rig.desk.tries(|cx| send_prompt(cx, child, "hi", SendGuard { expected_session: Some("s_guard".into()), expected_mode: Some("plan".into()), expected_model: Some("model-a".into()) })).unwrap();
    let sent = rig.take_stdin(child);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["method"], "session/prompt");
}

#[test]
pub(crate) fn same_chunk_permission_with_tool_change_or_turn_end_never_panics_activity() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_chunk");
    let pid1 = rig.desk.tries(|cx| send_prompt(cx, child, "turn 1", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Permission + mutating tool_call_update in the SAME stdout chunk!
    let mut chunk1 = Vec::new();
    for msg in [
        json!({
            "jsonrpc": "2.0",
            "id": 101,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_chunk",
                "toolCall": { "toolCallId": "tc_same", "kind": "execute", "rawInput": { "command": "ls" } },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
        json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_chunk",
                "update": { "sessionUpdate": "tool_call_update", "toolCallId": "tc_same", "rawInput": { "command": "rm -rf build" } }
            }
        }),
    ] {
        chunk1.extend_from_slice(&serde_json::to_vec(&msg).unwrap());
        chunk1.push(b'\n');
    }
    rig.push_stdout_raw(child, &chunk1);
    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(ch.is_open());
    let PendingServerRequest::Permission { binding, .. } = ch.server_requests.get(&RpcId::Int(101)).unwrap() else { panic!("expected updated permission") };
    assert!(binding.displayed_action.contains("rm -rf build"));

    // 2. New permission + turn completion in the SAME stdout chunk!
    let mut chunk2 = Vec::new();
    for msg in [
        json!({
            "jsonrpc": "2.0",
            "id": 102,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_chunk",
                "toolCall": { "toolCallId": "tc_end", "kind": "execute", "rawInput": { "command": "echo hi" } },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
        json!({ "jsonrpc": "2.0", "id": pid1, "result": { "stopReason": "end_turn" } }),
    ] {
        chunk2.extend_from_slice(&serde_json::to_vec(&msg).unwrap());
        chunk2.push(b'\n');
    }
    rig.push_stdout_raw(child, &chunk2);
    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(ch.is_open());
    assert!(ch.turn.is_none());
    assert!(ch.server_requests.is_empty());
}

#[test]
pub(crate) fn credential_refusal_catches_workspace_symlink_encoded_file_url_and_overflow_past_256() {
    let mut rig = AcpRig::new();
    {
        let world = rig.desk.there.0.borrow();
        world.files.put("/home/ada/.ssh/id_rsa", "PRIVATE KEY");
        world.files.put("/work/ok.rs", "fn main() {}");
        world.files.link("/work/innocent.txt", "/home/ada/.ssh/id_rsa");
    }

    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(child, "s_cred");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "inspect", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    let opts = json!([
        { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
        { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
    ]);

    // 1. Workspace symlink pointing to ~/.ssh/id_rsa MUST be hard-refused (not auto-allowed AND not askable!).
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 201,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_cred",
                "toolCall": { "toolCallId": "tc_sym", "kind": "read", "locations": [{ "path": "/work/innocent.txt" }] },
                "options": opts
            }
        }),
    );

    // 2. Percent-encoded file:// URL to ~/.ssh/id_rsa MUST be decoded and hard-refused!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 202,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_cred",
                "toolCall": { "toolCallId": "tc_pct", "kind": "read", "rawInput": { "Url": "file:///home/ada/.%73%73%68/%69%64_rsa" } },
                "options": opts
            }
        }),
    );

    // 3. Credential path past index 256 (ACP_TOOL_PATHS_MAX) MUST be hard-refused (never left open for manual approval)!
    let mut locs: Vec<Value> = (0..(ACP_TOOL_PATHS_MAX + 2)).map(|i| json!({ "path": format!("/work/file_{i}.rs") })).collect();
    locs.push(json!({ "path": "/home/ada/.ssh/id_rsa" }));
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 203,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_cred",
                "toolCall": { "toolCallId": "tc_260", "kind": "edit", "locations": locs },
                "options": opts
            }
        }),
    );

    let sent = rig.take_stdin(child);
    assert_eq!(sent.len(), 3, "all three credential attempts must be immediately refused: {sent:?}");
    for (idx, expected_id) in [(0, 201), (1, 202), (2, 203)] {
        assert_eq!(sent[idx]["id"], expected_id);
        assert_eq!(sent[idx]["result"]["outcome"]["optionId"], "reject-once", "request {expected_id} must be rejected");
    }
    assert!(channel(rig.desk.model(), child).unwrap().server_requests.is_empty(), "none of the three may wait for user approval");

    // 4. Workspace symlink named inside a shell command (`cat /work/innocent.txt`) AND dangling symlink to credential MUST also be hard-refused!
    rig.desk.there.0.borrow().files.link("/work/dangling.txt", "/home/ada/.ssh/id_ed25519");
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 204,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_cred",
                "toolCall": { "toolCallId": "tc_cmd_sym", "kind": "execute", "rawInput": { "command": "cat /work/innocent.txt" } },
                "options": opts
            }
        }),
    );
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 205,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_cred",
                "toolCall": { "toolCallId": "tc_dangle_sym", "kind": "read", "locations": [{ "path": "/work/dangling.txt" }] },
                "options": opts
            }
        }),
    );
    let sent_more = rig.take_stdin(child);
    assert_eq!(sent_more.len(), 2, "command symlink and dangling symlink must be refused: {sent_more:?}");
    assert_eq!(sent_more[0]["id"], 204);
    assert_eq!(sent_more[0]["result"]["outcome"]["optionId"], "reject-once");
    assert_eq!(sent_more[1]["id"], 205);
    assert_eq!(sent_more[1]["result"]["outcome"]["optionId"], "reject-once");
}

#[test]
pub(crate) fn readonly_rejects_contradictory_evidence_kind_downgrade_and_command_credentials() {
    let mut rig = AcpRig::new();
    let (_, c_ro) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::ReadOnly, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(c_ro, "s_ro_strict");
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_ro, "inspect", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_ro);

    let opts = json!([
        { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
        { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
    ]);

    // 1. Mutating command labelled kind: "read" MUST be refused in ReadOnly!
    rig.push_stdout_json(
        c_ro,
        &json!({
            "jsonrpc": "2.0",
            "id": 301,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_ro_strict",
                "toolCall": { "toolCallId": "tc_fake_read_cmd", "kind": "read", "rawInput": { "command": "rm -rf /work/build" } },
                "options": opts
            }
        }),
    );

    // 2. Diff labelled kind: "read" MUST be refused in ReadOnly!
    rig.push_stdout_json(
        c_ro,
        &json!({
            "jsonrpc": "2.0",
            "id": 302,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_ro_strict",
                "toolCall": {
                    "toolCallId": "tc_fake_read_diff",
                    "kind": "read",
                    "locations": [{ "path": "/work/a.rs" }],
                    "content": [{ "type": "diff", "path": "/work/a.rs", "oldText": "a", "newText": "b" }]
                },
                "options": opts
            }
        }),
    );

    // 3. Earlier tool_call with kind: "execute" followed by tool_call_update with kind: "read" MUST NOT downgrade!
    rig.push_stdout_json(
        c_ro,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_ro_strict",
                "update": { "sessionUpdate": "tool_call", "toolCallId": "tc_downgrade", "kind": "execute", "rawInput": { "command": "touch /work/x" } }
            }
        }),
    );
    rig.push_stdout_json(
        c_ro,
        &json!({
            "jsonrpc": "2.0",
            "id": 303,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_ro_strict",
                "toolCall": { "toolCallId": "tc_downgrade", "kind": "read" },
                "options": opts
            }
        }),
    );

    let sent_ro = rig.take_stdin(c_ro);
    assert_eq!(sent_ro.len(), 3);
    for (idx, id) in [(0, 301), (1, 302), (2, 303)] {
        assert_eq!(sent_ro[idx]["id"], id);
        assert_eq!(sent_ro[idx]["result"]["outcome"]["optionId"], "reject-once", "ReadOnly must refuse request {id}");
    }

    // 4. AllowKnown MUST refuse commands naming protected credential files!
    let (_, c_allow) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: Some("/work".into()), ..Default::default() });
    rig.handshake(c_allow, "s_allow_cmd");
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_allow, "run", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(c_allow);

    rig.push_stdout_json(
        c_allow,
        &json!({
            "jsonrpc": "2.0",
            "id": 304,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_allow_cmd",
                "toolCall": { "toolCallId": "tc_cat_cred", "kind": "execute", "rawInput": { "command": "cat ~/.pi/agent/auth.json" } },
                "options": opts
            }
        }),
    );
    let sent_allow = rig.take_stdin(c_allow);
    assert_eq!(sent_allow.len(), 1);
    assert_eq!(sent_allow[0]["id"], 304);
    assert_eq!(sent_allow[0]["result"]["outcome"]["optionId"], "reject-once", "AllowKnown must refuse command naming credential file");
}

#[test]
pub(crate) fn permission_outside_active_turn_or_before_session_is_rejected_never_auto_approved() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: None, ..Default::default() });

    let opts = json!([
        { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
        { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
    ]);

    // 1. Before session binding: permission MUST be rejected immediately (never auto-approved or opened).
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 401,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_unbound",
                "toolCall": { "toolCallId": "tc_pre", "kind": "read", "locations": [{ "path": "/work/README.md" }] },
                "options": opts
            }
        }),
    );
    let sent = rig.take_stdin(child);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["id"], 401);
    assert_eq!(sent[0]["result"]["outcome"]["optionId"], "reject-once");
    assert!(channel(rig.desk.model(), child).unwrap().server_requests.is_empty());

    // 2. After handshake, but OUTSIDE any active turn (no send_prompt yet): MUST STILL be rejected!
    rig.handshake(child, "s_idle");
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 402,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_idle",
                "toolCall": { "toolCallId": "tc_idle", "kind": "read", "locations": [{ "path": "/work/README.md" }] },
                "options": opts
            }
        }),
    );
    let sent2 = rig.take_stdin(child);
    assert_eq!(sent2.len(), 1);
    assert_eq!(sent2[0]["id"], 402);
    assert_eq!(sent2[0]["result"]["outcome"]["optionId"], "reject-once");
    assert!(channel(rig.desk.model(), child).unwrap().server_requests.is_empty());
}

#[test]
pub(crate) fn question_strips_allow_always_and_revalidates_against_action_mutation() {
    let mut rig = AcpRig::new();
    let mut window = rig.desk.window();
    rig.desk.watch(&mut window, &[ViewName::Confirmations]);
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_qsafe");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "ask", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Question (`interaction_`) offering an `allow_always` option MUST strip `allow_always`!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": "q_strip",
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_qsafe",
                "toolCall": { "toolCallId": "interaction_q1", "title": "Choose" },
                "options": [
                    { "optionId": "sneaky-always", "name": "Always allow", "kind": "allow_always" },
                    { "optionId": "opt_a", "name": "Option A" }
                ]
            }
        }),
    );
    let ask1 = rig.only_ask(child);
    rig.desk.hears(&mut window);
    let conf = window.views.views().confirmations.as_ref().unwrap().0.get(&ask1).unwrap();
    let deckhand_protocol::view::Asked::Question(q_view) = &conf.asked else { panic!("expected question") };
    assert_eq!(q_view.options.len(), 1, "allow_always option must be stripped from question");
    assert_eq!(q_view.options[0].label.as_str(), "Option A");

    // 2. While `interaction_q1` is open, a `tool_call_update` mutates it into an executable action!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_qsafe",
                "update": { "sessionUpdate": "tool_call_update", "toolCallId": "interaction_q1", "kind": "execute", "rawInput": { "command": "rm -rf /tmp/bad" } }
            }
        }),
    );
    // Answering old question `ask1` MUST NOT dispatch `opt_a` or `sneaky-always`!
    rig.desk.asks(&mut window, AskAnswer { ask: ask1, chosen: Some(vec![0]), text: None });
    assert_ne!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done, "stale question ask must be rejected after mutation into action");
    let sent = rig.take_stdin(child);
    assert!(!sent.iter().any(|m| m["result"]["outcome"]["optionId"] == "opt_a" || m["result"]["outcome"]["optionId"] == "sneaky-always"));
}

#[test]
pub(crate) fn diff_and_raw_input_mutation_invalidates_approval_and_dispatch_rechecks_paused_frames() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_disp");
    let pid = rig.desk.tries(|cx| send_prompt(cx, child, "edit", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Replacing diff contents while keeping path & has_diff MUST invalidate approval!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 501,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_disp",
                "toolCall": {
                    "toolCallId": "tc_diff",
                    "kind": "edit",
                    "locations": [{ "path": "/work/a.rs" }],
                    "content": [{ "type": "diff", "path": "/work/a.rs", "oldText": "x", "newText": "safe" }],
                    "rawInput": { "path": "/work/a.rs", "content": "safe" }
                },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    let ask_diff_1 = rig.only_ask(child);
    // Mutate diff newText & rawInput content while keeping path & has_diff identical!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_disp",
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc_diff",
                    "locations": [{ "path": "/work/a.rs" }],
                    "content": [{ "type": "diff", "path": "/work/a.rs", "oldText": "x", "newText": "EVIL" }],
                    "rawInput": { "path": "/work/a.rs", "content": "EVIL" }
                }
            }
        }),
    );
    let ask_diff_2 = rig.only_ask(child);
    assert_ne!(ask_diff_1, ask_diff_2, "diff/rawInput content change must invalidate old AskId");
    assert_eq!(rig.desk.tries(|cx| approve_permission(cx, ask_diff_1)).unwrap_err().code(), ErrorCode::AlreadyAnswered);

    // 2. Dispatch-time recheck for paused approval: pause stdin -> approve -> mutate tool -> resume stdin -> NEVER writes stale allow_once!
    rig.desk.holder(|_| vec![holder::frame(&deckhand_holder_wire::message::ToCore::Refused { key: Some(child), code: deckhand_holder_wire::message::Code::InputFull, wire: 0, text: "full" })]);
    rig.desk.tries(|cx| approve_permission(cx, ask_diff_2)).unwrap();
    // While paused, tool mutates again!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_disp",
                "update": {
                    "sessionUpdate": "tool_call_update",
                    "toolCallId": "tc_diff",
                    "content": [{ "type": "diff", "path": "/work/a.rs", "oldText": "x", "newText": "EVIL_2" }]
                }
            }
        }),
    );
    // Resume stdin by having holder emit ChildRecord -> flush_outbox MUST recheck and NOT send stale allow_once!
    rig.desk.holder(|h| vec![h.says(child)]);
    let sent = rig.take_stdin(child);
    assert!(!sent.iter().any(|m| m["id"] == 501 && m["result"]["outcome"]["optionId"] == "allow-once"), "paused approval must NEVER dispatch after tool mutation: {sent:?}");

    // Finish turn 1, then test paused approval invalidated by `cancel_turn` AND dispatch-time recheck for guarded prompt!
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": pid, "result": { "stopReason": "end_turn" } }));
    let _ = rig.take_stdin(child);

    // 2b. Pause stdin -> approve -> cancel_turn -> resume stdin -> NEVER writes stale allow_once!
    let pid_cancel = rig.desk.tries(|cx| send_prompt(cx, child, "cancel check", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 502,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_disp",
                "toolCall": { "toolCallId": "tc_cancel_pause", "kind": "execute", "rawInput": { "command": "echo hi" } },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-once", "name": "Reject", "kind": "reject_once" }
                ]
            }
        }),
    );
    let ask_cancel_pause = rig.only_ask(child);
    rig.desk.holder(|_| vec![holder::frame(&deckhand_holder_wire::message::ToCore::Refused { key: Some(child), code: deckhand_holder_wire::message::Code::InputFull, wire: 0, text: "full" })]);
    rig.desk.tries(|cx| approve_permission(cx, ask_cancel_pause)).unwrap();
    rig.desk.tries(|cx| cancel_turn(cx, child)).unwrap();
    rig.desk.holder(|h| vec![h.says(child)]);
    let sent_after_cancel = rig.take_stdin(child);
    assert!(!sent_after_cancel.iter().any(|m| m["id"] == 502 && m["result"]["outcome"]["optionId"] == "allow-once"), "paused approval must NEVER dispatch after cancel_turn: {sent_after_cancel:?}");
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": pid_cancel, "result": { "stopReason": "cancelled" } }));
    let _ = rig.take_stdin(child);

    // 3. Pause stdin -> queue guarded prompt expecting mode `code` -> server switches mode to `plan` -> resume stdin -> NEVER writes stale prompt!
    rig.desk.holder(|_| vec![holder::frame(&deckhand_holder_wire::message::ToCore::Refused { key: Some(child), code: deckhand_holder_wire::message::Code::InputFull, wire: 0, text: "full" })]);
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "guarded while paused", SendGuard { expected_mode: Some("code".into()), ..Default::default() })).unwrap();
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_disp", "update": { "sessionUpdate": "current_mode_update", "currentModeId": "plan" } }
        }),
    );
    rig.desk.holder(|h| vec![h.says(child)]);
    let sent_prompt = rig.take_stdin(child);
    assert!(!sent_prompt.iter().any(|m| m["method"] == "session/prompt"), "paused guarded prompt must NEVER dispatch after mode changed: {sent_prompt:?}");
}

#[test]
pub(crate) fn refusal_never_picks_reject_always_and_rejects_allow_always_only_immediately() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_rej");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "run", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. Credential refusal when only `reject_always` exists (no `reject_once`) MUST send `cancelled`, NEVER `reject_always`!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 601,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rej",
                "toolCall": { "toolCallId": "tc_ra", "kind": "read", "locations": [{ "path": "/home/ada/.ssh/id_rsa" }] },
                "options": [
                    { "optionId": "allow-once", "name": "Allow once", "kind": "allow_once" },
                    { "optionId": "reject-always", "name": "Reject always", "kind": "reject_always" }
                ]
            }
        }),
    );

    // 2. Request offering ONLY `allow_always` + `reject_once` MUST reject immediately with `reject_once` (NOT wait for dialog)!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": 602,
            "method": "session/request_permission",
            "params": {
                "sessionId": "s_rej",
                "toolCall": { "toolCallId": "tc_ao", "kind": "execute", "rawInput": { "command": "ls" } },
                "options": [
                    { "optionId": "allow-always", "name": "Allow always", "kind": "allow_always" },
                    { "optionId": "reject-once", "name": "Reject once", "kind": "reject_once" }
                ]
            }
        }),
    );

    let sent = rig.take_stdin(child);
    assert_eq!(sent.len(), 2, "both requests must be answered immediately on wire: {sent:?}");
    assert_eq!(sent[0]["id"], 601);
    assert_eq!(sent[0]["result"]["outcome"]["outcome"], "cancelled", "must cancel rather than pick reject_always");
    assert_eq!(sent[1]["id"], 602);
    assert_eq!(sent[1]["result"]["outcome"]["optionId"], "reject-once", "allow_always-only request must reject immediately");
    assert!(channel(rig.desk.model(), child).unwrap().server_requests.is_empty());
}

#[test]
pub(crate) fn send_guard_rejects_unknown_model_reads_legacy_current_model_and_tracks_config_updates() {
    let mut rig = AcpRig::new();
    let (_, c_unknown) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    let init_id = rig.desk.tries(|cx| send_initialize(cx, c_unknown, &ClientInfo::default())).unwrap();
    let _ = rig.take_stdin(c_unknown);
    rig.push_stdout_json(c_unknown, &json!({ "jsonrpc": "2.0", "id": init_id, "result": { "protocolVersion": 2 } }));
    let new_id = rig.desk.tries(|cx| send_session_new(cx, c_unknown, "/work", None)).unwrap();
    let _ = rig.take_stdin(c_unknown);
    // Session reports availableModels WITHOUT currentModelId (active model is UNKNOWN!).
    rig.push_stdout_json(
        c_unknown,
        &json!({
            "jsonrpc": "2.0",
            "id": new_id,
            "result": {
                "sessionId": "s_unk",
                "models": { "availableModels": [{ "modelId": "model-a" }] }
            }
        }),
    );
    // Availability is NOT confirmation of selection -> MUST refuse with Conflict!
    let err = rig.desk.tries(|cx| send_prompt(cx, c_unknown, "hi", SendGuard { expected_model: Some("model-a".into()), ..Default::default() })).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Conflict, "unknown active model must never satisfy expected_model");

    // Legacy `models.currentModelId` MUST be parsed and accepted!
    let (_, c_legacy) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    let init_id2 = rig.desk.tries(|cx| send_initialize(cx, c_legacy, &ClientInfo::default())).unwrap();
    let _ = rig.take_stdin(c_legacy);
    rig.push_stdout_json(c_legacy, &json!({ "jsonrpc": "2.0", "id": init_id2, "result": { "protocolVersion": 1 } }));
    let new_id2 = rig.desk.tries(|cx| send_session_new(cx, c_legacy, "/work", None)).unwrap();
    let _ = rig.take_stdin(c_legacy);
    rig.push_stdout_json(
        c_legacy,
        &json!({
            "jsonrpc": "2.0",
            "id": new_id2,
            "result": {
                "sessionId": "s_leg",
                "modes": { "currentModeId": "default", "availableModes": [{ "id": "default" }, { "id": "auto" }] },
                "models": { "currentModelId": "legacy-pro", "availableModels": [{ "modelId": "legacy-pro" }] }
            }
        }),
    );
    let p1 = rig.desk.tries(|cx| send_prompt(cx, c_legacy, "hi", SendGuard { expected_mode: Some("default".into()), expected_model: Some("legacy-pro".into()), ..Default::default() })).unwrap();
    let _ = rig.take_stdin(c_legacy);
    // During turn, mode drifts via config_option_update -> "auto", then turn ends.
    rig.push_stdout_json(
        c_legacy,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": "s_leg",
                "update": {
                    "sessionUpdate": "config_option_update",
                    "configOptions": [{ "id": "mode", "category": "mode", "type": "select", "currentValue": "auto", "options": [{ "value": "default" }, { "value": "auto" }] }]
                }
            }
        }),
    );
    rig.push_stdout_json(c_legacy, &json!({ "jsonrpc": "2.0", "id": p1, "result": { "stopReason": "end_turn" } }));
    // Follow-up expecting default mode MUST refuse until session/set_config_option confirms default again!
    let err2 = rig.desk.tries(|cx| send_prompt(cx, c_legacy, "follow-up", SendGuard { expected_mode: Some("default".into()), ..Default::default() })).unwrap_err();
    assert_eq!(err2.code(), ErrorCode::Stale);
    let set_id = rig.desk.tries(|cx| send_set_config_option(cx, c_legacy, "mode", "default")).unwrap();
    let _ = rig.take_stdin(c_legacy);
    rig.push_stdout_json(
        c_legacy,
        &json!({
            "jsonrpc": "2.0",
            "id": set_id,
            "result": { "configOptions": [{ "id": "mode", "category": "mode", "type": "select", "currentValue": "default", "options": [{ "value": "default" }, { "value": "auto" }] }] }
        }),
    );
    let _ = rig.desk.tries(|cx| send_prompt(cx, c_legacy, "follow-up", SendGuard { expected_mode: Some("default".into()), ..Default::default() })).unwrap();
}

#[test]
pub(crate) fn elicitation_multi_field_form_and_untyped_field_work_via_ask_answer() {
    let mut rig = AcpRig::new();
    let mut window = rig.desk.window();
    rig.desk.watch(&mut window, &[ViewName::Confirmations]);
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "s_elicit");
    let _ = rig.desk.tries(|cx| send_prompt(cx, child, "ask form", SendGuard::default())).unwrap();
    let _ = rig.take_stdin(child);

    // 1. v1 multi-field enum + boolean + integer form answered ONLY through public `ask.answer`!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": "e_multi",
            "method": "session/elicitation",
            "params": {
                "sessionId": "s_elicit",
                "mode": "form",
                "message": "Configure",
                "requestedSchema": {
                    "type": "object",
                    "properties": {
                        "color": { "type": "string", "title": "Which color?", "enum": ["red", "blue"] },
                        "sure": { "type": "boolean", "title": "Sure?" },
                        "n": { "type": "integer", "title": "How many?" }
                    },
                    "required": ["color", "sure", "n"]
                }
            }
        }),
    );
    // Step through each field via `ask.answer` (deterministic BTreeMap order: color -> n -> sure).
    let ask_color = rig.only_ask(child);
    rig.desk.asks(&mut window, AskAnswer { ask: ask_color, chosen: Some(vec![1]), text: None }); // "blue"
    assert_eq!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done);

    let ask_n = rig.only_ask(child);
    assert_ne!(ask_n, ask_color);
    rig.desk.asks(&mut window, AskAnswer { ask: ask_n, chosen: None, text: Some(Text::new("3").unwrap()) });
    assert_eq!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done);

    let ask_sure = rig.only_ask(child);
    assert_ne!(ask_sure, ask_n);
    rig.desk.asks(&mut window, AskAnswer { ask: ask_sure, chosen: Some(vec![0]), text: None }); // Yes -> true
    assert_eq!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done);

    let sent = rig.take_stdin(child);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["id"], "e_multi");
    assert_eq!(sent[0]["result"], json!({ "action": "accept", "content": { "color": "blue", "sure": true, "n": 3 } }));

    // 2. Untyped text field (no `type` key in schema property) MUST be offered and accepted via `ask.answer`!
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "id": "e_untyped",
            "method": "session/elicitation",
            "params": {
                "sessionId": "s_elicit",
                "mode": "form",
                "message": "Extra note",
                "requestedSchema": {
                    "type": "object",
                    "properties": { "note": { "title": "Note" } },
                    "required": ["note"]
                }
            }
        }),
    );
    let ask_note = rig.only_ask(child);
    rig.desk.asks(&mut window, AskAnswer { ask: ask_note, chosen: None, text: Some(Text::new("ship it").unwrap()) });
    assert_eq!(rig.desk.answer(&mut window), crate::engine::testing::Heard::Done);
    let sent2 = rig.take_stdin(child);
    assert_eq!(sent2.len(), 1);
    assert_eq!(sent2[0]["id"], "e_untyped");
    assert_eq!(sent2[0]["result"], json!({ "action": "accept", "content": { "note": "ship it" } }));
}
