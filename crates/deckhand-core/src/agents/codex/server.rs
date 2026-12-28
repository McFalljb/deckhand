//! Codex app-server JSON lines. The channel owns both directions, including the turn between its acknowledgement and completion.
use crate::{
    acp::{self, Channel, ChannelError, ClientRequestKind, HandshakeState, IncomingMessage as Message, Native, NativeOp, NativeRun, PermissionPolicy, RpcId, SendGuard},
    engine::{Cx, On, on},
    harness::{self, Do, Started},
    model::{Model, place::Place},
};
use deckhand_protocol::{
    activity::Seen,
    agent::{ConversationFact, Fact, ModelFact, NowFact, TurnEnd},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    text::{Line, Wall},
};
use serde_json::{Value, json};
use std::time::Duration;

pub(crate) const DIALECT: acp::Dialect = acp::Dialect { translate, interrupt };
pub(super) fn open(cx: &mut Cx<'_>, agent: AgentId, it: &Started, home: &Place, one_shot: bool) -> Result<(), Refusal> {
    let policy = PermissionPolicy { work_dir: Some(it.folder.clone().into()), ..Default::default() };
    acp::open_native(cx, it.child, agent, policy, NativeRun { home: home.clone(), one_shot }, json!({"clientInfo":{"name":"deckhand","title":"Deckhand","version":env!("CARGO_PKG_VERSION")}}))
}
pub(super) fn act(cx: &mut Cx<'_>, agent: AgentId, what: Do) -> Result<On<()>, Refusal> {
    let it = harness::started(cx.model, agent).expect("checked by can");
    let ch = acp::channel(cx.model, it.child).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Codex isn't ready."))?;
    let child = it.child;
    let (op, turn) = match what {
        Do::Prompt(text) => {
            let guard = SendGuard {
                expected_session: it.conversation.as_ref().map(|id| id.local.as_str().to_owned()),
                expected_mode: ch.session_config.current_mode.clone(),
                expected_model: it.applied.model.as_ref().map(|(model, _)| model.as_str().to_owned()).or_else(|| ch.session_config.current_model.clone()),
            };
            let params = json!({"threadId":ch.session_id,"model":guard.expected_model,"input":[{"type":"text","text":text.as_str()}]});
            acp::send_native_prompt(cx, child, text.as_str(), guard, "turn/start", params)?;
            let turn = acp::channel(cx.model, child).and_then(|ch| ch.turn.as_ref()).ok_or_else(|| Refusal::new(ErrorCode::Interrupted, "The Codex turn has already ended."))?;
            (NativeOp::Prompt, turn.seq)
        }
        Do::Interrupt => {
            let turn = ch.turn.as_ref().expect("checked by can").seq;
            acp::cancel_native(cx, child, turn)?;
            (NativeOp::Interrupt, turn)
        }
        _ => return Err(Refusal::new(ErrorCode::Unsupported, "Restart Codex to change this.")),
    };
    Ok(on::end_of(&op.key(child, turn), Duration::from_secs(30)))
}
fn interrupt(ch: &mut Channel, now: Wall) -> bool {
    let Some(id) = ch.turn.as_ref().and_then(|t| t.remote_id.as_ref()) else { return false };
    let params = json!({"threadId":ch.session_id,"turnId":id});
    let Ok(request) = ch.request("turn/interrupt", &params, now) else { return false };
    ch.turn.as_mut().expect("interrupting an active turn").interrupt_request = Some(request);
    true
}
fn bad(detail: &str) -> ChannelError {
    ChannelError::ProtocolViolation { detail: detail.into() }
}
fn signed_out() -> ChannelError {
    ChannelError::SignInRequired { url: None, detail: "Sign in to the selected Codex account before continuing.".into() }
}
fn name(v: &Value) -> Result<&str, ChannelError> {
    v.as_str().filter(|s| !s.is_empty() && s.len() <= 256 && !s.contains(char::is_control)).ok_or_else(|| bad("Missing or invalid Codex identifier."))
}
type Read = Result<Native, ChannelError>;
fn translate(model: &Model, ch: &mut Channel, msg: Message, now: Wall) -> Read {
    let it = harness::started(model, ch.agent).filter(|it| it.child == ch.child).ok_or_else(|| bad("This Codex launch is no longer current."))?;
    match msg {
        Message::Response { id, outcome } => {
            let RpcId::Int(n) = id else { return Err(ChannelError::UnexpectedResponse { id }) };
            let request = ch.client_requests.get(&(n as u64)).ok_or(ChannelError::UnexpectedResponse { id })?;
            // Completion can overtake an interrupt response, even into the next turn.
            if request.kind.method_name() == "turn/interrupt" && ch.turn.as_ref().and_then(|t| t.interrupt_request) != Some(n as u64) {
                ch.client_requests.remove(&(n as u64));
                return Ok(Native::Handled);
            }
            let result = outcome.map_err(|err| if acp::is_sign_in_error(&err) { signed_out() } else { bad("Codex refused the request.") })?;
            if !result.is_object() {
                return Err(bad("Codex returned an invalid response."));
            }
            if matches!(request.kind, ClientRequestKind::Prompt { .. }) {
                let turn = ch.turn.as_mut().filter(|turn| turn.request_id == n as u64 && turn.remote_id.is_none()).ok_or_else(|| bad("Unexpected Codex turn acknowledgement."))?;
                turn.remote_id = Some(name(&result["turn"]["id"])?.into());
                return Ok(Native::Accepted(NativeOp::Prompt));
            }
            let request = ch.client_requests.remove(&(n as u64)).expect("checked above");
            response(ch, it, request.kind.method_name(), &result, now)
        }
        Message::Notification { method, params } => notification(ch, &method, &params),
        Message::ServerRequest { id, method, params } => permission(ch, id, &method, &params),
        Message::SignInLine(_) => Err(bad("Codex must speak JSON lines.")),
    }
}
fn response(ch: &mut Channel, it: &Started, method: &str, result: &Value, now: Wall) -> Read {
    match method {
        "initialize" => {
            // Codex may name the selected folder or the resolved target pinned at launch.
            let selected = &it.account.as_ref().ok_or_else(|| bad("No Codex home was selected."))?.folder;
            let resolved = &ch.native.as_ref().expect("native launch").home;
            let reported = result["codexHome"].as_str().map(std::path::Path::new);
            if reported != Some(selected.path()) && reported != Some(resolved.path()) {
                return Err(bad("Codex did not confirm the selected home."));
            }
            ch.handshake = HandshakeState::Ready(acp::InitializeReply { agent_name: Some("Codex".into()), can_resume: true, ..Default::default() });
            ch.notify("initialized", &Value::Null)?;
            ch.request("account/read", &json!({"refreshToken":false}), now)?;
        }
        "account/read" => {
            if !matches!(result["account"]["type"].as_str(), Some("apiKey" | "chatgpt" | "chatgptAuthTokens"))
                && !(result.get("account").is_some_and(Value::is_null) && result["requiresOpenaiAuth"] == false)
            {
                return Err(signed_out());
            }
            let mut params = json!({"cwd":it.folder});
            if let Some((model, _)) = &it.applied.model {
                params["model"] = json!(model);
            }
            let method = if let Some(id) = &it.conversation {
                params["threadId"] = json!(id.local.as_str());
                "thread/resume"
            } else {
                "thread/start"
            };
            ch.request(method, &params, now)?;
        }
        "thread/start" | "thread/resume" => {
            let id = name(&result["thread"]["id"])?;
            let conversation = ConversationId::named(id).map_err(|_| bad("Invalid Codex thread id."))?;
            if super::uuid(&conversation).is_err() || it.conversation.as_ref().is_some_and(|it| *it != conversation) {
                return Err(bad("Codex returned a different thread."));
            }
            let model = name(&result["model"])?;
            if it.applied.model.as_ref().is_some_and(|(want, _)| want.as_str() != model) {
                return Err(bad("Codex selected another model."));
            }
            let mode = name(&result["approvalPolicy"])?;
            ch.session_id = Some(id.into());
            ch.session_cwd = Some(it.folder.clone().into());
            ch.session_config.current_mode = Some(mode.into());
            ch.session_config.current_model = Some(model.into());
            let conversation =
                ConversationFact { conversation, resumed: Some(method == "thread/resume"), permission_mode: Some(Line::cleaned(mode)), folder: Some(it.folder.told()), file: None, position: None };
            let facts = vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] }), Fact::Model(ModelFact { model: Line::cleaned(model), provider: None, thinking: None })];
            return Ok(Native::Bound(Seen { began: None, conversation: Some(conversation), facts }));
        }
        "turn/interrupt" => {
            ch.turn.as_mut().expect("matched interrupt").interrupt_request = None;
            return Ok(Native::Accepted(NativeOp::Interrupt));
        }
        _ => return Err(bad("Unexpected Codex response.")),
    }
    Ok(Native::Handled)
}
fn active<'a>(ch: &'a Channel, p: &Value, turn: &Value) -> Result<&'a str, ChannelError> {
    let sid = name(&p["threadId"])?;
    let remote = ch.turn.as_ref().and_then(|t| t.remote_id.as_deref());
    if Some(sid) != ch.session_id.as_deref() || Some(name(turn)?) != remote {
        return Err(bad("Codex reported another thread or turn."));
    }
    Ok(ch.session_id.as_deref().expect("matched"))
}
fn update(sid: &str, update: Value) -> Read {
    Ok(Native::Message(Message::Notification { method: "session/update".into(), params: json!({"sessionId":sid,"update":update}) }))
}
fn notification(ch: &mut Channel, method: &str, p: &Value) -> Read {
    if matches!(method, "account/updated" | "model/rerouted" | "thread/settings/updated") {
        return Err(bad("Codex's account, model or settings changed. Restart it to continue."));
    }
    if !matches!(ch.handshake, HandshakeState::Ready(_)) || !p.is_object() {
        return Err(bad("Unexpected Codex notification."));
    }
    match method {
        "turn/started" => {
            active(ch, p, &p["turn"]["id"])?;
            if std::mem::replace(&mut ch.turn.as_mut().expect("matched").remote_started, true) {
                return Err(bad("Codex started the same turn twice."));
            }
        }
        "turn/completed" => {
            active(ch, p, &p["turn"]["id"])?;
            let turn = ch.turn.as_ref().expect("matched");
            if !turn.remote_started {
                return Err(bad("Codex finished a turn before it began."));
            }
            let how = match p["turn"]["status"].as_str() {
                Some("completed") if !turn.cancelling => TurnEnd::Finished,
                Some("interrupted" | "completed") => TurnEnd::Interrupted,
                Some("failed") => TurnEnd::Failed,
                _ => return Err(bad("Invalid Codex turn status.")),
            };
            // A stdio worker is hired for one result. EOF lets the server exit after its final response.
            ch.stdin_closed = ch.native.as_ref().is_some_and(|it| it.one_shot) && how != TurnEnd::Interrupted;
            return Ok(Native::Finished(how));
        }
        "item/agentMessage/delta" | "item/reasoning/summaryTextDelta" | "item/started" | "item/completed" | "thread/tokenUsage/updated" => {
            let sid = active(ch, p, &p["turnId"])?;
            if !ch.turn.as_ref().is_some_and(|t| t.remote_started) {
                return Err(bad("Codex sent output before the turn began."));
            }
            if method == "thread/tokenUsage/updated" {
                let usage = &p["tokenUsage"];
                return update(sid, json!({"sessionUpdate":"usage_update","used":usage["last"]["totalTokens"],"size":usage["modelContextWindow"]}));
            }
            if matches!(method, "item/agentMessage/delta" | "item/reasoning/summaryTextDelta") {
                let kind = if method == "item/agentMessage/delta" { "agent_message_chunk" } else { "agent_thought_chunk" };
                let text = p["delta"].as_str().ok_or_else(|| bad("Invalid Codex text delta."))?;
                return update(sid, json!({"sessionUpdate":kind,"content":{"type":"text","text":text}}));
            }
            let item = &p["item"];
            let kind = name(&item["type"])?;
            if kind == "agentMessage" && method == "item/completed" {
                return Ok(Native::Final(item["text"].as_str().ok_or_else(|| bad("Invalid Codex answer."))?.into()));
            }
            if matches!(kind, "commandExecution" | "fileChange") {
                let mut call = tool(name(&item["id"])?, kind == "commandExecution", item);
                call["sessionUpdate"] = json!("tool_call_update");
                call["status"] = json!(if method == "item/started" { "in_progress" } else { "completed" });
                return update(sid, call);
            }
        }
        "error" if p["willRetry"] != true => return Err(bad("Codex reported an error.")),
        // Other notifications (e.g. MCP startup progress) do not drive a turn.
        _ => (),
    }
    Ok(Native::Handled)
}
fn tool(id: &str, command: bool, p: &Value) -> Value {
    let mut call = json!({"toolCallId":id,"kind":if command{"execute"}else{"edit"}});
    if p["command"].is_string() {
        call["rawInput"] = json!({"command":p["command"],"cwd":p["cwd"]});
    }
    if let Some(changes) = p["changes"].as_array() {
        call["locations"] = json!(changes);
        call["content"] = json!(changes.iter().map(|c| json!({"type":"diff","path":c["path"],"newText":c["diff"]})).collect::<Vec<_>>());
    }
    if p["grantRoot"].is_string() {
        let root = json!({"path":p["grantRoot"]});
        if let Some(all) = call["locations"].as_array_mut() {
            all.push(root);
        } else {
            call["locations"] = json!([root]);
        }
    }
    call
}
fn permission(ch: &Channel, id: RpcId, method: &str, p: &Value) -> Read {
    let sid = active(ch, p, &p["turnId"])?;
    if !ch.turn.as_ref().is_some_and(|t| t.remote_started) {
        return Err(bad("Permission outside a Codex turn."));
    }
    let command = match method {
        "item/commandExecution/requestApproval" => true,
        "item/fileChange/requestApproval" => false,
        _ => return Err(bad("Unsupported Codex server request.")),
    };
    let call = tool(name(&p["itemId"])?, command, p);
    let mut options = vec![json!({"optionId":"decline","name":"Decline","kind":"reject_once"})];
    if p["availableDecisions"].is_null() || p["availableDecisions"].as_array().is_some_and(|list| list.iter().any(|d| d == "accept")) {
        options.push(json!({"optionId":"accept","name":"Allow once","kind":"allow_once"}));
    }
    Ok(Native::Message(Message::ServerRequest { id, method: "session/request_permission".into(), params: json!({"sessionId":sid,"toolCall":call,"options":options}) }))
}
