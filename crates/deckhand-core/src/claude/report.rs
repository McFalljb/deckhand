//! Reconcile one hook before any observer can be told that a turn ended. Activity alone orders the evidence.
//!
//! | Evidence | What it says |
//! |---|---|
//! | Prompt on screen, no turn hook | Unknown; after 20 s show the silent-hooks banner |
//! | Submission | Work begins; take the previous turn's finished cards away |
//! | Dialog | Needs a user; clears an answer's question. Working on screen after it means it was answered |
//! | Stop, also /loop or a background wake | Replace the previous answer's mark, even without a submission |
//! | StopFailure | End with an error |
//! | Stop and OSC idle, in either order | Wait for both before reporting an end. A lasting disagreement means Unknown |
//! | idle_prompt | No turn runs; keep how the last one ended |
//! | Compaction, model, usage or a list | No word about the turn |

use super::{Claude, screen, tasks};
use crate::{
    activity::{self, Notice, Turn},
    engine::Cx,
    model::Model,
};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::{Activity, ActivityState, Screen, Seen},
    agent::TurnEnd,
    caller::AgentRole,
    command::desk::NoticeKind,
    id::AgentId,
};

pub(crate) struct Hooks;
impl activity::Hooks for Hooks {
    fn prepare(&self, model: &Model, child: ChildKey, current: &mut Activity, seen: &mut Seen) -> Option<Screen> {
        if current.harness().as_str() != "claude" {
            return None;
        }
        tasks::prepare(current, seen);
        Some(screen::word(model, child))
    }
}
pub(super) fn ours(model: &Model, agent: AgentId) -> bool {
    activity::record(model, agent).is_some_and(|it| it.harness().as_str() == "claude")
}

pub(super) fn changed(cx: &mut Cx<'_>, agent: AgentId, from: &ActivityState, to: &ActivityState) {
    use ActivityState as S;
    if matches!(to, S::Exited(_) | S::NotStarted(_)) {
        cx.model[Claude].runs.remove(&agent);
        cx.model[Claude].cards.remove(&agent);
        return;
    }
    let Some(record) = activity::record(cx.model, agent).filter(|it| it.role() != AgentRole::Atlas) else { return };
    let ended = if let S::Idle(it) = to { it.after } else { None };
    let is_anothers = activity::starter(cx.model, agent).is_some() && !activity::is_taken_over(cx.model, agent);
    let just_now = matches!(from, S::Working(_) | S::NeedsUser(_)) && ended == Some(TurnEnd::Failed);
    let Some(kind) = activity::kind_of(from, to, Turn { ended, just_now, is_anothers, asks: false }) else { return };
    let title = match kind {
        NoticeKind::Waiting => "Claude Code needs your attention",
        NoticeKind::Error => "Claude Code's turn failed",
        _ => "Claude Code finished",
    };
    let mut notice = Notice { harness: Some(record.harness().clone()), conversation: record.conversation().cloned(), ..Notice::new(kind, title) };
    activity::known(cx, agent, |its| (notice.tab, notice.session) = (its.tab, its.session));
    if notice.tab.is_some() {
        activity::ring(cx, notice);
    }
}
