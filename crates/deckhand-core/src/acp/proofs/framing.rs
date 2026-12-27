//! Proofs for raw-byte framing, strict line limits (including final `\n` chunk), protocol error isolation,
//! named exceptions, dual-dialect initialization, and non-reading child backpressure isolation.

use deckhand_holder_wire::message::{Code, Piece, ToCore};
use deckhand_protocol::error::ErrorCode;
use proptest::prelude::*;
use serde_json::{Value, json};

use super::*;
use crate::limits::{ACP_EARLY_COMMANDS_MAX, ACP_LINE_BYTES_MAX, ACP_OUTBOX_BYTES_MAX, ACP_STDERR_LINE_BYTES_MAX};

#[test]
fn raw_bytes_survive_multibyte_utf8_chunk_splits() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child, "sess_utf8");

    let msg = json!({
        "jsonrpc": "2.0",
        "method": "session/update",
        "params": {
            "sessionId": "sess_utf8",
            "update": {
                "sessionUpdate": "agent_message_chunk",
                "content": { "type": "text", "text": "héllo 🚀 日本語" }
            }
        }
    });
    let mut raw = serde_json::to_vec(&msg).unwrap();
    raw.push(b'\n');

    // Feed 1 byte at a time so every multi-byte UTF-8 sequence is split across chunks and commits!
    for byte in raw {
        rig.push_stdout_raw(child, &[byte]);
    }
    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(ch.is_open());
    assert_eq!(crate::acp::channel::pending_stdout_bytes(rig.desk.model(), child), 0);
    let texts: Vec<_> = ch
        .chat
        .items
        .values()
        .filter_map(|i| match &i.said {
            deckhand_protocol::view::ChatSaid::Agent(t) => Some(t.text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(texts, vec!["héllo 🚀 日本語"]);
}

#[test]
pub(crate) fn line_limit_holds_including_final_newline_chunk() {
    let mut rig = AcpRig::new();
    let (_, child_ok) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    let (_, child_over) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(child_ok, "s_ok");
    rig.handshake(child_over, "s_over");

    // Build a valid JSON-RPC notification whose exact length INCLUDING `\n` is ACP_LINE_BYTES_MAX.
    let prefix = br#"{"jsonrpc":"2.0","method":"session/update","params":{"sessionId":"s_ok","update":{"sessionUpdate":"noop","pad":""#;
    let suffix = b"\"}}}\n";
    let pad_len = ACP_LINE_BYTES_MAX - prefix.len() - suffix.len();
    let mut exact = Vec::with_capacity(ACP_LINE_BYTES_MAX);
    exact.extend_from_slice(prefix);
    exact.extend(std::iter::repeat_n(b'a', pad_len));
    exact.extend_from_slice(suffix);
    assert_eq!(exact.len(), ACP_LINE_BYTES_MAX);

    // Deliver in two chunks: everything up to last 4 bytes, then final chunk with `\n`.
    let split = exact.len() - 4;
    rig.push_stdout_raw(child_ok, &exact[..split]);
    rig.push_stdout_raw(child_ok, &exact[split..]);
    assert!(channel(rig.desk.model(), child_ok).unwrap().is_open(), "exact ACP_LINE_BYTES_MAX with \\n must pass");

    // Now build a line that is 1 byte OVER ACP_LINE_BYTES_MAX ONLY when the final chunk containing `\n` arrives!
    let mut over = Vec::with_capacity(ACP_LINE_BYTES_MAX + 1);
    over.extend_from_slice(prefix);
    over.extend(std::iter::repeat_n(b'b', pad_len + 1));
    over.extend_from_slice(suffix);
    assert_eq!(over.len(), ACP_LINE_BYTES_MAX + 1);

    // First chunk is strictly under the limit (ACP_LINE_BYTES_MAX - 10 bytes); final chunk has `\n` and pushes total to limit + 1.
    let split2 = ACP_LINE_BYTES_MAX - 10;
    rig.push_stdout_raw(child_over, &over[..split2]);
    assert!(channel(rig.desk.model(), child_over).unwrap().is_open());
    rig.push_stdout_raw(child_over, &over[split2..]);

    let ch_over = channel(rig.desk.model(), child_over).unwrap();
    assert_eq!(ch_over.error(), Some(&ChannelError::LineTooLong { limit: ACP_LINE_BYTES_MAX, got: ACP_LINE_BYTES_MAX + 1 }), "final chunk containing \\n must still enforce ACP_LINE_BYTES_MAX");
    // Sibling channel stays completely open and unaffected.
    assert!(channel(rig.desk.model(), child_ok).unwrap().is_open());
}

#[test]
pub(crate) fn stderr_buffer_bounded_and_detects_sign_in_line() {
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());

    // Push more than ACP_STDERR_LINE_BYTES_MAX without a newline: partial buffer stays bounded.
    let junk = vec![b'x'; ACP_STDERR_LINE_BYTES_MAX + 512];
    rig.push_stderr_raw(child, 0, &junk);
    let ch = channel(rig.desk.model(), child).unwrap();
    assert!(ch.is_open());
    assert_eq!(crate::acp::channel::pending_stderr_bytes(rig.desk.model(), child), ACP_STDERR_LINE_BYTES_MAX);

    // Then terminate that line and emit the Antigravity sign-in link on stderr -> SignInRequired.
    let line = format!("\n{SIGN_IN_PREFIX}https://accounts.example.test/auth?flow=1\n");
    rig.push_stderr_raw(child, junk.len() as u64, line.as_bytes());
    let ch = channel(rig.desk.model(), child).unwrap();
    assert_eq!(ch.error(), Some(&ChannelError::SignInRequired { url: Some("https://accounts.example.test/auth?flow=1".into()), detail: "sign-in required (from stderr)".into() }));
}

#[test]
fn protocol_violations_end_only_that_channel_with_typed_errors() {
    let mut rig = AcpRig::new();
    let (_, healthy) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(healthy, "s_healthy");

    // 1. Malformed JSON
    let (_, c_json) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.push_stdout_raw(c_json, b"{not json}\n");
    assert!(matches!(channel(rig.desk.model(), c_json).unwrap().error(), Some(ChannelError::MalformedJson { .. })));

    // 2. Missing jsonrpc: "2.0" in JsonRpc2 mode
    let (_, c_ver) = rig.spawn(3, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.push_stdout_raw(c_ver, b"{\"method\":\"session/update\",\"params\":{}}\n");
    assert!(matches!(channel(rig.desk.model(), c_ver).unwrap().error(), Some(ChannelError::ProtocolViolation { .. })));

    // 3. Invalid UTF-8
    let (_, c_utf8) = rig.spawn(4, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.push_stdout_raw(c_utf8, &[0xff, 0xfe, b'\n']);
    assert_eq!(channel(rig.desk.model(), c_utf8).unwrap().error(), Some(&ChannelError::InvalidUtf8));

    // 4. Unknown response id
    let (_, c_resp) = rig.spawn(5, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.push_stdout_json(c_resp, &json!({ "jsonrpc": "2.0", "id": 999, "result": {} }));
    assert_eq!(channel(rig.desk.model(), c_resp).unwrap().error(), Some(&ChannelError::UnexpectedResponse { id: RpcId::Int(999) }));

    // 5. Stream gap (forward jump in stdout offset)
    let (_, c_gap) = rig.spawn(6, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.desk.holder(|_| vec![holder::frame(&ToCore::Output { key: c_gap, piece: Piece { offset: 50, bytes: b"{}\n" } })]);
    assert_eq!(channel(rig.desk.model(), c_gap).unwrap().error(), Some(&ChannelError::StreamGap { expected: 0, got: 50 }));

    // 6. Duplicate open server request id
    let (_, c_dup) = rig.spawn(7, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(c_dup, "s_dup");
    let perm = json!({
        "jsonrpc": "2.0",
        "id": "srv-1",
        "method": "session/request_permission",
        "params": { "sessionId": "s_dup", "toolCall": { "toolCallId": "tc1", "kind": "execute", "rawInput": { "command": "ls" } }, "options": [{ "optionId": "a", "name": "Allow", "kind": "allow_once" }] }
    });
    rig.push_stdout_json(c_dup, &perm);
    assert!(channel(rig.desk.model(), c_dup).unwrap().is_open());
    rig.push_stdout_json(c_dup, &perm);
    assert!(matches!(channel(rig.desk.model(), c_dup).unwrap().error(), Some(ChannelError::ProtocolViolation { .. })));

    // Healthy sibling channel kept working the whole time!
    rig.push_stdout_json(
        healthy,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "s_healthy", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": "still alive" } } }
        }),
    );
    assert!(channel(rig.desk.model(), healthy).unwrap().is_open());
    assert_eq!(channel(rig.desk.model(), healthy).unwrap().chat.items.len(), 1);
}

#[test]
pub(crate) fn named_exceptions_table_early_commands_sign_in_and_dual_initialize() {
    assert!(PROTOCOL_EXCEPTIONS.len() >= 5, "all named exceptions documented in one explicit table");

    // 1. Dual-dialect initialize advertises neither fs nor terminal and parses v1 & v2 replies + prefixed versions.
    let params = initialize_params(&ClientInfo::default());
    assert_eq!(params["clientCapabilities"]["fs"]["readTextFile"], false);
    assert_eq!(params["clientCapabilities"]["fs"]["writeTextFile"], false);
    assert_eq!(params["clientCapabilities"]["terminal"], false);
    assert_eq!(params["capabilities"], json!({}));

    let v1_reply = parse_initialize_reply(&json!({
        "protocolVersion": 1,
        "agentInfo": { "name": "agy", "version": "agy_acp_server_1.5.12" },
        "agentCapabilities": { "sessionCapabilities": { "resume": {} }, "_meta": { "antigravity": { "systemPrompt": { "append": true } } } },
        "authMethods": [{ "id": "oauth" }]
    }))
    .unwrap();
    assert_eq!(v1_reply.agent_name.as_deref(), Some("agy"));
    assert!(v1_reply.can_resume && !v1_reply.can_fork && v1_reply.can_append_system_prompt);
    assert_eq!(parse_version("1.5.18"), Some((1, 5, 18)));
    assert_eq!(parse_version("v1.5.12"), Some((1, 5, 12)));
    assert_eq!(parse_version("agy_acp_server_1.5.12"), Some((1, 5, 12)));

    let v2_reply = parse_initialize_reply(&json!({
        "protocolVersion": 2,
        "info": { "name": "copilot", "version": "v2.0.1" },
        "capabilities": { "sessionCapabilities": { "fork": {} } }
    }))
    .unwrap();
    assert_eq!(v2_reply.agent_name.as_deref(), Some("copilot"));
    assert!(v2_reply.can_fork && !v2_reply.can_resume);

    // 2. Authenticate before opening a session + Antigravity early available_commands_update before session/new returns (bounded by ACP_EARLY_COMMANDS_MAX).
    let mut rig = AcpRig::new();
    let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    let auth_id = rig.desk.tries(|cx| send_authenticate(cx, child, "oauth")).unwrap();
    let sent_auth = rig.take_stdin(child);
    assert_eq!(sent_auth[0]["method"], "authenticate");
    assert_eq!(sent_auth[0]["params"]["methodId"], "oauth");
    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": auth_id, "result": {} }));

    let new_id = rig.desk.tries(|cx| send_session_new(cx, child, "/work", None)).unwrap();
    let _ = rig.take_stdin(child);

    let too_many_cmds: Vec<Value> = (0..(ACP_EARLY_COMMANDS_MAX + 20)).map(|i| json!({ "name": format!("cmd_{i}") })).collect();
    rig.push_stdout_json(
        child,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": { "sessionId": "early_sess", "update": { "sessionUpdate": "available_commands_update", "availableCommands": too_many_cmds } }
        }),
    );
    let ch = channel(rig.desk.model(), child).unwrap();
    assert_eq!(ch.early_commands.get("early_sess").unwrap().len(), ACP_EARLY_COMMANDS_MAX);

    rig.push_stdout_json(child, &json!({ "jsonrpc": "2.0", "id": new_id, "result": { "sessionId": "early_sess" } }));
    let ch = channel(rig.desk.model(), child).unwrap();
    assert_eq!(ch.session_id.as_deref(), Some("early_sess"));
    assert_eq!(ch.available_commands.len(), ACP_EARLY_COMMANDS_MAX);
    assert!(ch.early_commands.is_empty());

    // 3. Sign-in exceptions: stdout link line, -32000, -32603 ("No browser is available here"), -32602 ("GEMINI_API_KEY is not set").
    let (_, c_line) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.push_stdout_raw(c_line, format!("{SIGN_IN_PREFIX}https://login.example.test/start\n").as_bytes());
    assert!(matches!(channel(rig.desk.model(), c_line).unwrap().error(), Some(ChannelError::SignInRequired { url: Some(u), .. }) if u == "https://login.example.test/start"));

    for (idx, code, msg) in [(3, AUTH_REQUIRED_CODE, "auth required"), (4, -32603, "No browser is available here"), (5, -32602, "GEMINI_API_KEY is not set")] {
        let (_, c_auth) = rig.spawn(idx, WireMode::JsonRpc2, PermissionPolicy::default());
        let id = rig.desk.tries(|cx| send_initialize(cx, c_auth, &ClientInfo::default())).unwrap();
        let _ = rig.take_stdin(c_auth);
        rig.push_stdout_json(c_auth, &json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": msg } }));
        assert!(matches!(channel(rig.desk.model(), c_auth).unwrap().error(), Some(ChannelError::SignInRequired { .. })));
    }

    // 4. WireMode::BareJsonl accepts messages without jsonrpc field (Codex app-server reuse).
    let (_, c_bare) = rig.spawn(6, WireMode::BareJsonl, PermissionPolicy::default());
    let cid = rig.desk.tries(|cx| send_custom_request(cx, c_bare, "thread/start", json!({}))).unwrap();
    let sent = rig.take_stdin(c_bare);
    assert!(sent[0].get("jsonrpc").is_none());
    rig.push_stdout_json(c_bare, &json!({ "id": cid, "result": { "thread": "th_1" } }));
    assert!(channel(rig.desk.model(), c_bare).unwrap().is_open());
}

#[test]
pub(crate) fn non_reading_child_never_blocks_sibling_and_outbox_is_bounded() {
    let mut rig = AcpRig::new();
    let (_, stuck) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
    let (_, healthy) = rig.spawn(2, WireMode::JsonRpc2, PermissionPolicy::default());
    rig.handshake(stuck, "s_stuck");
    rig.handshake(healthy, "s_healthy");

    // Holder refuses stdin for `stuck` with InputFull -> pauses ONLY `stuck`.
    rig.desk.holder(|_| vec![holder::frame(&ToCore::Refused { key: Some(stuck), code: Code::InputFull, wire: 0, text: "full" })]);

    // Enqueue a prompt on `stuck`: stays queued in `stuck.outbox`, does NOT block `healthy`.
    let _ = rig.desk.tries(|cx| send_prompt(cx, stuck, "queued while paused", SendGuard::default())).unwrap();
    assert!(!channel(rig.desk.model(), stuck).unwrap().outbox.is_empty());

    // `healthy` sends and completes a prompt without any delay or interference!
    let pid = rig.desk.tries(|cx| send_prompt(cx, healthy, "hello healthy", SendGuard::default())).unwrap();
    let sent = rig.take_stdin(healthy);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["method"], "session/prompt");
    rig.push_stdout_json(healthy, &json!({ "jsonrpc": "2.0", "id": pid, "result": { "stopReason": "end_turn" } }));
    assert!(channel(rig.desk.model(), healthy).unwrap().turn.is_none());

    // 1. Oversized outgoing client request refuses with QueueFull cleanly (never exceeds ACP_OUTBOX_BYTES_MAX).
    let huge = "z".repeat(ACP_OUTBOX_BYTES_MAX + 64);
    let err = rig.desk.tries(|cx| send_custom_request(cx, stuck, "big", json!({ "blob": huge }))).unwrap_err();
    assert_eq!(err.code(), ErrorCode::QueueFull);

    // 2. When incoming server requests overflow `stuck`'s paused outbox, ONLY `stuck` ends with WriteQueueFull; `healthy` stays open!
    let mut flood = Vec::new();
    let long_id = "r".repeat(256 * 1024);
    for i in 0..20 {
        let req = json!({ "jsonrpc": "2.0", "id": format!("{long_id}_{i}"), "method": "unsupported/method", "params": {} });
        flood.extend_from_slice(&serde_json::to_vec(&req).unwrap());
        flood.push(b'\n');
    }
    rig.push_stdout_raw(stuck, &flood);
    assert_eq!(channel(rig.desk.model(), stuck).unwrap().error(), Some(&ChannelError::WriteQueueFull { limit: ACP_OUTBOX_BYTES_MAX }));
    assert!(channel(rig.desk.model(), healthy).unwrap().is_open());
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 32, .. ProptestConfig::default() })]

    #[test]
    fn arbitrary_chunk_splits_decode_identically(
        texts in prop::collection::vec("[a-zA-Z0-9 _é🚀]{1,24}", 1..8),
        chunk_sizes in prop::collection::vec(1usize..17, 1..20),
    ) {
        let mut rig = AcpRig::new();
        let (_, child) = rig.spawn(1, WireMode::JsonRpc2, PermissionPolicy::default());
        rig.handshake(child, "s_pbt");

        let mut stream = Vec::new();
        for t in &texts {
            let line = json!({
                "jsonrpc": "2.0",
                "method": "session/update",
                "params": { "sessionId": "s_pbt", "update": { "sessionUpdate": "agent_message_chunk", "content": { "type": "text", "text": t } } }
            });
            stream.extend_from_slice(&serde_json::to_vec(&line).unwrap());
            stream.push(b'\n');
        }

        let mut pos = 0;
        let mut idx = 0;
        while pos < stream.len() {
            let step = chunk_sizes[idx % chunk_sizes.len()];
            let end = (pos + step).min(stream.len());
            rig.push_stdout_raw(child, &stream[pos..end]);
            pos = end;
            idx += 1;
        }

        let ch = channel(rig.desk.model(), child).unwrap();
        prop_assert!(ch.is_open());
        prop_assert_eq!(crate::acp::channel::pending_stdout_bytes(rig.desk.model(), child), 0);
        let expected: String = texts.concat();
        let got: String = ch.chat.items.values().filter_map(|i| match &i.said {
            deckhand_protocol::view::ChatSaid::Agent(t) => Some(t.text.as_str()),
            _ => None,
        }).collect();
        prop_assert_eq!(got, expected);
    }
}
