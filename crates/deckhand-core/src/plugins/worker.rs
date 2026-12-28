//! One host per worker. The lifetime pipe never goes to the holder. No worker receives its
//! settings before the previous credential is gone and the new one is bound to a process.
use super::{Hold, Plugins, Run, current, holds, package, stale};
use crate::{
    activity,
    engine::{
        Cx, GivenUp, Handle, Now, Outcome, Step, Unasked,
        io::{Effect, Outside, PluginHost, Pool, Work},
        on,
        tokens::{self, Gets, Good, Token},
    },
    limits::{PLUGIN_LOG_MAX, PLUGIN_STRIKES, PLUGIN_WORKER_MEMORY, PLUGIN_WORKER_MS, PLUGIN_WORKER_STEPS},
    model::{Model, place::Place},
};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::{
        CommandName,
        automation::{PluginReport, PluginRun, PluginRunEnd, PluginUse},
        desk::{Done, NoticeKind},
    },
    error::{ErrorCode, Refusal},
    id::PluginId,
    plugin::{HostSettings, PaneKind, WorkerBudget, WorkerSettings},
    text::{HostPath, Line, Sha256},
};
use std::{fmt, time::Duration};

#[derive(Clone, PartialEq)]
pub(super) struct Active {
    pub run: Run,
    pub credential: Sha256,
    host: PluginHost,
    check: Moment,
}
pub(super) fn active<'a>(cx: &'a Cx<'_>, run: &Run) -> Option<&'a Active> {
    cx.model[Plugins].hosts.get(&run.plugin).filter(|host| &host.run == run && tokens::get(cx.model, &host.credential).is_some() && cx.runs(host.host.process))
}
pub(super) fn caller(cx: &Cx<'_>) -> Result<Run, Refusal> {
    let Caller::Plugin { plugin } = cx.caller else {
        return Err(Refusal::new(ErrorCode::NoAccess, "Only the active worker can do that."));
    };
    let run = current(cx.model, plugin).ok_or_else(stale)?;
    let host = active(cx, &run).ok_or_else(stale)?;
    if Some(host.credential) != cx.credential() {
        return Err(stale());
    }
    Ok(run)
}
pub(super) fn handoff(cx: &mut Cx<'_>, id: &PluginId) {
    if let Some(old) = cx.model[Plugins].hosts.remove(id) {
        cx.model[Plugins].retiring.insert(id.clone(), old.host);
    }
}
pub(super) fn approved(cx: &mut Cx<'_>, id: &PluginId) {
    let row = cx.model[Plugins].records.change(id).expect("approved");
    row.strikes = 0;
    cx.model[Plugins].retry.remove(id);
    if current(cx.model, id).is_none() {
        cx.model[Plugins].retiring.remove(id);
    }
}
pub(super) fn stopped(cx: &mut Cx<'_>, run: &Run) {
    let id = &run.plugin;
    let replacement = current(cx.model, id).is_some() && wants(cx.model, id);
    let state = &mut cx.model[Plugins];
    state.hosts.remove_each(|_, host| &host.run == run);
    state.starting.remove_each(|_, starting| starting == run);
    if !replacement {
        state.retiring.remove(id);
        state.retry.remove(id);
    }
    if let Some((_, used)) = state.dirty.remove(id) {
        state.metrics.insert(id.clone(), used);
    }
}
fn wants(model: &Model, id: &PluginId) -> bool {
    model[Plugins].records.get(id).and_then(|row| row.approved.as_ref()).is_some_and(|a| a.version.worker)
}
pub(super) fn next(model: &Model, now: Now) -> Option<Moment> {
    let state = &model[Plugins];
    let launch = state
        .records
        .iter()
        .any(|(id, _)| wants(model, id) && current(model, id).is_some() && state.hosts.get(id).is_none() && state.starting.get(id).is_none() && state.retry.get(id).is_none_or(|at| *at <= now.mono));
    if launch {
        return Some(now.mono);
    }
    let retries = state.retry.iter().filter(|(id, _)| wants(model, id) && current(model, id).is_some() && state.hosts.get(id).is_none() && state.starting.get(id).is_none()).map(|(_, at)| *at);
    let metrics = live_metrics(state).next().map(|_| state.measures.get(&()).map_or(now.mono, |at| at.mono.after(Duration::from_secs(5))));
    state.hosts.iter().map(|(_, a)| a.check).chain(state.dirty.iter().map(|(_, d)| d.0)).chain(retries).chain(metrics).min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let time = cx.now();
    let now = time.mono;
    if live_metrics(&cx.model[Plugins]).next().is_some() && cx.model[Plugins].measures.get(&()).is_none_or(|at| now.since(at.mono) >= Duration::from_secs(5)) {
        cx.model[Plugins].measures.insert((), time);
        if live_metrics(&cx.model[Plugins]).any(|metric| metric.starts_with("commands."))
            && let Some(log) = cx.model.engine.data().inside("v2/commands.log")
            && cx.begin(on::work(ReadLog(log)), Counted).is_err()
        {
            cx.note("Could not schedule plugin metrics.");
        }
    }
    let dirty: Vec<_> = cx.model[Plugins].dirty.iter().filter(|(_, d)| d.0 <= now).map(|(id, _)| id.clone()).collect();
    for id in dirty {
        let used = cx.model[Plugins].dirty.remove(&id).unwrap().1;
        cx.model[Plugins].metrics.insert(id, used);
    }
    let check: Vec<_> = cx.model[Plugins].hosts.iter().filter(|(_, a)| a.check <= now).map(|(id, a)| (id.clone(), a.clone())).collect();
    for (id, host) in check {
        if !cx.runs(host.host.process) || tokens::get(cx.model, &host.credential).is_none() {
            // No report means neither success nor failure. The next attempt gets a fresh generation.
            cx.model[Plugins].hosts.remove(&id);
            holds::retire(cx, &id);
        } else {
            cx.model[Plugins].hosts.change(&id).unwrap().check = now.after(Duration::from_secs(5));
        }
    }
    let state = &cx.model[Plugins];
    let starts: Vec<_> = state
        .records
        .iter()
        .filter(|(id, _)| wants(cx.model, id) && state.hosts.get(id).is_none() && state.starting.get(id).is_none() && state.retry.get(id).is_none_or(|at| *at <= now))
        .filter_map(|(id, _)| current(cx.model, id))
        .collect();
    for run in starts {
        let start = Launch { data: cx.model.engine.data().clone(), run: run.clone() };
        if cx.begin(on::work(start), Runs(run.clone())).is_ok() {
            cx.model[Plugins].retry.remove(&run.plugin);
            cx.model[Plugins].starting.insert(run.plugin.clone(), run);
        } else {
            // The shared process pool is full. Leave this run due; that is not a broken package.
            break;
        }
    }
}
fn failed(cx: &mut Cx<'_>, run: &Run) {
    if current(cx.model, &run.plugin).as_ref() == Some(run) {
        holds::hold(cx, &run.plugin, Hold::Damaged);
        cx.model[Plugins].records.change(&run.plugin).unwrap().problem = Some(Line::cleaned("The plugin worker could not start. Reload and review its package."));
    }
}
#[derive(Debug, PartialEq)]
struct Launch {
    data: Place,
    run: Run,
}
impl Work for Launch {
    type Made = (PluginHost, String);
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let at = package::copy(&self.data, &self.run.plugin, self.run.package)?;
        let package = package::read(outside.files(), &at, &self.run.plugin)?;
        if package.version.hash != self.run.package {
            return Err(stale());
        }
        let source = std::str::from_utf8(&package.files.get("worker/main.js").ok_or_else(stale)?.text).map_err(|_| stale())?.to_owned();
        Ok((outside.plugin_host()?, source))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Runs(Run);
impl Unasked for Runs {
    fn still(&self, cx: &Cx<'_>) -> bool {
        current(cx.model, &self.0.plugin).as_ref() == Some(&self.0)
    }
}
impl Step for Runs {
    type Came = (PluginHost, String);
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        if !self.still(cx) {
            return Ok(Done {}.into());
        }
        let run = self.0;
        let id = &run.plugin;
        cx.model[Plugins].starting.remove(id);
        let (host, source) = match came {
            Ok(launched) => launched,
            Err(why) if matches!(why.code(), ErrorCode::NotFound | ErrorCode::BadArguments | ErrorCode::TooLarge | ErrorCode::Stale) => {
                failed(cx, &run);
                return Ok(Done {}.into());
            }
            Err(why) => return Err(why),
        };
        cx.model[Plugins].retiring.remove(id);
        let spec = cx.model[Plugins].records.get(id).unwrap().approved.as_ref().unwrap().version.manifest.spec.clone();
        let token = tokens::give(
            cx,
            Token {
                caller: Caller::Plugin { plugin: id.clone() },
                gets: Gets::Plugin { package: run.package, may: spec.capabilities },
                good: Good::Inside(vec![host.process]),
                tab: None,
                session: None,
            },
        );
        let credential = tokens::hash(&token);
        let budget = WorkerBudget { memory_bytes: PLUGIN_WORKER_MEMORY.into(), steps: PLUGIN_WORKER_STEPS.into(), time_ms: PLUGIN_WORKER_MS };
        let worker = WorkerSettings { plugin: id.clone(), package: run.package, token, source, actions: spec.actions.unwrap_or_default(), events: spec.events, budget };
        let settings = HostSettings { socket: HostPath::new(cx.socket()).expect("socket path"), workers: vec![worker] };
        let check = cx.now().mono.after(Duration::from_secs(5));
        cx.model[Plugins].hosts.insert(id.clone(), Active { run: run.clone(), host: host.clone(), credential, check });
        cx.begin(on::work(Configure(host, settings)), Ready(run))?;
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        let id = &self.0.plugin;
        if cx.model[Plugins].starting.get(id) == Some(&self.0) {
            cx.model[Plugins].starting.remove(id);
            if current(cx.model, id).as_ref() == Some(&self.0) {
                let until = cx.now().mono.after(Duration::from_secs(5));
                cx.model[Plugins].retry.insert(id.clone(), until);
            }
        }
    }
}
#[derive(PartialEq)]
struct Configure(PluginHost, HostSettings);
impl fmt::Debug for Configure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Configure").field(&self.0).finish()
    }
}
impl Work for Configure {
    type Made = ();
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, _: &mut dyn Outside) -> Result<(), Refusal> {
        self.0.configure(&self.1.write().ok_or_else(stale)?)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Ready(Run);
impl Unasked for Ready {
    fn still(&self, cx: &Cx<'_>) -> bool {
        active(cx, &self.0).is_some()
    }
}
impl Step for Ready {
    type Came = ();
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        let id = &self.0.plugin;
        if cx.model[Plugins].hosts.get(id).is_some_and(|host| host.run == self.0) {
            cx.model[Plugins].hosts.remove(id);
            holds::retire(cx, id);
            if current(cx.model, id).is_some() {
                let until = cx.now().mono.after(Duration::from_secs(5));
                cx.model[Plugins].retry.insert(id.clone(), until);
            }
        }
    }
}
pub(super) fn command(cx: &mut Cx<'_>, name: CommandName) {
    if !matches!(name, CommandName::PluginReport | CommandName::PluginRegisterAction | CommandName::PluginAction)
        && let Ok(run) = caller(cx)
    {
        used(cx, &run, false);
    }
}
pub(super) fn used(cx: &mut Cx<'_>, run: &Run, error: bool) {
    let at = cx.now();
    let elapsed = cx.took().as_millis() as u64;
    let id = &run.plugin;
    let state = &mut cx.model[Plugins];
    if state.dirty.get(id).is_none() {
        let used = state.metrics.get(id).cloned().unwrap_or(PluginUse { runs: 0.into(), errors: 0.into(), ms: 0.into(), first: at.wall, last: None });
        state.dirty.insert(id.clone(), (at.mono.after(Duration::from_secs(5)), used));
    }
    let used = &mut state.dirty.change(id).unwrap().1;
    if error {
        used.errors = used.errors.plus(1);
    } else {
        used.runs = used.runs.plus(1);
    }
    used.ms = used.ms.plus(elapsed);
    used.last = Some(used.last.unwrap_or(at.wall).max(at.wall));
}
impl Handle<Plugins> for PluginReport {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        if let PluginRunEnd::Failed(failure) = &self.ended
            && (failure.during == PluginRun::Panel) != self.panel.is_some()
        {
            return Err(stale());
        }
        let failed = matches!(self.ended, PluginRunEnd::Failed(_));
        let (run, strikes) = if let Some(panel) = self.panel {
            super::look::window(cx)?;
            let run = current(cx.model, &panel.plugin).filter(|r| r.package == panel.package && r.generation == panel.generation.get()).ok_or_else(stale)?;
            let state = &mut cx.model[Plugins];
            let spec = &state.records.get(&panel.plugin).unwrap().approved.as_ref().unwrap().version.manifest.spec;
            if !spec.panes.iter().flatten().any(|p| p.kind == PaneKind::Panel && p.id == panel.pane) {
                return Err(stale());
            }
            let key = (run.clone(), panel.pane);
            let strikes = state.failures.remove(&key).unwrap_or_default() + 1;
            if failed {
                state.failures.insert(key, strikes);
            }
            (run, strikes)
        } else {
            let run = caller(cx)?;
            let row = cx.model[Plugins].records.change(&run.plugin).unwrap();
            row.strikes = if failed { row.strikes + 1 } else { 0 };
            (run, row.strikes)
        };
        if let PluginRunEnd::Failed(failure) = self.ended {
            let row = cx.model[Plugins].records.change(&run.plugin).unwrap();
            row.errors = row.errors.saturating_add(1);
            row.last_error = Some(Line::cleaned(failure.error.as_str()));
            used(cx, &run, true);
            if strikes >= PLUGIN_STRIKES {
                holds::hold(cx, &run.plugin, Hold::Blame);
                activity::post(cx, NoticeKind::Plugin, &format!("Plugin {} disabled after three consecutive failures.", run.plugin), None);
            }
        }
        Ok(Done {}.into())
    }
}

/// Measure the log once for all cards, off the core turn. No event payload is retained.
pub(super) type Counts = std::collections::BTreeMap<CommandName, u32>;
fn live_metrics(state: &Plugins) -> impl Iterator<Item = &str> {
    state
        .records
        .iter()
        .filter_map(|(_, r)| r.waiting.as_ref().or_else(|| r.approved.as_ref().map(|a| &a.version))?.manifest.promise.as_ref().map(|p| p.metric.as_str()))
        .filter(|s| s.starts_with("commands.") || s.starts_with("status_since."))
}
pub(super) fn measure(model: &Model, metric: &str, errors: u32) -> Option<f64> {
    if metric == "errors" {
        return Some(f64::from(errors));
    }
    let state = &model[Plugins];
    if let Some(name) = metric.strip_prefix("commands.") {
        let command = CommandName::from_name(name)?;
        return Some(f64::from(*state.counts.get(&())?.get(&command).unwrap_or(&0)));
    }
    let name = metric.strip_prefix("status_since.")?;
    let mark = serde_json::from_value(name.strip_suffix("_ms").unwrap_or(name).into()).ok()?;
    Some(crate::sessions::status_ms(model, mark, state.measures.get(&())?.wall))
}
#[derive(Debug, PartialEq)]
struct ReadLog(Place);
impl Work for ReadLog {
    type Made = Counts;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(5);
    fn work(self, outside: &mut dyn Outside) -> Result<Counts, Refusal> {
        use deckhand_protocol::{
            message::{Event, Happened},
            version::OrNew,
        };
        let mut counts = Counts::new();
        let log = outside.files().read(&self.0, PLUGIN_LOG_MAX, crate::engine::io::files::Over::Tail)?;
        if log.is.at != self.0 {
            return Err(stale());
        }
        for line in log.bytes.split(|b| *b == b'\n').skip(usize::from(log.cut)) {
            if let Ok(Event { what: Happened::Command(event), .. }) = serde_json::from_slice(line)
                && let OrNew::Known(name) = event.command
            {
                *counts.entry(name).or_default() += 1;
            }
        }
        Ok(counts)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Counted;
impl Unasked for Counted {}
impl Step for Counted {
    type Came = Counts;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Counts, Refusal>) -> Outcome<Done> {
        cx.model[Plugins].counts.insert((), came.unwrap_or_default());
        Ok(Done {}.into())
    }
}
