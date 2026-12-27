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
    let ask_first = ch.server_requests.get(&RpcId::Int(prompt_id as i64)).unwrap().ask();
    let ask_second = ch.server_requests.get(&RpcId::Int(1)).unwrap().ask();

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
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: Some("/work".into()) });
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

    // 3. Path limit ACP_TOOL_PATHS_MAX: overflow marks paths_complete = false -> unknown -> NEVER auto-allowed!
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
                "options": [{ "optionId": "a1", "name": "Allow once", "kind": "allow_once" }]
            }
        }),
    );
    let ch = channel(rig.desk.model(), child).unwrap();
    let ev_many = ch.tool_calls.get(&("s_ev".into(), "tc_many_paths".into())).unwrap();
    assert_eq!(ev_many.paths.len(), ACP_TOOL_PATHS_MAX);
    assert!(!ev_many.paths_complete, "overflow marks paths incomplete");
    assert!(!ev_many.is_known(), "incomplete paths are unknown");
    let PendingServerRequest::Permission { binding, .. } = ch.server_requests.get(&RpcId::Int(11)).unwrap() else { panic!("expected permission") };
    assert!(binding.displayed_action.contains("not known"), "unknown action must say 'not known': {}", binding.displayed_action);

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
    assert!(ch.tool_calls.contains_key(&("s_ev".into(), "tc_many_paths".into())), "pending permission evidence must never be evicted");
}

#[test]
fn unknown_action_never_auto_allows_interaction_with_action_shape_is_action_and_only_allow_once() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::AllowKnown, work_dir: None });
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
    let PendingServerRequest::Permission { ask: ask_always_only, binding, .. } = ch.server_requests.get(&RpcId::Int(21)).unwrap() else {
        panic!("interaction_ with command must be Permission, not Question!");
    };
    assert!(binding.allow_once_option.is_none(), "allow_always must NEVER be selected");
    let ask_always_only = *ask_always_only;
    // Trying to approve a request that only offers allow_always is DENIED.
    let err = rig.desk.tries(|cx| approve_permission(cx, ask_always_only)).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Declined);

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

    // 4. ReadOnly mode allows known non-secret `read` (via allow_once) and refuses `edit`.
    let (_, c_ro) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy { mode: PermissionMode::ReadOnly, work_dir: None });
    rig.handshake(c_ro, "s_ro");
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
