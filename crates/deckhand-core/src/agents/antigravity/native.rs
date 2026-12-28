//! A session is usable only after authentication and verification of the exact conversation and its owner.
use super::{Antigravity, FLOOR, cli};
use crate::{
    acp::{self, Antigravity as Binding, ChannelError, HandshakeState, News},
    activity,
    engine::{Cx, Now},
    harness::{self, Can, Do, Retained, Started, Talk},
    launch,
    model::{Model, place::Place},
};
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::Seen,
    agent::{ConversationFact, Fact, ModelFact, NowFact},
    error::{ErrorCode, Refusal},
    id::{AgentId, ConversationId},
    text::Line,
    version::Release,
};
use serde_json::json;
use std::time::Duration;

fn invalid() -> Refusal {
    Refusal::new(ErrorCode::Stale, "Antigravity didn't confirm this conversation, its account and its last answer.")
}
fn in_use(model: &Model, id: &str, except: Option<ChildKey>) -> bool {
    harness::writers(model).any(|(_, it, _)| Some(it.child) != except && it.harness.as_str() == "antigravity" && it.conversation.as_ref().is_some_and(|c| c.local.as_str() == id))
}
/// Never fall back to an earlier answer when the most recent writer failed, was interrupted or is still present.
pub(super) fn parent(model: &Model, id: &str, home: &Place, except: Option<ChildKey>) -> Result<Retained, Refusal> {
    let ch = acp::native_channels(model)?
        .filter(|ch| Some(ch.child) != except && ch.session_id.as_deref() == Some(id) && ch.antigravity.as_ref().is_some_and(|s| s.bound))
        .max_by_key(|ch| ch.open_seq)
        .ok_or_else(invalid)?;
    let saved = ch.antigravity.as_ref().expect("selected");
    if in_use(model, id, except) || ch.turn.is_some() || launch::may_run(model, ch.child) != launch::MayRun::No {
        return Err(Refusal::new(ErrorCode::Busy, "Antigravity may still be writing to this conversation."));
    }
    if saved.home != *home || saved.profile != harness::shared_account(model, &Antigravity, home)? {
        return Err(harness::another_account());
    }
    let folder = ch.session_cwd.as_deref().and_then(|s| Place::new(s).ok()).ok_or_else(invalid)?;
    Ok(Retained { owner: ch.agent, writer: ch.child, revision: ch.next_turn_seq, answer: saved.last_answer.ok_or_else(invalid)?, folder, account: home.clone() })
}
fn unchanged(model: &Model, selection: &Binding, child: ChildKey) -> Result<(), Refusal> {
    if let Some((id, was)) = &selection.parent
        && parent(model, id, &selection.home, Some(child))? != *was
    {
        return Err(invalid());
    }
    Ok(())
}
pub(super) fn open(cx: &mut Cx<'_>, agent: AgentId, it: &Started, talk: &Talk, evidence: Option<&Retained>) -> Result<(), Refusal> {
    let home = it.account.as_ref().ok_or_else(harness::another_account)?.folder.clone();
    let profile = harness::shared_account(cx.model, &Antigravity, &home)?;
    if profile.method == "oauth-personal" && !profile.holds && !profile.own_file {
        return Err(Refusal::new(ErrorCode::NotNow, "Sign in to this Antigravity profile separately first. It could use another account's keychain sign-in."));
    }
    let parent = match talk {
        Talk::New => None,
        Talk::GoesOn { conversation, .. } | Talk::CopyOf(conversation) => Some((conversation.local.as_str().into(), evidence.ok_or_else(invalid)?.clone())),
    };
    let setup = cx.model.engine.setup();
    let cli = cli(&setup.data, setup.installed.as_ref().map(Line::as_str))?;
    let model = it.applied.model.as_ref().map(|(m, _)| m.as_str().to_owned());
    let selection = Binding { home, profile, parent, fork: matches!(talk, Talk::CopyOf(_)), cli, model, bound: false, last_answer: None };
    acp::open(cx, it.child, agent, acp::WireMode::JsonRpc2, acp::PermissionPolicy { work_dir: Some(it.folder.clone().into()), ..Default::default() })?;
    acp::select(cx, it.child, selection);
    acp::send_initialize(cx, it.child, &acp::ClientInfo { version: env!("CARGO_PKG_VERSION").into(), ..Default::default() })?;
    Ok(())
}
pub(super) fn ready(model: &Model, agent: AgentId, what: &Do) -> Can {
    let Some(it) = harness::started(model, agent) else {
        return Can::NotYet("Antigravity hasn't started.");
    };
    let Some(ch) = acp::channel(model, it.child).filter(|ch| ch.is_open() && !ch.stdin_closed) else {
        return Can::No("Antigravity's chat is closed.");
    };
    if matches!(what, Do::Interrupt) {
        return Can::Yes;
    }
    let Some(sel) = ch.antigravity.as_ref().filter(|s| s.bound) else {
        return Can::NotYet("Waiting for Antigravity's session.");
    };
    if ch.turn.is_some() || !ch.client_requests.is_empty() {
        return Can::NotYet("Antigravity is still working.");
    }
    if ch.session_id.is_none()
        || ch.session_id.as_deref() != it.conversation.as_ref().map(|id| id.local.as_str())
        || it.account.as_ref().map(|a| &a.folder) != Some(&sel.home)
        || ch.session_config.current_mode.as_deref() != Some("default")
        || sel.model.is_none()
        || ch.session_config.current_model != sel.model
    {
        return Can::No("Antigravity's conversation, account, mode or model changed. Restart the chat.");
    }
    Can::Yes
}

pub(in crate::agents) fn hear(cx: &mut Cx<'_>, news: &News) {
    let child = match *news {
        News::Initialized { child, .. }
        | News::Response { child, .. }
        | News::RequestFailed { child, .. }
        | News::SessionBound { child, .. }
        | News::TurnEnded { child, .. }
        | News::Ended { child, .. } => child,
    };
    let Some(ch) = acp::channel(cx.model, child) else { return };
    let Some(sel) = ch.antigravity.clone() else { return };
    if !ch.is_open() {
        return;
    }
    if let Err(why) = advance(cx, child, &sel, news) {
        acp::fail(cx, child, ChannelError::ProtocolViolation { detail: why.message().into() });
    }
}
fn advance(cx: &mut Cx<'_>, child: ChildKey, selection: &Binding, news: &News) -> Result<(), Refusal> {
    let channel = acp::channel(cx.model, child).ok_or_else(invalid)?;
    let agent = channel.agent;
    let it = harness::started(cx.model, agent).filter(|it| it.child == child && it.account.as_ref().is_some_and(|a| a.folder == selection.home)).ok_or_else(invalid)?;
    match news {
        News::Initialized { reply, .. } => {
            if let Some((major, minor, patch)) = reply.agent_version.as_deref().and_then(acp::parse_version)
                && (Release { major, minor, patch }) < FLOOR
            {
                return Err(Refusal::new(ErrorCode::NotInstalled, format!("Antigravity {major}.{minor}.{patch} is too old. Install {}.{}.{} or later.", FLOOR.major, FLOOR.minor, FLOOR.patch)));
            }
            if !matches!(reply.protocol_version, Some(1 | 2)) || !reply.auth_methods.contains(&selection.profile.method) {
                return Err(invalid());
            }
            acp::send_authenticate(cx, child, &selection.profile.method)?;
        }
        News::Response { method, result, .. } if method == "authenticate" => {
            let HandshakeState::Ready(hello) = &channel.handshake else { return Err(invalid()) };
            if !result.is_object() || result.get("methodId").is_some_and(|id| id != &selection.profile.method) || result.get("authenticated").is_some_and(|v| v != true) {
                return Err(invalid());
            }
            let cwd = String::from(it.folder.clone());
            let servers = json!([{"name":"deckhand","command":String::from(selection.cli.clone()),"args":["mcp","--profile","antigravity"],"env":[]}]);
            if let Some((id, _)) = &selection.parent {
                if !(if selection.fork { hello.can_fork } else { hello.can_resume }) {
                    return Err(invalid());
                }
                unchanged(cx.model, selection, child)?;
                acp::continue_session(cx, child, id, &cwd, selection.fork, servers)?;
            } else {
                acp::send_session_new(cx, child, &cwd, Some(json!({"mcpServers":servers})))?;
            }
        }
        News::SessionBound { session_id, .. } => bind(cx, child, selection, session_id)?,
        News::Response { method, .. } if matches!(method.as_str(), "session/set_config_option" | "session/set_mode") => {
            if channel.session_config.current_mode.as_deref() != Some("default") {
                return Err(invalid());
            }
            let id = channel.session_id.clone().ok_or_else(invalid)?;
            bind(cx, child, selection, &id)?;
        }
        News::TurnEnded { turn, how, .. } => {
            let delivered = if *how == deckhand_protocol::agent::TurnEnd::Finished { Ok(()) } else { Err(Refusal::new(ErrorCode::Interrupted, "Antigravity didn't confirm prompt delivery.")) };
            cx.end_of(&Binding::receipt(child, *turn, false), &delivered);
            cx.end_of(&Binding::receipt(child, *turn, true), &Ok(()));
        }
        _ => return Err(invalid()),
    }
    Ok(())
}
fn bind(cx: &mut Cx<'_>, child: ChildKey, selection: &Binding, id: &str) -> Result<(), Refusal> {
    unchanged(cx.model, selection, child)?;
    let resumed = selection.parent.is_some() && !selection.fork;
    let reused = acp::native_channels(cx.model)?.any(|ch| ch.child != child && ch.session_id.as_deref() == Some(id) && ch.antigravity.is_some());
    if selection.bound || in_use(cx.model, id, Some(child)) || (!resumed && reused) || selection.fork && selection.parent.as_ref().is_some_and(|(old, _)| old == id) {
        return Err(invalid());
    }
    let conversation = ConversationId::named(id).map_err(|_| invalid())?;
    let ch = acp::channel(cx.model, child).ok_or_else(invalid)?;
    let agent = ch.agent;
    let cfg = &ch.session_config;
    if cfg.current_mode.as_deref() != Some("default") {
        // Never expose the conversation or send a prompt in auto. Check its owner again after the reply.
        if let Some((key, option)) = cfg.options.iter().find(|(id, opt)| opt.category.as_deref().unwrap_or(id) == "mode") {
            if !option.values.iter().any(|v| v == "default") {
                return Err(invalid());
            }
            let key = key.clone();
            acp::send_set_config_option(cx, child, &key, "default")?;
        } else if cfg.available_modes.iter().any(|id| id == "default") {
            acp::send_set_mode(cx, child, "default")?;
        } else {
            return Err(invalid());
        }
        return Ok(());
    }
    let active = cfg.current_model.as_ref().ok_or_else(invalid)?;
    let model = selection.model.as_ref().filter(|s| s.as_str() != "default").unwrap_or(active).clone();
    let switch = if *active != model {
        Some(cfg.options.iter().find(|(k, opt)| (*k == "model" || opt.category.as_deref() == Some("model")) && opt.values.contains(&model)).ok_or_else(invalid)?.0.clone())
    } else {
        None
    };
    let saw = ConversationFact { conversation, resumed: Some(resumed), permission_mode: Some(Line::cleaned("default")), folder: None, file: None, position: None };
    let facts = vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] }), Fact::Model(ModelFact { model: Line::new(active).map_err(|_| invalid())?, provider: None, thinking: None })];
    activity::saw(cx, agent, child, Seen { began: None, conversation: Some(saw), facts }).map_err(|_| invalid())?;
    acp::confirmed(cx, child, model.clone());
    if let Some(key) = switch {
        acp::send_set_config_option(cx, child, &key, &model)?;
    }
    Ok(())
}
// Bound the whole startup, including model selection. A restored request retains its original deadline.
fn deadlines(model: &Model, now: Now) -> impl Iterator<Item = (ChildKey, Moment)> {
    acp::native_channels(model).into_iter().flatten().filter(|c| c.is_open() && c.antigravity.is_some()).filter_map(move |ch| {
        let sent = ch.client_requests.values().filter(|r| !matches!(r.kind, acp::ClientRequestKind::Prompt { .. })).map(|r| r.sent_at).min()?;
        let ms = sent.ms().saturating_add(30_000).saturating_sub(now.wall.ms()).clamp(0, 30_000);
        Some((ch.child, now.mono.after(Duration::from_millis(ms as u64))))
    })
}
pub(in crate::agents) fn next(model: &Model, now: Now) -> Option<Moment> {
    deadlines(model, now).map(|(_, until)| until).min()
}
pub(in crate::agents) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let late: Vec<_> = deadlines(cx.model, now).filter(|(_, until)| *until <= now.mono).map(|(child, _)| child).collect();
    for child in late {
        acp::fail(cx, child, ChannelError::ProcessEnded { detail: "Antigravity didn't finish starting in time.".into() });
    }
}
