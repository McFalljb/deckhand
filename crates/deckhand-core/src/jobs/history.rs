//! Closed runs and their accounting, brought into an empty offline store. No worker or queued work.
use super::{
    Jobs,
    state::{self, HANDOFF_ITEMS_MAX, Job, NEEDS_YOU_MAX, Phase, Rules, Run, Spent},
};
use crate::{engine::Cx, model::Model};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    id::{JobId, RunId},
};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct History {
    pub jobs: BTreeMap<JobId, Job>,
    pub runs: BTreeMap<RunId, Run>,
    pub spending: BTreeMap<RunId, Spent>,
    pub rules: Rules,
}

pub fn stored_history(model: &Model) -> History {
    let rows = &model[Jobs];
    History {
        jobs: rows.jobs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        runs: rows.runs.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        spending: rows.spending.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        rules: rows.rules.get(&()).cloned().unwrap_or_default(),
    }
}

pub fn brings_history(cx: &mut Cx<'_>, history: History) -> Result<(), Refusal> {
    let rows = &mut cx.model[Jobs];
    if !rows.jobs.is_empty()
        || !rows.runs.is_empty()
        || !rows.spending.is_empty()
        || !rows.rules.is_empty()
        || rows.jobs.has_unread()
        || rows.runs.has_unread()
        || rows.spending.has_unread()
        || rows.rules.has_unread()
    {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "There is already a job history."));
    }
    let invalid = || Refusal::new(ErrorCode::BadArguments, "Inconsistent job history.");
    let limits = &history.rules.limits;
    if limits.with(&limits.told()).as_ref() != Some(limits) || history.spending.values().any(|s| s.usd.is_some_and(|n| !n.is_finite() || n < 0.)) {
        return Err(invalid());
    }
    for (id, job) in &history.jobs {
        if job.recent.len() > state::RECENT_MAX
            || job.last.as_ref().is_some_and(|r| history.runs.get(r).is_none_or(|run| run.job != *id))
            || job.handoff_open.iter().any(|(k, h)| *k != h.key.as_str().trim().to_ascii_lowercase() || history.runs.get(&h.run).is_none_or(|r| r.job != *id))
        {
            return Err(invalid());
        }
    }
    for (id, run) in &history.runs {
        if !matches!(&run.phase,Phase::Ended(end) if end.at>=end.since)
            || !history.spending.contains_key(id)
            || !history.jobs.contains_key(&run.job)
            || run.active.is_some()
            || run.agent.is_some()
            || run.child.is_some()
            || !run.owes.is_empty()
            || run.directory.is_some()
            || run.needs_you.len() > NEEDS_YOU_MAX
            || run.handoff.len() > HANDOFF_ITEMS_MAX
            || run.handoff.iter().any(|h| h.pending || h.provisional || h.folded_key != h.key.as_str().trim().to_ascii_lowercase())
        {
            return Err(invalid());
        }
    }
    for (id, job) in history.jobs {
        rows.jobs.insert(id, job);
    }
    for (id, run) in history.runs {
        rows.runs.insert(id, run);
    }
    for (id, spent) in history.spending {
        rows.spending.insert(id, spent);
    }
    rows.rules.insert((), history.rules);
    state::check(cx.model);
    Ok(())
}
