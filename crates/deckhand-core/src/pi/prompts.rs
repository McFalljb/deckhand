//! Pi prompt delivery, readiness, slash-command parking, follow-up tracking, and bridge calls
//! (`Interrupt`, `Reload`).
//!
//! Core invariants:
//! - A link is not readiness: no prompt leaves until the integration has reported `Fact::Now`
//!   (`activity::link` is `Some`).
//! - The first prompt goes before later ones; prompts serialize cleanly.
//! - Each prompt settles in **exactly one** way: `Ran`, `Refused`, or `NeverBegan`.
//! - Turn outcomes come from `agent.report`, never guessed from time; a slash command or prompt
//!   that starts no turn settles as `NeverBegan` after `START_WAIT` and ends waiting cleanly.
//! - A parked slash command waits out background work (`WaitingOnBackground`) and open dialogs.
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
    number::{Count, Positive},
    text::Text,
};

use crate::{
    activity,
    engine::{Cx, LinkId, Now, On, Outcome, Step, Unasked, on},
    model::Model,
};

use super::{News, Pi};

/// How long an accepted idle prompt waits for `TurnBegan` before settling as `NeverBegan`
/// (e.g. a slash command that starts no turn).
pub const START_WAIT: Duration = Duration::from_secs(5);
/// How long a parked prompt waits for the integration to become ready.
pub const BOOT_WAIT: Duration = Duration::from_secs(30);
/// Upper bound on waiting for a prompt operation from `Harness::act`.
const PROMPT_WAIT: Duration = Duration::from_secs(60);
/// Upper bound on a direct bridge call (`Interrupt`, `Reload`).
const BRIDGE_CALL_WAIT: Duration = Duration::from_secs(12);

/// The single terminal outcome of a Pi prompt.
#[derive(Debug, Clone, PartialEq)]
pub enum PromptOutcome {
    /// A turn began for this prompt (reported via `agent.report`).
    Ran,
    /// Refused by the bridge, timed out waiting for readiness, or ended by conversation/agent loss.
    Refused(Refusal),
    /// Bridge accepted the prompt while idle, and no turn began within `START_WAIT`
    /// (for example a slash command that performs a local action without starting a turn).
    NeverBegan,
}

/// Public snapshot of an agent's Pi prompt pipeline.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct PromptState {
    pub in_flight: Option<Positive>,
    pub awaiting_start: Option<Positive>,
    pub followup: Option<Positive>,
    pub parked: Option<Positive>,
    pub last_outcome: Option<(Positive, PromptOutcome)>,
}

#[derive(Debug, Clone, PartialEq)]
struct InFlight {
    delivery: Positive,
    key: String,
    is_slash: bool,
    was_working: bool,
    old_turn_ended: bool,
    link: LinkId,
}

#[derive(Debug, Clone, PartialEq)]
struct AwaitingStart {
    delivery: Positive,
    key: String,
    is_slash: bool,
    deadline: Moment,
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
    deadline: Moment,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(super) struct AgentPrompts {
    in_flight: Option<InFlight>,
    awaiting_start: Option<AwaitingStart>,
    followup: Option<FollowUp>,
    parked: Option<Parked>,
    last_outcome: Option<(Positive, PromptOutcome)>,
}

impl AgentPrompts {
    fn is_empty(&self) -> bool {
        self.in_flight.is_none() && self.awaiting_start.is_none() && self.followup.is_none() && self.parked.is_none()
    }
    fn snapshot(&self) -> PromptState {
        PromptState {
            in_flight: self.in_flight.as_ref().map(|it| it.delivery),
            awaiting_start: self.awaiting_start.as_ref().map(|it| it.delivery),
            followup: self.followup.as_ref().map(|it| it.delivery),
            parked: self.parked.as_ref().map(|it| it.delivery),
            last_outcome: self.last_outcome.clone(),
        }
    }
    fn next_deadline(&self) -> Option<Moment> {
        [self.awaiting_start.as_ref().map(|it| it.deadline), self.parked.as_ref().map(|it| it.deadline)].into_iter().flatten().min()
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

/// Allocates the next strictly increasing delivery number for `agent`, persisted across restarts.
fn next_delivery(cx: &mut Cx<'_>, agent: AgentId) -> Positive {
    let prev = cx.model[Pi].deliveries.get(&agent).copied().unwrap_or_default();
    let next = prev.plus(1);
    cx.model[Pi].deliveries.insert(agent, next);
    cx.lasts();
    let raw = u32::try_from(next.get()).unwrap_or(u32::MAX);
    Positive::new(raw).expect("prev + 1 >= 1")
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
    enqueue(cx, agent, text, false).map(|(on, _)| on)
}

/// Enqueues a prompt for a Pi agent, allowing parking even before the integration has connected
/// (used for startup prompts and tests of boot/parked-slash ordering).
pub fn park_prompt(cx: &mut Cx<'_>, agent: AgentId, text: Text) -> Result<(On<()>, Positive), Refusal> {
    enqueue(cx, agent, text, true)
}

fn enqueue(cx: &mut Cx<'_>, agent: AgentId, text: Text, allow_boot_park: bool) -> Result<(On<()>, Positive), Refusal> {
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
    if current.parked.is_some() {
        return Err(Refusal::new(ErrorCode::Busy, "A prompt is already queued for this agent."));
    }

    let is_slash = text.as_str().starts_with('/');
    let busy_queue = current.in_flight.is_some() || current.awaiting_start.is_some() || current.followup.is_some();
    let working_or_bg = is_working_or_background(cx.model, agent, cx.now());
    let link = activity::link(cx.model, agent);

    // Direct `act_prompt` slash commands while busy (working / prompt in flight) are refused unless
    // waiting out background work or parked through `park_prompt`.
    if is_slash && !allow_boot_park && (busy_queue || is_working_only(cx.model, agent, cx.now())) {
        return Err(Refusal::new(ErrorCode::NotNow, "Slash commands can only be sent when the agent is idle."));
    }

    let delivery = next_delivery(cx, agent);
    let key = prompt_key(agent, delivery);

    // Park if not yet linked (booting), if an earlier prompt is in flight / awaiting start,
    // or if a slash command must wait out background work / turn.
    let must_park = link.is_none() || busy_queue || (is_slash && working_or_bg);
    if must_park {
        if link.is_none() && !allow_boot_park {
            return Err(Refusal::new(ErrorCode::NotNow, "It hasn't connected to Deckhand yet."));
        }
        let deadline = cx.now().mono.after(BOOT_WAIT);
        let mut entry = cx.model[Pi].prompts.get(&agent).cloned().unwrap_or_default();
        entry.parked = Some(Parked { delivery, key: key.clone(), text, is_slash, deadline });
        cx.model[Pi].prompts.insert(agent, entry);
        return Ok((on::end_of::<()>(&key, PROMPT_WAIT), delivery));
    }

    let link = linked_with(cx.model, agent, IntegrationAbility::Prompt, "This Pi integration doesn't support prompts.")?;
    let was_working = is_working_only(cx.model, agent, cx.now());
    dispatch_prompt(cx, agent, link, delivery, key.clone(), text, is_slash, was_working)?;
    Ok((on::end_of::<()>(&key, PROMPT_WAIT), delivery))
}

#[allow(clippy::too_many_arguments, reason = "explicit fields keep dispatch call sites clear")]
fn dispatch_prompt(cx: &mut Cx<'_>, agent: AgentId, link: LinkId, delivery: Positive, key: String, text: Text, is_slash: bool, was_working: bool) -> Result<(), Refusal> {
    let call = CallWhat::Prompt(GivePrompt { delivery, text, wake: true, steer: false, expands: is_slash, images: None, from: None });
    cx.begin(on::call(Some(link), call), PromptSent { agent, delivery })?;
    let mut entry = cx.model[Pi].prompts.get(&agent).cloned().unwrap_or_default();
    entry.in_flight = Some(InFlight { delivery, key, is_slash, was_working, old_turn_ended: false, link });
    cx.model[Pi].prompts.insert(agent, entry);
    Ok(())
}

/// Settles one prompt exactly once: emits `News::PromptSettled` and completes `on::end_of`.
fn settle(cx: &mut Cx<'_>, agent: AgentId, delivery: Positive, key: &str, outcome: PromptOutcome) {
    if let Some(entry) = cx.model[Pi].prompts.change(&agent) {
        entry.last_outcome = Some((delivery, outcome.clone()));
    } else if activity::is_there(cx.model, agent) {
        cx.model[Pi].prompts.insert(agent, AgentPrompts { last_outcome: Some((delivery, outcome.clone())), ..AgentPrompts::default() });
    }
    let result = match &outcome {
        PromptOutcome::Ran | PromptOutcome::NeverBegan => Ok(()),
        PromptOutcome::Refused(why) => Err(why.clone()),
    };
    cx.end_of(&key, &result);
    cx.tell(News::PromptSettled { agent, delivery, outcome });
}

/// Reconsiders a parked prompt whenever readiness, turn state, or an earlier prompt's outcome changes.
fn try_flush(cx: &mut Cx<'_>, agent: AgentId) {
    let Some(entry) = cx.model[Pi].prompts.get(&agent).cloned() else {
        return;
    };
    if entry.in_flight.is_some() || entry.awaiting_start.is_some() || entry.followup.is_some() {
        return;
    }
    let Some(parked) = entry.parked else {
        return;
    };
    if !activity::is_there(cx.model, agent) || is_exited(cx.model, agent) {
        clear_parked_with(cx, agent, Refusal::new(ErrorCode::Gone, "The agent has exited."));
        return;
    }
    if activity::asks_there(cx.model, agent) {
        return;
    }
    let Ok(link) = linked_with(cx.model, agent, IntegrationAbility::Prompt, "This Pi integration doesn't support prompts.") else {
        return;
    };

    let now = cx.now();
    let can_send = if parked.is_slash {
        // A parked slash command waits out background work AND active turns.
        is_idle_for_slash(cx.model, agent, now)
    } else {
        is_idle_for_slash(cx.model, agent, now) || is_working_only(cx.model, agent, now)
    };
    if !can_send {
        return;
    }

    let was_working = is_working_only(cx.model, agent, now);
    if let Some(row) = cx.model[Pi].prompts.change(&agent) {
        row.parked = None;
    }
    if let Err(why) = dispatch_prompt(cx, agent, link, parked.delivery, parked.key.clone(), parked.text, parked.is_slash, was_working) {
        settle(cx, agent, parked.delivery, &parked.key, PromptOutcome::Refused(why));
    }
}

fn clear_parked_with(cx: &mut Cx<'_>, agent: AgentId, why: Refusal) {
    let parked = cx.model[Pi].prompts.change(&agent).and_then(|entry| entry.parked.take());
    if let Some(p) = parked {
        settle(cx, agent, p.delivery, &p.key, PromptOutcome::Refused(why));
    }
}

/// Bridge answered `CallWhat::Prompt`.
#[derive(Debug, Clone, PartialEq)]
struct PromptSent {
    agent: AgentId,
    delivery: Positive,
}
impl Step for PromptSent {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        let Some(entry) = cx.model[Pi].prompts.get(&self.agent).cloned() else {
            return Ok(Done {}.into());
        };
        let Some(in_flight) = entry.in_flight.filter(|it| it.delivery == self.delivery) else {
            return Ok(Done {}.into());
        };
        if let Some(row) = cx.model[Pi].prompts.change(&self.agent) {
            row.in_flight = None;
        }
        match came {
            Err(why) => {
                settle(cx, self.agent, in_flight.delivery, &in_flight.key, PromptOutcome::Refused(why));
                // Critical invariant: reconsider any next parked prompt on refusal too,
                // even with no further status report.
                try_flush(cx, self.agent);
            }
            Ok(Done {}) => {
                let now = cx.now();
                let idle_now = is_idle_for_slash(cx.model, self.agent, now);
                if !in_flight.was_working || in_flight.old_turn_ended || idle_now {
                    // Wait for TurnBegan from agent.report (never guess turn outcome from time).
                    let deadline = now.mono.after(START_WAIT);
                    if let Some(row) = cx.model[Pi].prompts.change(&self.agent) {
                        row.awaiting_start = Some(AwaitingStart { delivery: in_flight.delivery, key: in_flight.key, is_slash: in_flight.is_slash, deadline });
                    }
                } else {
                    // Queued as follow-up while the old turn is still running.
                    if let Some(row) = cx.model[Pi].prompts.change(&self.agent) {
                        row.followup = Some(FollowUp { delivery: in_flight.delivery, key: in_flight.key });
                    }
                }
            }
        }
        Ok(Done {}.into())
    }
}
impl Unasked for PromptSent {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model[Pi].prompts.get(&self.agent).is_some_and(|entry| entry.in_flight.as_ref().is_some_and(|it| it.delivery == self.delivery))
    }
}

/// Bridge call for `Interrupt` or `Reload`.
#[derive(Debug, Clone, PartialEq)]
struct BridgeDone {
    agent: AgentId,
    key: String,
}
impl Step for BridgeDone {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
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
    cx.begin(on::call(Some(link), CallWhat::Interrupt(InterruptTurn {})), BridgeDone { agent, key: key.clone() })?;
    Ok(on::end_of::<()>(&key, BRIDGE_CALL_WAIT))
}

pub(super) fn act_reload(cx: &mut Cx<'_>, agent: AgentId) -> Result<On<()>, Refusal> {
    let link = linked_with(cx.model, agent, IntegrationAbility::Reload, "This Pi integration doesn't support live reload.")?;
    if !is_idle_for_slash(cx.model, agent, cx.now()) {
        return Err(Refusal::new(ErrorCode::NotNow, "Pi is busy: reload once it is idle."));
    }
    let nonce = cx.nonce();
    let key = bridge_key(agent, "reload", &nonce);
    cx.begin(on::call(Some(link), CallWhat::Reload(ReloadSettings {})), BridgeDone { agent, key: key.clone() })?;
    Ok(on::end_of::<()>(&key, BRIDGE_CALL_WAIT))
}

// ---- reacting to Activity news & deadlines

pub(super) fn on_saw(cx: &mut Cx<'_>, agent: AgentId, seen: &Seen) {
    let turn_began = seen.facts.iter().any(|f| matches!(f, Fact::TurnBegan(_)) || matches!(f, Fact::Now(now) if now.turn));
    let turn_ended = seen.facts.iter().any(|f| matches!(f, Fact::TurnEnded(_)) || matches!(f, Fact::Now(now) if !now.turn));

    if turn_ended {
        let deadline = cx.now().mono.after(START_WAIT);
        if let Some(row) = cx.model[Pi].prompts.change(&agent) {
            if let Some(in_flight) = &mut row.in_flight
                && in_flight.was_working
            {
                in_flight.old_turn_ended = true;
            }
            if let Some(fu) = row.followup.take() {
                row.awaiting_start = Some(AwaitingStart { delivery: fu.delivery, key: fu.key, is_slash: false, deadline });
            }
        }
    }

    if turn_began {
        let awaiting = cx.model[Pi].prompts.change(&agent).and_then(|row| row.awaiting_start.take());
        if let Some(aw) = awaiting {
            settle(cx, agent, aw.delivery, &aw.key, PromptOutcome::Ran);
        }
    }

    try_flush(cx, agent);
}

pub(super) fn on_activity_changed(cx: &mut Cx<'_>, agent: AgentId, to: &ActivityState) {
    match to {
        ActivityState::Exited(_) => {
            fail_all(cx, agent, &Refusal::new(ErrorCode::Gone, "The agent exited before the prompt ran."));
        }
        ActivityState::Working(_) => {
            let awaiting = cx.model[Pi].prompts.change(&agent).and_then(|row| row.awaiting_start.take());
            if let Some(aw) = awaiting {
                settle(cx, agent, aw.delivery, &aw.key, PromptOutcome::Ran);
            }
            try_flush(cx, agent);
        }
        ActivityState::Idle(_) => {
            try_flush(cx, agent);
        }
        _ => {}
    }
}

pub(super) fn on_apart(cx: &mut Cx<'_>, agent: AgentId) {
    fail_all(cx, agent, &Refusal::new(ErrorCode::Cancelled, "Another conversation started in this agent."));
}

pub(super) fn on_gone(cx: &mut Cx<'_>, agent: AgentId) {
    fail_all(cx, agent, &Refusal::new(ErrorCode::Gone, "The agent is gone."));
    cx.model[Pi].prompts.remove(&agent);
    cx.model[Pi].deliveries.remove(&agent);
}

fn fail_all(cx: &mut Cx<'_>, agent: AgentId, why: &Refusal) {
    let Some(mut entry) = cx.model[Pi].prompts.get(&agent).cloned() else {
        return;
    };
    let mut to_settle = Vec::new();
    if let Some(it) = entry.in_flight.take() {
        to_settle.push((it.delivery, it.key));
    }
    if let Some(it) = entry.awaiting_start.take() {
        to_settle.push((it.delivery, it.key));
    }
    if let Some(it) = entry.followup.take() {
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
    for (delivery, key) in to_settle {
        settle(cx, agent, delivery, &key, PromptOutcome::Refused(why.clone()));
    }
}

pub(super) fn next(model: &Model, _now: Now) -> Option<Moment> {
    model[Pi].prompts.iter().filter_map(|(_, entry)| entry.next_deadline()).min()
}

pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let agents: Vec<AgentId> = cx.model[Pi].prompts.iter().filter(|(_, entry)| entry.next_deadline().is_some_and(|at| at <= now)).map(|(agent, _)| *agent).collect();

    for agent in agents {
        let expired_awaiting = cx.model[Pi].prompts.change(&agent).and_then(|row| row.awaiting_start.take_if(|aw| aw.deadline <= now));
        if let Some(aw) = expired_awaiting {
            // A prompt/slash command that started no turn ends waiting cleanly.
            settle(cx, agent, aw.delivery, &aw.key, PromptOutcome::NeverBegan);
            try_flush(cx, agent);
        }
        let expired_parked = cx.model[Pi].prompts.change(&agent).and_then(|row| row.parked.take_if(|p| p.deadline <= now));
        if let Some(p) = expired_parked {
            settle(cx, agent, p.delivery, &p.key, PromptOutcome::Refused(Refusal::new(ErrorCode::Timeout, "The agent didn't become ready for this prompt in time.")));
        }
    }
}

pub(super) fn check(model: &Model) {
    for (agent, count) in model[Pi].deliveries.iter() {
        assert!(activity::is_there(model, *agent), "pi delivery counter kept for unknown agent {agent}");
        assert!(count.get() >= 1, "pi delivery counter for {agent} must be >= 1 once created");
    }
    for (agent, entry) in model[Pi].prompts.iter() {
        assert!(activity::is_there(model, *agent), "pi prompt state kept for unknown agent {agent}");
        let max_delivery = model[Pi].deliveries.get(agent).copied().unwrap_or(Count::default()).get();
        let active: Vec<u64> = [
            entry.in_flight.as_ref().map(|it| u64::from(it.delivery.get())),
            entry.awaiting_start.as_ref().map(|it| u64::from(it.delivery.get())),
            entry.followup.as_ref().map(|it| u64::from(it.delivery.get())),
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
        // An in-flight slash command cannot coexist with was_working.
        if let Some(in_flight) = &entry.in_flight {
            assert!(!(in_flight.is_slash && in_flight.was_working), "slash command dispatched while working for {agent}");
            let _ = in_flight.link;
        }
        if let Some(aw) = &entry.awaiting_start {
            let _ = aw.is_slash;
        }
    }
}
