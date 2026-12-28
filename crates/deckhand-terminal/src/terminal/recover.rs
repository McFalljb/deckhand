//! Session holder lifecycle, recovery schedule, and `holder.{replace,recover,restart}`.
//!
//! `Terminals` tracks the holder's lifecycle beside the wire link (`holder: Live<(), (Instance, u32)>`) so that:
//! - `holder.restart` cleanly asks an attached holder to end (`Goodbye(Leave::EndAll)`) without tripping unexpected-loss recovery;
//! - `holder.recover` acts only on a lost holder, refuses while connected or foreign, and preserves state on any refusal;
//! - `holder.replace` answers a foreign-build holder once (`stop: true` to replace, `stop: false` to continue without one).

#[cfg(test)]
mod tests;

use std::time::Duration;

use deckhand_holder_wire::{
    Instance, Moment,
    attach::Attached,
    message::{Leave, ToHolder},
};
use deckhand_protocol::{
    command::desk::{Done, HolderRecover, HolderReplace, HolderRestart},
    error::{ErrorCode, Refusal},
    view::HolderState,
};

use super::{Sole, Terminals};
use crate::{
    engine::{
        Cx, Handle, Outcome,
        io::{Effect, HolderControl},
    },
    model::Model,
};

/// Automatic recovery retry delays (v1 `HOLDER_AUTO_DELAYS`: 5 s, 30 s, 2 min, then every 10 min).
pub const AUTO_DELAYS: [Duration; 4] = [Duration::from_secs(5), Duration::from_secs(30), Duration::from_secs(120), Duration::from_secs(600)];
/// A holder that stays healthy this long resets the automatic recovery backoff (v1 `HOLDER_AUTO_STEADY`: 10 min).
pub const AUTO_STEADY: Duration = Duration::from_secs(600);

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum HolderLife {
    Connecting,
    Connected { instance: Instance, pid: i32, revision: u32, since: Moment },
    Restarting { instance: Instance, pid: i32, revision: u32 },
    Lost { was: Instance, pid: i32, revision: u32, recover_failed: bool, recovering: bool, stop_requested: bool },
    FromAnotherBuild { pid: i32, sessions: u32 },
    Replacing { pid: i32, sessions: u32 },
    WithoutHolder,
}

/// Pure automatic-recovery schedule for a lost holder that is proven dead.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct AutoSchedule {
    attempts: usize,
    next: Option<Moment>,
    ok_at: Option<Moment>,
}

impl AutoSchedule {
    /// Whether an automatic recovery attempt is due at `now` for a holder that is `proven_dead`.
    /// Never triggers when the holder is merely unreachable/hung (`!proven_dead`).
    pub fn due(&mut self, now: Moment, proven_dead: bool) -> bool {
        if !proven_dead {
            return false;
        }
        if let Some(ok_at) = self.ok_at
            && now.since(ok_at) >= AUTO_STEADY
        {
            *self = Self::default();
        }
        if self.attempts > 0 && self.next.is_some_and(|at| now < at) {
            return false;
        }
        let delay = AUTO_DELAYS[self.attempts.min(AUTO_DELAYS.len() - 1)];
        self.next = Some(now.after(delay));
        self.attempts += 1;
        true
    }

    pub fn recovered(&mut self, now: Moment) {
        self.ok_at = Some(now);
    }

    pub fn attempts(&self) -> usize {
        self.attempts
    }

    pub fn next_at(&self) -> Option<Moment> {
        self.next
    }
}

fn life(model: &Model) -> &HolderLife {
    model[Terminals].life.get(&()).unwrap_or(&HolderLife::Connecting)
}

pub(super) fn on_attached(cx: &mut Cx<'_>, it: &Attached) {
    let now = cx.now().mono;
    match cx.model[Terminals].life.get(&()).cloned() {
        Some(HolderLife::Lost { was, .. }) => {
            let mut sched = cx.model[Terminals].auto_recover.get(&()).copied().unwrap_or_default();
            sched.recovered(now);
            cx.model[Terminals].auto_recover.insert((), sched);
            if was == it.instance {
                cx.note("Session holder reconnected (same holder run).");
            } else {
                cx.note("Session holder recovered with a new holder run.");
            }
        }
        Some(HolderLife::Replacing { .. }) => {
            cx.note("Replacement session holder connected.");
        }
        _ => {}
    }
    cx.model[Terminals].life.insert((), HolderLife::Connected { instance: it.instance, pid: it.holder.pid, revision: it.holder.revision, since: now });
}

pub(super) fn on_gone(cx: &mut Cx<'_>) {
    let next = match cx.model[Terminals].life.get(&()).cloned() {
        Some(HolderLife::Connected { instance, pid, revision, .. }) => HolderLife::Lost { was: instance, pid, revision, recover_failed: false, recovering: false, stop_requested: false },
        Some(HolderLife::Restarting { .. }) => HolderLife::Connecting,
        Some(other) => other,
        None => HolderLife::Connecting,
    };
    cx.model[Terminals].life.insert((), next);
}

/// Runtime-edge event: a holder from another build answered and awaits `holder.replace`.
pub fn holder_from_another_build(cx: &mut Cx<'_>, pid: i32, sessions: u32) {
    if pid <= 0 || cx.model[Terminals].holder().is_some() {
        return;
    }
    cx.model[Terminals].life.insert((), HolderLife::FromAnotherBuild { pid, sessions });
}

/// Runtime-edge event: a recovery or replacement attempt did not succeed (clears in-flight state so retries are never stranded at `Busy`).
pub fn holder_recover_failed(cx: &mut Cx<'_>) {
    match cx.model[Terminals].life.get(&()).cloned() {
        Some(HolderLife::Lost { was, pid, revision, .. }) => {
            cx.model[Terminals].life.insert((), HolderLife::Lost { was, pid, revision, recover_failed: true, recovering: false, stop_requested: false });
        }
        Some(HolderLife::Replacing { pid, sessions }) => {
            cx.model[Terminals].life.insert((), HolderLife::FromAnotherBuild { pid, sessions });
        }
        _ => {}
    }
}

/// Current holder status and known foreign session count, for `StatusView`.
pub fn holder_status(model: &Model) -> (HolderState, Option<u32>) {
    match life(model) {
        HolderLife::Connected { .. } => (HolderState::Connected, None),
        HolderLife::Connecting | HolderLife::Restarting { .. } | HolderLife::Replacing { .. } | HolderLife::WithoutHolder => (HolderState::Connecting, None),
        HolderLife::Lost { .. } => (HolderState::Lost, Some(model[Terminals].running_count())),
        HolderLife::FromAnotherBuild { sessions, .. } => (HolderState::FromAnotherBuild, Some(*sessions)),
    }
}

/// Whether `holder.recover` or `holder.replace` has recorded a pending action for the runtime edge.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HolderAction {
    None,
    Restarting,
    Recovering { pid: i32, stop: bool },
    Replacing { pid: i32 },
    ContinueWithout,
}

pub fn holder_action(model: &Model) -> HolderAction {
    match life(model) {
        HolderLife::Restarting { .. } => HolderAction::Restarting,
        HolderLife::Lost { pid, recovering: true, stop_requested, .. } => HolderAction::Recovering { pid: *pid, stop: *stop_requested },
        HolderLife::Replacing { pid, .. } => HolderAction::Replacing { pid: *pid },
        HolderLife::WithoutHolder => HolderAction::ContinueWithout,
        _ => HolderAction::None,
    }
}

impl Handle<Terminals> for HolderRestart {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let current = cx.model[Terminals].life.get(&()).cloned().unwrap_or(HolderLife::Connecting);
        match current {
            HolderLife::Connected { instance, pid, revision, .. } => {
                cx.tell_holder(Sole(()), &ToHolder::Goodbye(Leave::EndAll), Effect::Acts).expect("goodbye frame always fits");
                cx.model[Terminals].life.insert((), HolderLife::Restarting { instance, pid, revision });
                cx.note("Restarting the session holder as requested.");
                Ok(Done {}.into())
            }
            HolderLife::Restarting { .. } => Err(Refusal::new(ErrorCode::Busy, "The session holder is already restarting.")),
            _ => Err(Refusal::new(ErrorCode::NotNow, "No session holder is connected right now.")),
        }
    }
}

impl Handle<Terminals> for HolderRecover {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let stop = self.stop == Some(true);
        let current = cx.model[Terminals].life.get(&()).cloned().unwrap_or(HolderLife::Connecting);
        match current {
            HolderLife::Lost { was, pid, revision, recover_failed, recovering, stop_requested } => {
                if recovering && (!stop || stop_requested) {
                    return Err(Refusal::new(ErrorCode::Busy, "Session holder recovery is already in progress."));
                }
                if stop && pid <= 0 {
                    return Err(Refusal::new(ErrorCode::NotNow, "Cannot stop an unknown session holder process."));
                }
                if !cx.holder_can_control() {
                    return Err(Refusal::new(ErrorCode::NotNow, "Session holder recovery is not available on this connection."));
                }
                cx.model[Terminals].life.insert((), HolderLife::Lost { was, pid, revision, recover_failed, recovering: true, stop_requested: stop });
                cx.control_holder(Sole(()), HolderControl::Recover { pid, stop });
                if stop {
                    cx.note(&format!("Stopping unresponsive session holder (pid {pid}) and starting a new one."));
                } else {
                    cx.note("Recovering connection to the lost session holder.");
                }
                Ok(Done {}.into())
            }
            HolderLife::Connected { .. } | HolderLife::Restarting { .. } => Err(Refusal::new(ErrorCode::NotNow, "The session holder is connected and not lost.")),
            HolderLife::FromAnotherBuild { .. } | HolderLife::Replacing { .. } => {
                Err(Refusal::new(ErrorCode::NotNow, "A session holder from another build is waiting for an answer; use holder.replace."))
            }
            HolderLife::Connecting | HolderLife::WithoutHolder => Err(Refusal::new(ErrorCode::NotNow, "No session holder has been lost.")),
        }
    }
}

impl Handle<Terminals> for HolderReplace {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let current = cx.model[Terminals].life.get(&()).cloned().unwrap_or(HolderLife::Connecting);
        match current {
            HolderLife::FromAnotherBuild { pid, sessions } => {
                if self.stop && pid <= 0 {
                    return Err(Refusal::new(ErrorCode::NotNow, "Cannot stop a session holder with an unknown process id."));
                }
                if !cx.holder_can_control() {
                    return Err(Refusal::new(ErrorCode::NotNow, "Session holder replacement is not available on this connection."));
                }
                if self.stop {
                    cx.model[Terminals].life.insert((), HolderLife::Replacing { pid, sessions });
                    cx.control_holder(Sole(()), HolderControl::Replace { pid, stop: true });
                    cx.note(&format!("Stopping the session holder from another build (pid {pid}) and starting a new one."));
                } else {
                    cx.model[Terminals].life.insert((), HolderLife::WithoutHolder);
                    cx.control_holder(Sole(()), HolderControl::Replace { pid, stop: false });
                    cx.note("Continuing without replacing the session holder from another build.");
                }
                Ok(Done {}.into())
            }
            HolderLife::Replacing { .. } => Err(Refusal::new(ErrorCode::Busy, "Session holder replacement is already in progress.")),
            _ => Err(Refusal::new(ErrorCode::NotNow, "No session holder from another build is waiting for an answer.")),
        }
    }
}

pub(super) fn check(model: &Model) {
    let holder = model[Terminals].holder.get(&()).copied();
    match life(model) {
        HolderLife::Connected { instance, revision, .. } | HolderLife::Restarting { instance, revision, .. } => {
            assert_eq!(holder, Some((*instance, *revision)), "connected/restarting holder must match link");
        }
        HolderLife::Connecting | HolderLife::WithoutHolder => {
            assert_eq!(holder, None, "connecting/without-holder must have no attached holder");
        }
        HolderLife::Lost { pid, recovering, stop_requested, .. } => {
            assert_eq!(holder, None, "lost holder must have no attached link");
            assert!(!stop_requested || (*recovering && *pid > 0), "stop_requested requires active recovery with positive pid");
        }
        HolderLife::FromAnotherBuild { pid, .. } | HolderLife::Replacing { pid, .. } => {
            assert_eq!(holder, None, "foreign/replacing holder must have no attached link");
            assert!(*pid > 0, "foreign/replacing holder pid must be positive");
        }
    }
}
