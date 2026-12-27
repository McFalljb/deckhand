//! What the program says on its screen and the two hints for a program that reports less than expected.

use super::{Claude, report};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome},
    harness,
    model::Model,
    terminal,
};
use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::{ActivityState, Screen, Seen},
    agent::Fact,
    command::{agents::AgentDismissBanner, desk::Done},
    error::{ErrorCode, Refusal},
    id::AgentId,
    number::Serial,
    text::Line,
    version::Release,
    view::{Banner, BannerKind},
};
use serde::{Deserialize, Serialize};
use std::time::Duration;

const GRACE: Duration = Duration::from_secs(20);
const OSC: Release = Release { major: 2, minor: 1, patch: 295 };

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Run {
    child: ChildKey,
    hooks: Hooks,
}
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Hooks {
    Grace(Moment),
    Heard,
    Silent,
    Dismissed,
}
impl Run {
    pub(super) fn due(&self) -> Option<Moment> {
        if let Hooks::Grace(due) = self.hooks { Some(due) } else { None }
    }
}

pub(super) fn word(model: &Model, child: ChildKey) -> Screen {
    match terminal::stands(model, child) {
        Some(it) if it.is_behind => Screen::Behind,
        Some(it) if it.waits => Screen::Waiting,
        Some(it) if it.works => Screen::Working,
        Some(it) if it.is_idle || it.finished => Screen::Idle,
        _ => Screen::Unsaid,
    }
}
pub(super) fn changed(cx: &mut Cx<'_>, child: ChildKey) {
    let Some(agent) = activity::screen(cx, child, |model, agent| report::ours(model, agent).then(|| word(model, child))) else { return };
    if cx.model[Claude].runs.get(&agent).is_some_and(|run| run.child == child) {
        return;
    }
    let up = terminal::stands(cx.model, child).is_some_and(|it| it.takes_pastes || !it.waits && (it.is_idle || it.works || it.finished));
    if up {
        let hooks = Hooks::Grace(cx.now().mono.after(GRACE));
        cx.model[Claude].runs.insert(agent, Run { child, hooks });
    }
}
pub(super) fn heard(cx: &mut Cx<'_>, agent: AgentId, seen: &Seen) {
    if !seen.facts.iter().any(|fact| matches!(fact, Fact::TurnBegan(_) | Fact::TurnEnded(_) | Fact::DialogOpened(_))) {
        return;
    }
    let Some(child) = harness::started(cx.model, agent).map(|it| it.child) else { return };
    let heard = Run { child, hooks: Hooks::Heard };
    if cx.model[Claude].runs.get(&agent) != Some(&heard) {
        cx.model[Claude].runs.insert(agent, heard);
    }
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let runs = &mut cx.model[Claude].runs;
    let due: Vec<_> = runs.iter().filter_map(|(agent, run)| run.due().filter(|at| *at <= now).map(|_| *agent)).collect();
    for agent in due {
        runs.change(&agent).expect("just seen").hooks = Hooks::Silent;
    }
}

pub(super) fn banner(model: &Model, agent: AgentId) -> Option<Banner> {
    let it = harness::started(model, agent).filter(|it| it.harness.as_str() == "claude" && activity::is_at(model, agent, it.child))?;
    if matches!(activity::does(model, agent)?.0, ActivityState::NotStarted(_) | ActivityState::Exited(_)) {
        return None;
    }
    // Child keys are unique and odd. Their upper 63 bits fit a wire serial without losing identity.
    let revision = Serial::new(it.child.get() >> 1);
    let show = |kind, text: &str| Some(Banner { kind, text: Line::cleaned(text), until: None, revision });
    let hooks = model[Claude].runs.get(&agent).filter(|run| run.child == it.child).map(|run| run.hooks);
    match hooks {
        Some(Hooks::Dismissed) => return None,
        Some(Hooks::Silent) => {
            return show(
                BannerKind::Silent,
                "Claude Code's hooks aren't running. Answer any startup dialog first, then check disableAllHooks, --settings and managed allowManagedHooksOnly. New conversations can't resume; comments, held messages and panels won't work.",
            );
        }
        _ => {}
    }
    let version = it.program.version.filter(|v| *v < OSC && model[Claude].dismissed.get(&()) != Some(v))?;
    let Release { major, minor, patch } = version;
    show(BannerKind::TooOld, &format!("Claude Code {major}.{minor}.{patch} is older than 2.1.295. Status comes from hooks only. Update Claude Code with the package manager that installed it."))
}
impl Handle<Claude> for AgentDismissBanner {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let see = cx.see();
        let agent = activity::find(&see, self.agent)?;
        if !activity::is_shown(&see, agent) {
            return Err(activity::no_such_agent());
        }
        let stale = || Refusal::new(ErrorCode::Stale, "That banner isn't shown here any more.");
        let shown = banner(cx.model, agent).filter(|it| it.kind == self.kind && it.revision == Some(self.revision)).ok_or_else(stale)?;
        match shown.kind {
            BannerKind::Silent => cx.model[Claude].runs.change(&agent).expect("a silent run").hooks = Hooks::Dismissed,
            BannerKind::TooOld => {
                let version = harness::started(cx.model, agent).and_then(|it| it.program.version).ok_or_else(stale)?;
                cx.model[Claude].dismissed.insert((), version);
            }
            _ => return Err(stale()),
        }
        Ok(Done {}.into())
    }
}
