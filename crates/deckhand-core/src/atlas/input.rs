//! Launch-bound `AtlasPickModel` (Ctrl+L) and `AtlasDraft` (bracketed paste with clipboard fallback).

use std::time::Duration;

use deckhand_files::secrets;
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::ActivityState,
    caller::Caller,
    command::desk::{AtlasDraft, AtlasDraftReply, AtlasPickModel, Done, NoticeKind},
    error::{ErrorCode, Refusal},
    id::{ClientId, ConversationId, TabId},
    message::{CallWhat, CopyText},
    text::{Line, Text},
    view::TabShows,
};

use super::{Atlas, LaunchInfo, atlas_name, focus_atlas_chat, main_launch, prompt::format_iso_utc, start_atlas};
use crate::{
    activity,
    engine::{Cx, Handle, On, Outcome, Step, Unasked, on},
    harness, launch,
    model::Model,
    sessions::{self, Sessions},
    terminal, workspace,
};

/// Ctrl+L: Pi's `app.model.select` keybinding.
pub const PI_MODEL_SELECT_KEY: &str = "\x0c";

/// Maximum wait from launch start for first status report.
pub const PICKER_WAIT: Duration = Duration::from_secs(15);

/// Maximum wait after first status for terminal bracketed paste (DEC mode 2004).
/// Never extended by subsequent status reports.
pub const PASTE_WAIT: Duration = Duration::from_secs(2);

/// Polling interval while waiting for DEC mode 2004 to flip on.
const PASTE_POLL: Duration = Duration::from_millis(50);

const TITLE_MAX_BYTES: usize = 200;

/// Pending model picker bound strictly to one Atlas launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingPicker {
    pub tab: TabId,
    pub child: ChildKey,
    pub launch_gen: u64,
    pub deadline: Moment,
    /// True once status arrived during an owed news turn so `due` delivers Ctrl+L immediately.
    pub ready: bool,
}

/// Pending draft paste bound strictly to one Atlas launch.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct PendingDraft {
    pub tab: TabId,
    pub child: ChildKey,
    pub launch_gen: u64,
    payload: Draft,
    pub deadline: Moment,
    /// True once Pi has reported status and we are only waiting for DEC mode 2004.
    pub ready: bool,
}

/// Structured facts rendered into an `AtlasDraft` fenced block.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SessionFacts {
    pub id: String,
    pub agent: String,
    pub file: String,
    pub project: String,
    pub folder: String,
    pub title: String,
    pub created: String,
    pub modified: String,
    pub used: String,
    pub model: String,
}

fn one_line(raw: &str) -> String {
    let mut out = String::with_capacity(raw.len());
    let mut prev_space = false;
    for ch in raw.chars() {
        if ch == '\r' || ch == '\n' || ch == '\t' {
            if !prev_space {
                out.push(' ');
                prev_space = true;
            }
        } else if !ch.is_control() {
            out.push(ch);
            prev_space = false;
        }
    }
    out.trim().to_owned()
}

fn cut_utf8(s: &str, max_bytes: usize) -> &str {
    if s.len() <= max_bytes {
        return s;
    }
    let mut end = max_bytes;
    while end > 0 && !s.is_char_boundary(end) {
        end -= 1;
    }
    &s[..end]
}

fn max_backtick_run(s: &str) -> usize {
    let mut max_run = 0usize;
    let mut cur = 0usize;
    for b in s.bytes() {
        if b == b'`' {
            cur += 1;
            max_run = max_run.max(cur);
        } else {
            cur = 0;
        }
    }
    max_run
}

/// Formats `SessionFacts` as a fenced `key: value` block with secret redaction and dynamic backticks.
pub fn format_session_info(facts: &SessionFacts) -> String {
    let redacted_title = cut_utf8(&one_line(&secrets::hidden(&facts.title)), TITLE_MAX_BYTES).to_owned();
    let pairs: [(&str, String); 10] = [
        ("id", one_line(&facts.id)),
        ("agent", one_line(&facts.agent)),
        ("file", one_line(&facts.file)),
        ("project", one_line(&facts.project)),
        ("folder", one_line(&facts.folder)),
        ("title", redacted_title),
        ("created", one_line(&facts.created)),
        ("modified", one_line(&facts.modified)),
        ("used", one_line(&facts.used)),
        ("model", one_line(&facts.model)),
    ];

    let max_run = pairs.iter().map(|(_, v)| max_backtick_run(v)).max().unwrap_or(0);
    let fence = "`".repeat(3.max(max_run + 1));
    let kind = if facts.agent.trim().is_empty() { "pi-session" } else { "claude-session" };

    let mut out = String::new();
    out.push_str(&fence);
    out.push_str(kind);
    out.push('\n');
    for (k, v) in pairs {
        if v.is_empty() {
            continue;
        }
        out.push_str(k);
        out.push_str(": ");
        out.push_str(&v);
        out.push('\n');
    }
    out.push_str(&fence);
    out
}

/// Wraps text in DEC 2004 bracketed paste escapes without submitting (never appends Enter).
pub fn bracketed_paste_bytes(text: &str) -> String {
    format!("\x1b[200~{text}\x1b[201~")
}

/// Resolves `conversation` from visible sessions/agents into `SessionFacts`.
fn resolve_conversation(cx: &Cx<'_>, conversation: &ConversationId) -> Result<SessionFacts, Refusal> {
    let see = cx.see();
    let sessions = &cx.model[Sessions];
    for (_, tab_row) in sessions::tabs(&see).0 {
        let TabShows::Agent(agent_tab) = tab_row.shows else { continue };
        let Some(started) = harness::started(cx.model, agent_tab.agent) else { continue };
        if started.conversation.as_ref() != Some(conversation) {
            continue;
        }
        if !activity::is_shown(&see, agent_tab.agent) {
            continue;
        }
        let session = sessions.session(tab_row.session).ok();
        let project = match session.and_then(|s| s.works_in()) {
            Some(open) if open.alone => "Chats".to_owned(),
            Some(open) => open.project.and_then(|pid| workspace::folder_of(cx.model, pid).ok().map(|p| p.name().to_owned())).unwrap_or_else(|| open.folder.name().to_owned()),
            None => String::new(),
        };
        let agent_label = match started.harness.as_str() {
            "pi" => String::new(),
            "claude" => "Claude Code".to_owned(),
            "codex" => "Codex".to_owned(),
            "copilot" => "Copilot".to_owned(),
            "antigravity" => "Antigravity".to_owned(),
            other => other.to_owned(),
        };
        let model = activity::runs_on(cx.model, agent_tab.agent).or_else(|| started.chosen.model.clone()).map(|m| m.as_str().to_owned()).unwrap_or_default();
        return Ok(SessionFacts {
            id: conversation.local.as_str().to_owned(),
            agent: agent_label,
            file: String::new(),
            project,
            folder: see.named(&started.folder),
            title: tab_row.title.as_str().to_owned(),
            created: format_iso_utc(started.began),
            modified: String::new(),
            used: String::new(),
            model,
        });
    }
    Err(Refusal::new(ErrorCode::NotFound, format!("There is no {conversation}.")))
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Draft {
    by: Caller,
    client: ClientId,
    text: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Copied(String);
impl Step for Copied {
    type Came = Done;
    type Reply = AtlasDraftReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<AtlasDraftReply> {
        Ok(self.report(cx, came.is_ok()).into())
    }
}
impl Unasked for Copied {}
impl Copied {
    fn report(&self, cx: &mut Cx<'_>, copied: bool) -> AtlasDraftReply {
        let result = if copied { "copied to the clipboard" } else { "could not copy to the clipboard" };
        let reason = format!("{}: {result}.", self.0);
        // A session notice would be suppressed precisely when the user is looking at Atlas.
        activity::post(cx, NoticeKind::Error, &format!("Send to {}: {reason}", atlas_name(cx.model)), None);
        AtlasDraftReply { copied, why: Some(Line::cleaned(&reason)) }
    }
}
impl Draft {
    fn clipboard(&self, model: &Model) -> Option<On<Done>> {
        let (link, _) = model.engine.links().find(|(_, it)| it.client() == Some(self.client) && it.caller.as_ref() == Some(&self.by))?;
        if !matches!(self.by, Caller::UserHere {} | Caller::UserInBrowser { .. }) {
            return None;
        }
        Some(on::call(Some(*link), CallWhat::CopyText(CopyText { text: Text::new(&self.text).ok()? })))
    }
    // The original command still waits for the client's answer.
    fn fallback(self, cx: &mut Cx<'_>, why: &str) -> Outcome<AtlasDraftReply> {
        let step = Copied(why.into());
        match self.clipboard(cx.model) {
            Some(call) => cx.wait(call, step),
            None => Ok(step.report(cx, false).into()),
        }
    }
    // A queued draft was acknowledged already. Report the eventual result in the bell.
    fn dropped(self, cx: &mut Cx<'_>, why: &str) {
        let step = Copied(why.into());
        if !self.clipboard(cx.model).is_some_and(|call| cx.begin(call, step.clone()).is_ok()) {
            step.report(cx, false);
        }
    }
}

fn try_paste_now(cx: &mut Cx<'_>, info: &LaunchInfo, draft: &Draft) -> Result<(), String> {
    let name = atlas_name(cx.model);
    let child = info.child;
    if !launch::runs_now(cx.model, child) {
        return Err(format!("{name}'s pi is not running"));
    }
    let Some(stands) = terminal::stands(cx.model, child) else {
        return Err(format!("{name}'s input is not ready"));
    };
    if !stands.takes_pastes {
        return Err(format!("{name}'s input does not take pasted text now"));
    }
    if !harness::line_is_free(cx.model, info.agent) || !terminal::types(cx, child, &bracketed_paste_bytes(&draft.text)) {
        return Err(format!("{name}'s input cannot take pasted text now"));
    }
    cx.tell(terminal::News::Typed { child, by: draft.by.clone(), sent_off: None });
    Ok(())
}

fn is_waiting(model: &Model, info: &LaunchInfo) -> bool {
    let act_waits = matches!(activity::does(model, info.agent).map(|(s, _)| s), Some(ActivityState::NeedsUser(_)));
    let term_waits = terminal::stands(model, info.child).is_some_and(|s| s.waits);
    act_waits || term_waits
}

/// Drops any pending picker/draft bound to an ended, reloaded, or replaced Atlas launch.
/// Pending drafts fall back to the clipboard and NEVER paste into a subsequent process.
pub(super) fn drop_for_launch(cx: &mut Cx<'_>, reason: &str) {
    cx.model[Atlas].picker.remove(&());
    if let Some(draft) = cx.model[Atlas].draft.remove(&()) {
        draft.payload.dropped(cx, reason);
    }
}

/// Handles a status report from Atlas's main Chat agent.
/// Picker fires before draft; if picker opens at this status, draft falls back to clipboard.
/// A later status NEVER extends an already-running `PASTE_WAIT` deadline.
pub(super) fn on_status(cx: &mut Cx<'_>, waiting: bool) {
    let Some(info) = main_launch(cx.model) else {
        return;
    };
    let now = cx.now().mono;
    let name = atlas_name(cx.model);

    // 1. Pending model picker
    let mut picker_opened = false;
    if let Some(picker) = cx.model[Atlas].picker.remove(&()) {
        let same = picker.tab == info.tab && picker.child == info.child && picker.launch_gen == info.launch_gen;
        if same && now <= picker.deadline && !waiting {
            if !cx.has_happened() {
                if terminal::types(cx, info.child, PI_MODEL_SELECT_KEY) {
                    picker_opened = true;
                }
            } else {
                // Owed news turn: defer typing Ctrl+L to `due` at `now` (`IfNotStored::Undone`).
                cx.model[Atlas].picker.insert((), PendingPicker { ready: true, ..picker });
                picker_opened = true;
            }
        }
    }

    // 2. Pending draft paste
    let Some(draft) = cx.model[Atlas].draft.remove(&()) else {
        return;
    };
    let same = draft.tab == info.tab && draft.child == info.child && draft.launch_gen == info.launch_gen;
    let in_time = now <= draft.deadline;
    // Critical invariant: if already waiting for bracketed paste on the same launch, keep the
    // existing deadline — a later status report must NEVER extend `PASTE_WAIT`.
    let paste_deadline = if same && draft.ready { draft.deadline } else { now.after(PASTE_WAIT) };

    if !same {
        draft.payload.dropped(cx, &format!("{name}'s pi started over"));
        return;
    }
    if !in_time {
        let why = if draft.ready { format!("{name}'s input does not take pasted text now") } else { format!("{name}'s pi took too long to start") };
        draft.payload.dropped(cx, &why);
        return;
    }
    if waiting {
        draft.payload.dropped(cx, &format!("{name} is waiting for you"));
        return;
    }
    if picker_opened {
        draft.payload.dropped(cx, "the model selector opened");
        return;
    }

    let stands = terminal::stands(cx.model, info.child);
    if !cx.has_happened() && stands.is_some_and(|s| s.takes_pastes && s.is_read) {
        if let Err(err) = try_paste_now(cx, &info, &draft.payload) {
            draft.payload.dropped(cx, &err);
        }
    } else if launch::runs_now(cx.model, info.child) {
        cx.model[Atlas].draft.insert((), PendingDraft { ready: true, deadline: paste_deadline, ..draft });
    } else {
        draft.payload.dropped(cx, &format!("{name}'s pi is not running"));
    }
}

/// Next timer wake-up for pending picker or draft.
pub(super) fn next(model: &Model, now: Moment) -> Option<Moment> {
    let picker = model[Atlas].picker.get(&()).map(|p| if p.ready { now } else { p.deadline });
    let draft = model[Atlas].draft.get(&()).map(|d| {
        if d.ready {
            // Wake immediately if mode 2004 is already on, else poll shortly or at deadline.
            if terminal::stands(model, d.child).is_some_and(|s| s.takes_pastes && s.is_read) { now } else { now.after(PASTE_POLL).min(d.deadline) }
        } else {
            d.deadline
        }
    });
    [picker, draft].into_iter().flatten().min()
}

/// Timer tick: delivers deferred picker/draft turns, expires picker deadlines, and polls/expires paste waits.
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    if let Some(picker) = cx.model[Atlas].picker.get(&()).cloned() {
        if picker.ready {
            cx.model[Atlas].picker.remove(&());
            if let Some(info) = main_launch(cx.model) {
                let same = picker.tab == info.tab && picker.child == info.child && picker.launch_gen == info.launch_gen;
                if same
                    && now <= picker.deadline
                    && !is_waiting(cx.model, &info)
                    && terminal::types(cx, info.child, PI_MODEL_SELECT_KEY)
                    && let Some(draft) = cx.model[Atlas].draft.remove(&())
                {
                    draft.payload.dropped(cx, "the model selector opened");
                }
            }
        } else if now >= picker.deadline {
            cx.model[Atlas].picker.remove(&());
        }
    }

    let Some(draft) = cx.model[Atlas].draft.get(&()).cloned() else {
        return;
    };
    let name = atlas_name(cx.model);
    let current = main_launch(cx.model);
    let same = current.as_ref().is_some_and(|i| i.tab == draft.tab && i.child == draft.child && i.launch_gen == draft.launch_gen);
    if !same {
        cx.model[Atlas].draft.remove(&());
        draft.payload.dropped(cx, &format!("{name}'s pi started over"));
        return;
    }
    let info = current.expect("same implies some");
    if is_waiting(cx.model, &info) {
        cx.model[Atlas].draft.remove(&());
        draft.payload.dropped(cx, &format!("{name} is waiting for you"));
        return;
    }
    if draft.ready {
        if terminal::stands(cx.model, info.child).is_some_and(|s| s.takes_pastes && s.is_read) {
            cx.model[Atlas].draft.remove(&());
            if let Err(err) = try_paste_now(cx, &info, &draft.payload) {
                draft.payload.dropped(cx, &err);
            }
            return;
        }
        if now >= draft.deadline {
            cx.model[Atlas].draft.remove(&());
            draft.payload.dropped(cx, &format!("{name}'s input does not take pasted text now"));
        }
    } else if now >= draft.deadline {
        cx.model[Atlas].draft.remove(&());
        draft.payload.dropped(cx, &format!("{name}'s pi took too long to start"));
    }
}

/// Attempts `AtlasPickModel` once Atlas is running (or arms `PendingPicker` if starting).
fn pick_on_running(cx: &mut Cx<'_>) -> Result<Done, Refusal> {
    focus_atlas_chat(cx);
    let name = atlas_name(cx.model);
    let Some(info) = main_launch(cx.model) else {
        return Err(Refusal::new(ErrorCode::NotNow, format!("{name} is not running.")));
    };
    if is_waiting(cx.model, &info) {
        return Err(Refusal::new(ErrorCode::NotNow, format!("{name} is waiting for you.")));
    }
    let now = cx.now().mono;
    if info.status_seen {
        if terminal::types(cx, info.child, PI_MODEL_SELECT_KEY) {
            drop_for_launch(cx, "the model selector opened");
            return Ok(Done {});
        }
        return Err(Refusal::new(ErrorCode::NotNow, format!("{name}'s terminal cannot take input right now.")));
    }
    if now.since(info.started_at) < PICKER_WAIT {
        cx.model[Atlas].picker.insert((), PendingPicker { tab: info.tab, child: info.child, launch_gen: info.launch_gen, deadline: info.started_at.after(PICKER_WAIT), ready: false });
        return Ok(Done {});
    }
    Err(Refusal::new(ErrorCode::NotNow, format!("{name}'s pi has not reported status yet.")))
}

/// Attempts `AtlasDraft` once Atlas is running (or arms `PendingDraft` / copies to clipboard).
fn draft_on_running(cx: &mut Cx<'_>, draft: Draft) -> Outcome<AtlasDraftReply> {
    focus_atlas_chat(cx);
    let name = atlas_name(cx.model);
    let Some(info) = main_launch(cx.model) else {
        return draft.fallback(cx, &format!("{name}'s pi is not running"));
    };
    if is_waiting(cx.model, &info) {
        return draft.fallback(cx, &format!("{name} is waiting for you"));
    }
    let now = cx.now().mono;
    if !info.status_seen && now.since(info.started_at) < PICKER_WAIT {
        if let Some(prev) = cx.model[Atlas].draft.remove(&()) {
            prev.payload.dropped(cx, "sent again before it went in");
        }
        cx.model[Atlas].draft.insert((), PendingDraft { tab: info.tab, child: info.child, launch_gen: info.launch_gen, payload: draft, deadline: info.started_at.after(PICKER_WAIT), ready: false });
        return Ok(AtlasDraftReply { copied: false, why: None }.into());
    }
    let stands = terminal::stands(cx.model, info.child);
    if !stands.is_some_and(|s| s.takes_pastes) && now.since(info.started_at) < PICKER_WAIT {
        let mut deadline = now.after(PASTE_WAIT);
        if let Some(prev) = cx.model[Atlas].draft.remove(&()) {
            if prev.ready && prev.tab == info.tab && prev.child == info.child && prev.launch_gen == info.launch_gen {
                // Keep the already-running PASTE_WAIT deadline when sent again.
                deadline = prev.deadline;
            }
            prev.payload.dropped(cx, "sent again before it went in");
        }
        cx.model[Atlas].draft.insert((), PendingDraft { tab: info.tab, child: info.child, launch_gen: info.launch_gen, payload: draft, deadline, ready: true });
        return Ok(AtlasDraftReply { copied: false, why: None }.into());
    }
    match try_paste_now(cx, &info, &draft) {
        Ok(()) => Ok(AtlasDraftReply { copied: false, why: None }.into()),
        Err(err) => draft.fallback(cx, &err),
    }
}

#[derive(Debug, Clone, PartialEq)]
struct PickAfterStart;
impl Step for PickAfterStart {
    type Came = deckhand_protocol::command::desk::SessionReply;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came?;
        Ok(pick_on_running(cx)?.into())
    }
}

#[derive(Debug, Clone, PartialEq)]
struct DraftAfterStart {
    draft: Draft,
}
impl Step for DraftAfterStart {
    type Came = deckhand_protocol::command::desk::SessionReply;
    type Reply = AtlasDraftReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<AtlasDraftReply> {
        match came {
            Ok(_) => draft_on_running(cx, self.draft),
            Err(why) => self.draft.fallback(cx, why.message()),
        }
    }
}

impl Handle<Atlas> for AtlasPickModel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if main_launch(cx.model).is_some() {
            return Ok(pick_on_running(cx)?.into());
        }
        let session_step = start_atlas(cx)?;
        match session_step {
            super::StartResult::Ready(_) => Ok(pick_on_running(cx)?.into()),
            super::StartResult::Wait(on_start) => cx.wait(*on_start, PickAfterStart),
        }
    }
}

impl Handle<Atlas> for AtlasDraft {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AtlasDraftReply> {
        let facts = resolve_conversation(cx, &self.conversation)?;
        let draft = Draft { by: cx.caller.clone(), client: cx.client().expect("a request"), text: format!("{}\n", format_session_info(&facts)) };
        match start_atlas(cx) {
            Ok(super::StartResult::Ready(_)) => draft_on_running(cx, draft),
            Ok(super::StartResult::Wait(on_start)) => cx.wait(*on_start, DraftAfterStart { draft }),
            Err(why) => draft.fallback(cx, why.message()),
        }
    }
}
