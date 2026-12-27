//! A fresh core's old bell is quiet, but outstanding jobs need attention even on the first picture.
use super::Machines;
use crate::{
    activity::{self, Notice},
    engine::Cx,
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::desk::NoticeKind,
    id::{JobId, MachineId, RunId},
    view::Views,
};
use std::{collections::BTreeMap, time::Duration};

#[derive(Debug, Default, Clone, PartialEq)]
pub(super) struct Alerts {
    baseline: Option<(u64, u64)>,
    jobs: BTreeMap<JobId, RunId>,
    rings: Vec<Moment>,
}
impl Alerts {
    fn collect(&mut self, v: &Views, run: u64, now: Moment, name: &str) -> Vec<Notice> {
        self.rings.retain(|at| now.since(*at) < Duration::from_secs(60));
        let mut out = vec![];
        let mut ring = |kind, owner: &str| {
            if self.rings.len() < 4 {
                self.rings.push(now);
                out.push(Notice::new(kind, &format!("{name} · {owner}")));
            }
        };
        if let Some(jobs) = &v.jobs {
            let mut previous = std::mem::take(&mut self.jobs);
            for job in &jobs.jobs {
                if let Some(last) = previous.remove(&job.job) {
                    self.jobs.insert(job.job.clone(), last);
                }
                let Some(last) = &job.last else { continue };
                if job.unread.get() == 0 || last.read || last.needs_you.as_ref().is_none_or(Vec::is_empty) || self.jobs.get(&job.job) == Some(&last.run) {
                    continue;
                }
                self.jobs.insert(job.job.clone(), last.run.clone());
                let owner = job.owner_name.as_ref().map(|s| s.as_str()).filter(|s| !s.contains(['/', '\\']) && s.len() <= 64).unwrap_or("Job");
                ring(NoticeKind::Job, &format!("{owner} needs you"));
            }
        }
        if let Some(bell) = &v.notifications {
            let seen = self.baseline.filter(|(epoch, _)| *epoch == run).map(|(_, n)| n);
            let mut newest = seen.unwrap_or(0);
            // The bell is newest first. Nothing supplied by a peer becomes a local action or a path.
            for item in bell.rows.iter().take(20) {
                let id = item.notice.local.get();
                if !matches!(item.by, Some(Caller::UserElsewhere { .. })) && seen.is_some_and(|n| id > n) && item.kind != NoticeKind::Job && !item.read {
                    ring(item.kind, "New notification");
                }
                newest = newest.max(id);
            }
            self.baseline = Some((run, newest));
        }
        out
    }
}
pub(super) fn refreshed(cx: &mut Cx<'_>, machine: MachineId) {
    let mut alerts = cx.model[Machines].alerts.get(&machine).cloned().unwrap_or_default();
    let Some(link) = cx.model[Machines].links.get(&machine) else { return };
    let (Some(v), Some(core), Some(record)) = (link.views(), &link.remote_core, cx.model[Machines].records.get(&machine)) else { return };
    let rings = alerts.collect(v, core.epoch.get(), cx.now().mono, record.name.as_str());
    cx.model[Machines].alerts.insert(machine, alerts);
    for mut notice in rings {
        notice.by = Some(Caller::UserElsewhere { machine });
        activity::ring(cx, notice);
    }
}
