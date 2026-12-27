//! Pi prompt delivery, readiness, durable crash recovery, slash-command parking, follow-up
//! tracking, and bridge calls (`Interrupt`, `Reload`).
//!
//! Core invariants:
//! - A link is not readiness: no prompt leaves until the integration has reported `Fact::Now`
//!   (`activity::link` is `Some`).
//! - The first prompt (`sessions.first` or `first`) goes before later ones; prompts serialize cleanly.
//! - Active and parked prompt obligations are persisted in `pi_prompts` so killing the core after
//!   dispatch commits (before bridge answer) retries with the **same** `delivery` ID per `GivePrompt`.
//! - Each prompt settles in **exactly one** way: `Ran`, `Refused`, or `NeverBegan`.
//! - Turn outcomes come from `agent.report`, never guessed from time; a slash command or prompt
//!   that starts no turn settles as `NeverBegan` after 15 seconds (`START_WAIT`) only when idle
//!   with no background work or open questions/dialogs, and notifies its waiting owner.
//! - Expired parked prompts are removed and settled as `Timeout` before any flush can dispatch them.
//! - On refusal, any next parked prompt is reconsidered immediately even without a status report.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::{ActivityState, Seen},
    agent::{Fact, IntegrationAbility},
    command::desk::Done,
    error::{ErrorCode, Refusal},
    id::AgentId,
    message::{CallWhat, GivePrompt, InterruptTurn, ReloadSettings},
    number::Positive,
    text::{Text, Wall},
};
use serde::{Deserialize, Serialize};

use crate::{
    activity,
    engine::{Cx, LinkId, Now, On, Outcome, Step, Unasked, on},
    harness,
    model::Model,
};

use super::{News, Pi, extension};

/// How long an accepted idle prompt waits for `TurnBegan` before settling as `NeverBegan`
/// (e.g. a slash command that starts no turn). Matches v1 `PEER_START_WAIT` (15 seconds).
pub const START_WAIT: Duration = Duration::from_secs(15);
/// How long a parked prompt waits for the integration to become ready.
pub const BOOT_WAIT: Duration = Duration::from_secs(30);
/// Upper bound on waiting for a prompt operation from `Harness::act`.
const PROMPT_WAIT: Duration = Duration::from_secs(60);
/// Upper bound on a direct bridge call (`Interrupt`, `Reload`).
const BRIDGE_CALL_WAIT: Duration = Duration::from_secs(12);
/// Maximum number of recent settled outcomes retained in live memory per agent.
const OUTCOMES_HISTORY_MAX: usize = 64;

/// The single terminal outcome of a Pi prompt.
#[derive(Debug, Clone, PartialEq)]
pub enum PromptOutcome {
    /// A turn began for this prompt (reported via `agent.report`), or bridge confirmed `AlreadyDone`.
    Ran,
    /// Refused by the bridge, timed out waiting for readiness, or ended by conversation/agent loss.
    Refused(Refusal),
    /// Bridge accepted the prompt while idle, and no turn began within `START_WAIT`
    /// with no background work or open dialogs/questions.
    NeverBegan,
}

/// Public snapshot of an agent's Pi prompt pipeline.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PromptState {
    pub in_flight: Option<Positive>,
    pub retrying: Option<Positive>,
    pub awaiting_start: Option<Positive>,
    pub followup: Option<Positive>,
    pub first: Option<Positive>,
    pub parked: Option<Positive>,
    pub last_outcome: Option<(Positive, PromptOutcome)>,
    /// Monotonically sequenced log of settled outcomes so callers/simulators observe every
    /// settlement even when multiple prompts settle in the same turn.
    pub outcomes: Vec<(u64, Positive, PromptOutcome)>,
}

/// Monotonic time is shared by all cores of a boot. Only a reboot needs wall time.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Deadline {
    boot: String,
    mono: Moment,
    wall: Wall,
}
impl Deadline {
    fn after(cx: &Cx<'_>, wait: Duration) -> Self {
        let now = cx.now();
        Self { boot: cx.model.engine.boot().to_owned(), mono: now.mono.after(wait), wall: Wall::at(now.wall.ms() + wait.as_millis() as i64) }
    }
    fn restore(cx: &Cx<'_>, saved: Option<Self>, limit: Duration) -> Self {
        let Some(mut deadline) = saved else { return Self::after(cx, limit) };
        if deadline.boot != cx.model.engine.boot() {
            let left = (deadline.wall.ms() - cx.now().wall.ms()).max(0) as u64;
            deadline = Self::after(cx, limit.min(Duration::from_millis(left)));
        }
        deadline
    }
}

/// Persisted prompt payload so a core crash/restart never loses an in-flight or parked obligation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeptPrompt {
    pub delivery: Positive,
    pub text: Text,
    #[serde(default)]
    pub is_slash: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deadline: Option<Deadline>,
}

/// Persisted already-accepted prompt delivery awaiting `TurnBegan` or follow-up start.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeptDelivery {
    pub delivery: Positive,
    #[serde(default)]
    pub is_slash: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    deadline: Option<Deadline>,
}

/// Persisted per-agent prompt obligations stored in `"pi_prompts"`.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct KeptPrompts {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub in_flight: Option<KeptPrompt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub awaiting_start: Option<KeptDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub followup: Option<KeptDelivery>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub first: Option<KeptPrompt>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parked: Option<KeptPrompt>,
}

impl KeptPrompts {
    fn is_empty(&self) -> bool {
        self.in_flight.is_none() && self.awaiting_start.is_none() && self.followup.is_none() && self.first.is_none() && self.parked.is_none()
    }
}

#[derive(Debug, Clone, PartialEq)]
struct InFlight {
    prompt: Parked,
    was_working: bool,
    old_turn_ended: bool,
    turn_began: bool,
    link: LinkId,
}

#[derive(Debug, Clone, PartialEq)]
struct AwaitingStart {
    delivery: Positive,
    key: String,
    is_slash: bool,
    deadline: Deadline,
}

#[derive(Debug, Clone, PartialEq)]
struct FollowUp {
    delivery: Positive,
    key: String,
}

#[derive(Debug, Clone, PartialEq)]
struct Parked {
    delivery: Positive,
    key: String,
    text: Text,
    is_slash: bool,
    deadline: Deadline,
}

impl Parked {
    fn kept(&self) -> KeptPrompt {
        KeptPrompt { delivery: self.delivery, text: self.text.clone(), is_slash: self.is_slash, deadline: Some(self.deadline.clone()) }
    }
    fn restore(cx: &Cx<'_>, agent: AgentId, prompt: KeptPrompt) -> Self {
        let deadline = Deadline::restore(cx, prompt.deadline, BOOT_WAIT);
        Self { delivery: prompt.delivery, key: prompt_key(agent, prompt.delivery), text: prompt.text, is_slash: prompt.is_slash, deadline }
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct AgentPrompts {
    in_flight: Option<InFlight>,
    reconsider: bool,
    /// A link was lost before the answer; retry with the same delivery ID.
    retrying: Option<Parked>,
    awaiting_start: Option<AwaitingStart>,
    followup: Option<FollowUp>,
    /// Held startup prompt queued ahead of `parked`.
    first: Option<Parked>,
    parked: Option<Parked>,
    last_outcome: Option<(Positive, PromptOutcome)>,
    outcome_seq: u64,
    outcomes: Vec<(u64, Positive, PromptOutcome)>,
}

impl AgentPrompts {
    fn is_empty(&self) -> bool {
        self.in_flight.is_none() && self.retrying.is_none() && self.awaiting_start.is_none() && self.followup.is_none() && self.first.is_none() && self.parked.is_none()
    }
    fn snapshot(&self) -> PromptState {
        PromptState {
            in_flight: self.in_flight.as_ref().map(|it| it.prompt.delivery),
            retrying: self.retrying.as_ref().map(|it| it.delivery),
            awaiting_start: self.awaiting_start.as_ref().map(|it| it.delivery),
            followup: self.followup.as_ref().map(|it| it.delivery),
            first: self.first.as_ref().map(|it| it.delivery),
            parked: self.parked.as_ref().map(|it| it.delivery),
            last_outcome: self.last_outcome.clone(),
            outcomes: self.outcomes.clone(),
        }
    }
    fn to_kept(&self) -> KeptPrompts {
        KeptPrompts {
            in_flight: self.in_flight.as_ref().map(|it| &it.prompt).or(self.retrying.as_ref()).map(Parked::kept),
            awaiting_start: self.awaiting_start.as_ref().map(|it| KeptDelivery { delivery: it.delivery, is_slash: it.is_slash, deadline: Some(it.deadline.clone()) }),
            followup: self.followup.as_ref().map(|it| KeptDelivery { delivery: it.delivery, is_slash: false, deadline: None }),
            first: self.first.as_ref().map(Parked::kept),
            parked: self.parked.as_ref().map(Parked::kept),
        }
    }
    fn next_deadline(&self, model: &Model, agent: AgentId, now: Now) -> Option<Moment> {
        if self.reconsider {
            return Some(now.mono);
        }
        let awaiting = self.awaiting_start.as_ref().and_then(|aw| (aw.deadline.mono > now.mono || can_settle_never_began(model, agent, now)).then_some(aw.deadline.mono));
        [awaiting, self.retrying.as_ref().map(|it| it.deadline.mono), self.first.as_ref().map(|it| it.deadline.mono), self.parked.as_ref().map(|it| it.deadline.mono)].into_iter().flatten().min()
    }
}

/// Inspects an agent's current prompt queue state.
pub fn prompt_state(model: &Model, agent: AgentId) -> PromptState {
    model[Pi].prompts.get(&agent).map_or_else(PromptState::default, AgentPrompts::snapshot)
}

fn prompt_key(agent: AgentId, delivery: Positive) -> String {
    format!("pi:prompt:{agent}:{}", delivery.get())
}

fn bridge_key(agent: AgentId, kind: &str, nonce: &str) -> String {
    format!("pi:{kind}:{agent}:{nonce}")
}

/// Mirrors live prompt obligations for `agent` into the persisted `pi_prompts` table.
fn sync_kept(cx: &mut Cx<'_>, agent: AgentId) {
    let kept = cx.model[Pi].prompts.get(&agent).map(AgentPrompts::to_kept).unwrap_or_default();
    if kept.is_empty() {
        cx.model[Pi].kept_prompts.remove(&agent);
    } else {
        cx.model[Pi].kept_prompts.insert(agent, kept);
    }
    cx.lasts();
}

/// Restores durable prompt obligations from `"pi_prompts"` on core startup.
pub(super) fn start(cx: &mut Cx<'_>) {
    let saved: Vec<_> = cx.model[Pi].kept_prompts.iter().map(|(a, k)| (*a, k.clone())).collect();
    for (agent, kept) in saved {
        if !activity::is_there(cx.model, agent) || is_exited(cx.model, agent) {
            cx.model[Pi].kept_prompts.remove(&agent);
            continue;
        }
        let restore = |p| Parked::restore(cx, agent, p);
        let entry = AgentPrompts {
            retrying: kept.in_flight.map(restore),
            awaiting_start: kept.awaiting_start.map(|aw| AwaitingStart {
                delivery: aw.delivery,
                key: prompt_key(agent, aw.delivery),
                is_slash: aw.is_slash,
                deadline: Deadline::restore(cx, aw.deadline, START_WAIT),
            }),
            followup: kept.followup.map(|fu| FollowUp { delivery: fu.delivery, key: prompt_key(agent, fu.delivery) }),
            first: kept.first.map(restore),
            parked: kept.parked.map(restore),
            ..AgentPrompts::default()
        };
        // Persist a missing or rebased expiry once, never renew it on another restart.
        let changed = Some(&entry.to_kept()) != cx.model[Pi].kept_prompts.get(&agent);
        cx.model[Pi].prompts.insert(agent, entry);
        if changed {
            sync_kept(cx, agent);
        }
    }
}

/// Checks whether the agent's active integration link supports `ability`.
pub(super) fn linked_with(model: &Model, agent: AgentId, ability: IntegrationAbility, missing_words: &str) -> Result<LinkId, Refusal> {
    let link = activity::link(model, agent).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "It hasn't connected to Deckhand yet."))?;
    let has = model.engine.links().find(|(id, _)| **id == link).and_then(|(_, l)| l.integration.as_ref()).is_some_and(|it| it.abilities.contains(&ability));
    if has { Ok(link) } else { Err(Refusal::new(ErrorCode::Unsupported, missing_words)) }
}

fn is_idle_for_slash(model: &Model, agent: AgentId, now: Now) -> bool {
    matches!(activity::does_behind(model, agent, now.wall), Some(ActivityState::Idle(_))) && !activity::asks_there(model, agent)
}

fn can_settle_never_began(model: &Model, agent: AgentId, now: Now) -> bool {
    is_idle_for_slash(model, agent, now)
}

fn is_working_only(model: &Model, agent: AgentId, now: Now) -> bool {
    matches!(activity::does_behind(model, agent, now.wall), Some(ActivityState::Working(_))) && !activity::asks_there(model, agent)
}

fn is_working_or_background(model: &Model, agent: AgentId, now: Now) -> bool {
    matches!(activity::does_behind(model, agent, now.wall), Some(ActivityState::Working(_) | ActivityState::WaitingOnBackground(_)))
}

fn is_exited(model: &Model, agent: AgentId) -> bool {
    matches!(activity::does(model, agent), Some((ActivityState::Exited(_), _)))
}

/// Sends or parks a prompt for a Pi agent (called by `Pi::act(..., Do::Prompt)`).
pub(super) fn act_prompt(cx: &mut Cx<'_>, agent: AgentId, text: Text) -> Result<On<()>, Refusal> {
    enqueue(cx, agent, text, false, false).map(|(on, _)| on)
}

/// Delivers an agent's held startup prompt (`sessions.first`) ahead of any later parked prompt.
pub(super) fn act_first_prompt(cx: &mut Cx<'_>, agent: AgentId, text: Text) -> Result<On<()>, Refusal> {
    enqueue(cx, agent, text, true, true).map(|(on, _)| on)
}

/// Enqueues a prompt for a Pi agent, allowing parking even before the integration has connected
/// (used for startup prompts and tests of boot/parked-slash ordering).
pub fn park_prompt(cx: &mut Cx<'_>, agent: AgentId, text: Text) -> Result<(On<()>, Positive), Refusal> {
    enqueue(cx, agent, text, true, false)
}

fn enqueue(cx: &mut Cx<'_>, agent: AgentId, text: Text, allow_boot_park: bool, is_first: bool) -> Result<(On<()>, Positive), Refusal> {
    if text.as_str().trim().is_empty() {
        return Err(Refusal::new(ErrorCode::BadArguments, "Prompt text is required."));
    }
    if !activity::is_there(cx.model, agent) || is_exited(cx.model, agent) {
        return Err(Refusal::new(ErrorCode::Gone, "The agent has exited."));
    }
    if activity::asks_there(cx.model, agent) {
        return Err(Refusal::new(ErrorCode::NotNow, "The agent is waiting on a user dialog."));
    }
    let current = cx.model[Pi].prompts.get(&agent).cloned().unwrap_or_default();
    if is_first {
        if current.first.is_some() {
            return Err(Refusal::new(ErrorCode::Busy, "A startup prompt is already queued for this agent."));
        }
    } else if current.parked.is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "A prompt is already queued for this agent."));
    }

    let is_slash = text.as_str().starts_with('/');
    let busy_queue = current.in_flight.is_some() || current.retrying.is_some() || current.awaiting_start.is_some() || current.followup.is_some();
    let blocked_by_first = !is_first && (current.first.is_some() || harness::first_pending(cx.model, agent));
    let working_or_bg = is_working_or_background(cx.model, agent, cx.now());
    let link = activity::link(cx.model, agent);

    // Direct `act_prompt` slash commands while busy (working / prompt in flight) are refused unless
    // waiting out background work or parked through `park_prompt`.
    if is_slash && !allow_boot_park && (busy_queue || blocked_by_first || is_working_only(cx.model, agent, cx.now())) {
        return Err(Refusal::new(ErrorCode::NotNow, "Slash commands can only be sent when the agent is idle."));
    }

    let must_park = link.is_none() || busy_queue || blocked_by_first || (is_slash && working_or_bg);
    if must_park {
        if link.is_none() && !allow_boot_park {
            return Err(Refusal::new(ErrorCode::NotNow, "It hasn't connected to Deckhand yet."));
        }
        let delivery = harness::next_delivery(cx, agent)?;
        let key = prompt_key(agent, delivery);
        let deadline = Deadline::after(cx, BOOT_WAIT);
        let mut entry = cx.model[Pi].prompts.get(&agent).cloned().unwrap_or_default();
        let slot = Parked { delivery, key: key.clone(), text, is_slash, deadline };
        if is_first {
            entry.first = Some(slot);
        } else {
            entry.parked = Some(slot);
        }
        cx.model[Pi].prompts.insert(agent, entry);
        sync_kept(cx, agent);
        return Ok((on::end_of::<()>(&key, PROMPT_WAIT), delivery));
    }

    let link = linked_with(cx.model, agent, IntegrationAbility::Prompt, "This Pi integration doesn't support prompts.")?;
    let delivery = harness::next_delivery(cx, agent)?;
    let key = prompt_key(agent, delivery);
    let prompt = Parked { delivery, key: key.clone(), text, is_slash, deadline: Deadline::after(cx, BOOT_WAIT) };
    dispatch_prompt(cx, agent, link, prompt)?;
    Ok((on::end_of::<()>(&key, PROMPT_WAIT), delivery))
}

fn dispatch_prompt(cx: &mut Cx<'_>, agent: AgentId, link: LinkId, prompt: Parked) -> Result<(), Refusal> {
    let was_working = is_working_only(cx.model, agent, cx.now());
    let delivery = prompt.delivery;
    let call = CallWhat::Prompt(GivePrompt { delivery, text: prompt.text.clone(), wake: true, steer: false, expands: prompt.is_slash, images: None, from: None });
    cx.begin(on::call(Some(link), call), PromptSent { agent, delivery, link })?;
    let mut entry = cx.model[Pi].prompts.get(&agent).cloned().unwrap_or_default();
    entry.in_flight = Some(InFlight { prompt, was_working, old_turn_ended: false, turn_began: false, link });
    cx.model[Pi].prompts.insert(agent, entry);
    sync_kept(cx, agent);
    Ok(())
}

/// Settles one prompt exactly once: updates outcome log, syncs kept state, completes `on::end_of`,
/// notifies waiting parent owner on failure/`NeverBegan`, and emits `News::PromptSettled`.
fn settle(cx: &mut Cx<'_>, agent: AgentId, delivery: Positive, key: &str, outcome: PromptOutcome) {
    if let Some(entry) = cx.model[Pi].prompts.change(&agent) {
        entry.outcome_seq = entry.outcome_seq.saturating_add(1);
        let seq = entry.outcome_seq;
        entry.last_outcome = Some((delivery, outcome.clone()));
        entry.outcomes.push((seq, delivery, outcome.clone()));
        if entry.outcomes.len() > OUTCOMES_HISTORY_MAX {
            let extra = entry.outcomes.len() - OUTCOMES_HISTORY_MAX;
            entry.outcomes.drain(..extra);
        }
    } else if activity::is_there(cx.model, agent) {
        cx.model[Pi].prompts.insert(agent, AgentPrompts { last_outcome: Some((delivery, outcome.clone())), outcome_seq: 1, outcomes: vec![(1, delivery, outcome.clone())], ..AgentPrompts::default() });
    }
    sync_kept(cx, agent);

    let result = match &outcome {
        PromptOutcome::Ran => Ok(()),
        PromptOutcome::Refused(why) => Err(why.clone()),
        PromptOutcome::NeverBegan => Err(Refusal::new(ErrorCode::Timeout, "The prompt did not start a turn.")),
    };
    cx.end_of(&key, &result);

    match &outcome {
        PromptOutcome::Ran => {}
        PromptOutcome::Refused(_) => activity::prompt_failed(cx, agent, "The prompt was refused."),
        PromptOutcome::NeverBegan => activity::prompt_failed(cx, agent, "The prompt did not start a turn."),
    }

    cx.tell(News::PromptSettled { agent, delivery, outcome });
}

/// Removes and settles any expired `retrying`, `first`, or `parked` prompts BEFORE any flush.
fn expire_queued(cx: &mut Cx<'_>, agent: AgentId, now: Moment) {
    let mut expired = Vec::new();
    if let Some(row) = cx.model[Pi].prompts.change(&agent) {
        if let Some(p) = row.retrying.take_if(|p| p.deadline.mono <= now) {
            expired.push((p.delivery, p.key));
        }
        if let Some(p) = row.first.take_if(|p| p.deadline.mono <= now) {
            expired.push((p.delivery, p.key));
        }
        if let Some(p) = row.parked.take_if(|p| p.deadline.mono <= now) {
            expired.push((p.delivery, p.key));
        }
    }
    for (delivery, key) in expired {
        settle(cx, agent, delivery, &key, PromptOutcome::Refused(Refusal::new(ErrorCode::Timeout, "The agent didn't become ready for this prompt in time.")));
    }
}

/// Settles an already-expired `awaiting_start` once blockers have cleared.
fn try_settle_expired_awaiting(cx: &mut Cx<'_>, agent: AgentId) {
    let now = cx.now();
    if !can_settle_never_began(cx.model, agent, now) {
        return;
    }
    let expired_awaiting = cx.model[Pi].prompts.change(&agent).and_then(|row| row.awaiting_start.take_if(|aw| aw.deadline.mono <= now.mono));
    if let Some(aw) = expired_awaiting {
        settle(cx, agent, aw.delivery, &aw.key, PromptOutcome::NeverBegan);
    }
}

/// Only after a report's ordered facts have been folded may work settle or leave.
fn reconcile(cx: &mut Cx<'_>, agent: AgentId) {
    let Some(entry) = cx.model[Pi].prompts.change(&agent) else { return };
    entry.reconsider = false;
    expire_queued(cx, agent, cx.now().mono);
    try_settle_expired_awaiting(cx, agent);
    try_flush(cx, agent);
}

fn try_flush(cx: &mut Cx<'_>, agent: AgentId) {
    let now = cx.now();
    let Some(entry) = cx.model[Pi].prompts.get(&agent).cloned() else {
        return;
    };
    if entry.in_flight.is_some() || entry.awaiting_start.is_some() || entry.followup.is_some() {
        return;
    }

    enum Slot {
        Retrying,
        First,
        Parked,
    }
    let (slot, mut queued) = if let Some(r) = entry.retrying {
        (Slot::Retrying, r)
    } else if let Some(f) = entry.first {
        (Slot::First, f)
    } else if let Some(p) = entry.parked {
        // Never allow a parked prompt to overtake an undelivered `sessions.first` prompt.
        if harness::first_pending(cx.model, agent) {
            return;
        }
        (Slot::Parked, p)
    } else {
        return;
    };

    if !activity::is_there(cx.model, agent) || is_exited(cx.model, agent) {
        let removed = cx.model[Pi].prompts.change(&agent).and_then(|row| match slot {
            Slot::Retrying => row.retrying.take(),
            Slot::First => row.first.take(),
            Slot::Parked => row.parked.take(),
        });
        if let Some(p) = removed {
            settle(cx, agent, p.delivery, &p.key, PromptOutcome::Refused(Refusal::new(ErrorCode::Gone, "The agent has exited.")));
        }
        return;
    }
    if activity::asks_there(cx.model, agent) {
        return;
    }
    let Ok(link) = linked_with(cx.model, agent, IntegrationAbility::Prompt, "This Pi integration doesn't support prompts.") else {
        return;
    };

    let can_send = if queued.is_slash {
        // A parked slash command waits out background work AND active turns.
        is_idle_for_slash(cx.model, agent, now)
    } else {
        !activity::asks_there(cx.model, agent) && (is_idle_for_slash(cx.model, agent, now) || is_working_or_background(cx.model, agent, now))
    };
    if !can_send {
        return;
    }

    if !matches!(slot, Slot::Retrying) {
        queued.deadline = Deadline::after(cx, BOOT_WAIT);
    }
    if let Some(row) = cx.model[Pi].prompts.change(&agent) {
        match slot {
            Slot::Retrying => row.retrying = None,
            Slot::First => row.first = None,
            Slot::Parked => row.parked = None,
        }
    }
    let (delivery, key) = (queued.delivery, queued.key.clone());
    if let Err(why) = dispatch_prompt(cx, agent, link, queued) {
        settle(cx, agent, delivery, &key, PromptOutcome::Refused(why));
    }
}

/// Bridge answered `CallWhat::Prompt`.
#[derive(Debug, Clone, PartialEq)]
struct PromptSent {
    agent: AgentId,
    link: LinkId,
    delivery: Positive,
}
impl Step for PromptSent {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        let agent = self.agent;
        let Some(row) = cx.model[Pi].prompts.change(&agent) else { return Ok(Done {}.into()) };
        let Some(sent) = row.in_flight.take_if(|it| it.prompt.delivery == self.delivery && it.link == self.link) else {
            return Ok(Done {}.into());
        };
        let Parked { delivery, key, is_slash, .. } = sent.prompt;
        match came {
            Err(why) if why.code() == ErrorCode::AlreadyDone => settle(cx, agent, delivery, &key, PromptOutcome::Ran),
            Err(why) => settle(cx, agent, delivery, &key, PromptOutcome::Refused(why)),
            Ok(Done {}) if sent.turn_began => settle(cx, agent, delivery, &key, PromptOutcome::Ran),
            Ok(Done {}) => {
                let awaits = !sent.was_working || sent.old_turn_ended || is_idle_for_slash(cx.model, agent, cx.now());
                let deadline = Deadline::after(cx, START_WAIT);
                let row = cx.model[Pi].prompts.change(&agent).expect("just seen");
                if awaits {
                    row.awaiting_start = Some(AwaitingStart { delivery, key, is_slash, deadline });
                } else {
                    row.followup = Some(FollowUp { delivery, key });
                }
                sync_kept(cx, agent);
            }
        }
        reconcile(cx, self.agent);
        Ok(Done {}.into())
    }
}
impl Unasked for PromptSent {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Pi].prompts.get(&self.agent).is_some_and(|entry| entry.in_flight.as_ref().is_some_and(|it| it.prompt.delivery == self.delivery && it.link == self.link))
    }
}

/// Bridge call for `Interrupt` or `Reload`.
#[derive(Debug, Clone, PartialEq)]
struct BridgeDone {
    agent: AgentId,
    key: String,
    reload: Option<extension::Reload>,
}
impl Step for BridgeDone {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        if cx.model[Pi].reloading.get(&self.agent) == Some(&self.key) {
            cx.model[Pi].reloading.remove(&self.agent);
            if came.is_ok()
                && let Some(reload) = self.reload
            {
                reload.applied(cx, self.agent);
            }
        }
        let res = came.map(|Done {}| ());
        cx.end_of(&self.key, &res);
        Ok(Done {}.into())
    }
}
impl Unasked for BridgeDone {
    fn still(&self, cx: &Cx<'_>) -> bool {
        activity::is_there(cx.model, self.agent)
    }
}

pub(super) fn act_interrupt(cx: &mut Cx<'_>, agent: AgentId) -> Result<On<()>, Refusal> {
    let link = linked_with(cx.model, agent, IntegrationAbility::Interrupt, "This Pi integration doesn't support interrupting turns.")?;
    let nonce = cx.nonce();
    let key = bridge_key(agent, "interrupt", &nonce);
    cx.begin(on::call(Some(link), CallWhat::Interrupt(InterruptTurn {})), BridgeDone { agent, key: key.clone(), reload: None })?;
    Ok(on::end_of::<()>(&key, BRIDGE_CALL_WAIT))
}

pub(super) fn act_reload(cx: &mut Cx<'_>, agent: AgentId) -> Result<On<()>, Refusal> {
    let link = linked_with(cx.model, agent, IntegrationAbility::Reload, "This Pi integration doesn't support live reload.")?;
    if !is_idle_for_slash(cx.model, agent, cx.now()) {
        return Err(Refusal::new(ErrorCode::NotNow, "Pi is busy: reload once it is idle."));
    }
    let nonce = cx.nonce();
    let key = bridge_key(agent, "reload", &nonce);
    let reload = extension::Reload::sent(cx.model, agent, link);
    cx.begin(on::call(Some(link), CallWhat::Reload(ReloadSettings {})), BridgeDone { agent, key: key.clone(), reload })?;
    cx.model[Pi].reloading.insert(agent, key.clone());
    Ok(on::end_of::<()>(&key, BRIDGE_CALL_WAIT))
}

// ---- reacting to Activity news & deadlines

pub(super) fn on_saw(cx: &mut Cx<'_>, agent: AgentId, seen: &Seen) {
    let mut ran: Vec<(Positive, String)> = Vec::new();
    let mut kept_changed = false;

    // Process facts in exact report order so `[TurnEnded, TurnBegan]` and `[TurnBegan, TurnEnded]`
    // update `in_flight`, `followup`, and `awaiting_start` accurately.
    for fact in &seen.facts {
        let is_turn_end = matches!(fact, Fact::TurnEnded(_)) || matches!(fact, Fact::Now(now) if !now.turn);
        let is_turn_begin = matches!(fact, Fact::TurnBegan(_)) || matches!(fact, Fact::Now(now) if now.turn);

        if is_turn_end {
            let deadline = Deadline::after(cx, START_WAIT);
            if let Some(row) = cx.model[Pi].prompts.change(&agent) {
                if let Some(in_flight) = &mut row.in_flight
                    && in_flight.was_working
                {
                    in_flight.old_turn_ended = true;
                }
                if let Some(fu) = row.followup.take() {
                    row.awaiting_start = Some(AwaitingStart { delivery: fu.delivery, key: fu.key, is_slash: false, deadline });
                    kept_changed = true;
                }
            }
        }

        if is_turn_begin && let Some(row) = cx.model[Pi].prompts.change(&agent) {
            if let Some(in_flight) = &mut row.in_flight
                && (!in_flight.was_working || in_flight.old_turn_ended)
            {
                in_flight.turn_began = true;
            }
            if let Some(aw) = row.awaiting_start.take() {
                ran.push((aw.delivery, aw.key));
            }
        }
    }

    if kept_changed && ran.is_empty() {
        sync_kept(cx, agent);
    }
    for (delivery, key) in ran {
        settle(cx, agent, delivery, &key, PromptOutcome::Ran);
    }

    reconcile(cx, agent);
}

pub(super) fn on_activity_changed(cx: &mut Cx<'_>, agent: AgentId, to: &ActivityState) {
    if matches!(to, ActivityState::Exited(_)) {
        fail_all(cx, agent, &Refusal::new(ErrorCode::Gone, "The agent exited before the prompt ran."));
    } else if let Some(entry) = cx.model[Pi].prompts.change(&agent) {
        // Changed can precede Saw in the same report. For changes without a report, due takes care of it.
        entry.reconsider = !entry.is_empty();
    }
}

pub(super) fn on_disconnect(cx: &mut Cx<'_>, link: LinkId) {
    let agents: Vec<_> = cx.model[Pi].prompts.iter().filter_map(|(agent, row)| row.in_flight.as_ref().filter(|it| it.link == link).map(|_| *agent)).collect();
    for agent in agents {
        let entry = cx.model[Pi].prompts.change(&agent).expect("found above");
        entry.retrying = entry.in_flight.take().map(|it| it.prompt);
        // Both slots have the same durable representation.
        reconcile(cx, agent);
    }
}

pub(super) fn on_apart(cx: &mut Cx<'_>, agent: AgentId) {
    fail_all(cx, agent, &Refusal::new(ErrorCode::Cancelled, "Another conversation started in this agent."));
}

pub(super) fn on_gone(cx: &mut Cx<'_>, agent: AgentId) {
    fail_all(cx, agent, &Refusal::new(ErrorCode::Gone, "The agent is gone."));
    cx.model[Pi].prompts.remove(&agent);
    cx.model[Pi].kept_prompts.remove(&agent);
}

fn fail_all(cx: &mut Cx<'_>, agent: AgentId, why: &Refusal) {
    let Some(mut entry) = cx.model[Pi].prompts.get(&agent).cloned() else {
        return;
    };
    let mut to_settle = Vec::new();
    if let Some(it) = entry.in_flight.take() {
        to_settle.push((it.prompt.delivery, it.prompt.key));
    }
    if let Some(it) = entry.retrying.take() {
        to_settle.push((it.delivery, it.key));
    }
    if let Some(it) = entry.awaiting_start.take() {
        to_settle.push((it.delivery, it.key));
    }
    if let Some(it) = entry.followup.take() {
        to_settle.push((it.delivery, it.key));
    }
    if let Some(it) = entry.first.take() {
        to_settle.push((it.delivery, it.key));
    }
    if let Some(it) = entry.parked.take() {
        to_settle.push((it.delivery, it.key));
    }
    if to_settle.is_empty() {
        return;
    }
    if entry.is_empty() && entry.last_outcome.is_none() {
        cx.model[Pi].prompts.remove(&agent);
    } else {
        cx.model[Pi].prompts.insert(agent, entry);
    }
    sync_kept(cx, agent);
    for (delivery, key) in to_settle {
        settle(cx, agent, delivery, &key, PromptOutcome::Refused(why.clone()));
    }
}

pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    model[Pi].prompts.iter().filter_map(|(agent, entry)| entry.next_deadline(model, *agent, now)).min()
}

pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    let agents: Vec<AgentId> = cx.model[Pi].prompts.iter().filter(|(agent, entry)| entry.next_deadline(cx.model, **agent, now).is_some_and(|at| at <= now.mono)).map(|(agent, _)| *agent).collect();

    for agent in agents {
        reconcile(cx, agent);
    }
}

pub(super) fn check(model: &Model) {
    for (agent, kept) in model[Pi].kept_prompts.iter() {
        assert!(activity::is_there(model, *agent), "pi prompt obligations kept for unknown agent {agent}");
        assert!(!kept.is_empty(), "empty pi_prompts row kept for {agent}");
    }
    for (agent, entry) in model[Pi].prompts.iter() {
        assert!(activity::is_there(model, *agent), "pi prompt state kept for unknown agent {agent}");
        let expected_kept = entry.to_kept();
        let actual_kept = model[Pi].kept_prompts.get(agent).cloned().unwrap_or_default();
        assert_eq!(actual_kept, expected_kept, "pi_prompts out of sync with live prompt state for {agent}");
        let max_delivery = harness::last_delivery(model, *agent).get();
        let active: Vec<u64> = [
            entry.in_flight.as_ref().map(|it| u64::from(it.prompt.delivery.get())),
            entry.retrying.as_ref().map(|it| u64::from(it.delivery.get())),
            entry.awaiting_start.as_ref().map(|it| u64::from(it.delivery.get())),
            entry.followup.as_ref().map(|it| u64::from(it.delivery.get())),
            entry.first.as_ref().map(|it| u64::from(it.delivery.get())),
            entry.parked.as_ref().map(|it| u64::from(it.delivery.get())),
        ]
        .into_iter()
        .flatten()
        .collect();
        for &d in &active {
            assert!(d <= max_delivery, "prompt delivery {d} exceeds counter {max_delivery} for {agent}");
        }
        // No two active slots may hold the same delivery id.
        let unique: std::collections::BTreeSet<u64> = active.iter().copied().collect();
        assert_eq!(unique.len(), active.len(), "duplicate delivery id in pi prompt slots for {agent}");
        // At most one of awaiting_start and followup is active at a time.
        assert!(!(entry.awaiting_start.is_some() && entry.followup.is_some()), "pi agent {agent} cannot both await start and hold a followup");
        // At most one of in_flight and retrying is active at a time.
        assert!(!(entry.in_flight.is_some() && entry.retrying.is_some()), "pi agent {agent} cannot both be in_flight and retrying");
        // An in-flight slash command cannot coexist with was_working.
        if let Some(in_flight) = &entry.in_flight {
            assert!(!(in_flight.prompt.is_slash && in_flight.was_working), "slash command dispatched while working for {agent}");
        }
    }
}
