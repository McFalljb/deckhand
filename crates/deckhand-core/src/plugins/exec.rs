//! An id is assigned before any folder lookup. Queued and completed jobs share the issuing run,
//! never an id-only mailbox. Only the worker that started a job can fetch its output.
use super::{Plugins, Run, bad, current, worker};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        on,
    },
    launch::{self, Env, For, Program, ToRun},
    limits::{PLUGIN_ENV_MAX, PLUGIN_ENV_NAME_MAX, PLUGIN_EXEC_MS_MAX, PLUGIN_EXECS_MAX, PLUGIN_QUEUE_MAX, PLUGIN_RESULT_MS, PLUGIN_RESULTS_MAX, PLUGIN_STREAM_MAX},
    model::{Model, place::Place},
};
use deckhand_files::program::{Captured, End};
use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    activity::Exit,
    command::{
        automation::{ExecCommand, ExecReply, ExecState, ExecStatusReply, PluginExec, PluginExecCancel, PluginExecStatus},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    id::ExecId,
    message::{Happened, PluginExecDone},
    number::Count,
    text::Sha256,
};
use std::{fmt, time::Duration};

#[derive(Clone, PartialEq)]
pub(super) struct Job {
    run: Run,
    credential: Sha256,
    command: Option<PluginExec>,
    status: ExecStatusReply,
    since: Moment,
    finished: crate::engine::UnitNo,
}
const KEEP: Duration = Duration::from_millis(PLUGIN_RESULT_MS);
impl Job {
    fn expires(&self) -> Moment {
        self.since.after(KEEP)
    }
    fn pending(&self) -> bool {
        self.status.state != ExecState::Done
    }
}
pub(super) fn awake(model: &Model) -> bool {
    model[Plugins].jobs.iter().any(|(_, j)| j.pending())
}
pub(super) fn check(model: &Model) {
    let mut counts = std::collections::BTreeMap::new();
    for (id, job) in model[Plugins].jobs.iter() {
        assert_eq!(job.status.exec, *id);
        assert_eq!(current(model, &job.run.plugin).as_ref(), Some(&job.run));
        let (running, waiting, done) = counts.entry(&job.run).or_insert((0, 0, 0));
        match job.status.state {
            ExecState::Running => *running += 1,
            ExecState::Queued => *waiting += 1,
            ExecState::Done => *done += 1,
        }
        assert!(*running <= PLUGIN_EXECS_MAX && *waiting <= PLUGIN_QUEUE_MAX && *done <= PLUGIN_RESULTS_MAX);
    }
}
pub(super) fn stopped(cx: &mut Cx<'_>, run: &Run) {
    cx.model[Plugins].jobs.remove_each(|_, j| &j.run == run);
    cx.end_with::<Finish>(&Refusal::new(ErrorCode::Cancelled, "The plugin stopped."), |step| &step.run == run);
}
fn setup(cx: &Cx<'_>, command: PluginExec) -> Result<Execute, Refusal> {
    let (program, args) = match command.command {
        ExecCommand::Argv(mut a) => {
            if a.argv.is_empty() {
                return Err(bad("Missing program."));
            }
            let name = a.argv.remove(0);
            let program = if name.starts_with('/') { Program::At(Place::new(&name).map_err(|_| bad("Invalid program path."))?) } else { Program::Named(name) };
            (program, a.argv)
        }
        ExecCommand::Shell(s) => {
            let shell = launch::users_have(cx.model, "SHELL").unwrap_or("/bin/sh");
            (Program::At(Place::new(shell).map_err(|_| bad("Invalid login shell."))?), vec!["-lc".into(), s.line.into_string()])
        }
    };
    let folder = match command.folder {
        Some(path) => Place::new(path.as_str()).map_err(|_| bad("Invalid working folder."))?,
        None => cx.model.engine.setup().home.clone(),
    };
    let sets = command.env.unwrap_or_default().into_iter().map(|(k, v)| (k, Some(v))).collect();
    let env = Env { is_for: For::Nobody { path: None, passes: vec![] }, sets };
    let within = Duration::from_millis(command.timeout_ms.map(Count::get).filter(|ms| *ms > 0).unwrap_or(600_000).min(PLUGIN_EXEC_MS_MAX));
    let program = launch::run(cx, ToRun { program, args, folder, env, within })?;
    Ok(Execute { program, input: command.stdin.map(|t| t.into_string().into_bytes()).unwrap_or_default() })
}
impl Handle<Plugins> for PluginExec {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ExecReply> {
        let run = worker::caller(cx)?;
        if self.env.as_ref().is_some_and(|env| {
            env.len() > PLUGIN_ENV_MAX
                || env.keys().any(|k| {
                    k.is_empty()
                        || k.len() > PLUGIN_ENV_NAME_MAX
                        || k.starts_with("DECKHAND_")
                        || !k.bytes().enumerate().all(|(i, b)| b.is_ascii_alphabetic() || b == b'_' || i > 0 && b.is_ascii_digit())
                })
        }) {
            return Err(bad("Invalid execution environment."));
        }
        let count = cx.model[Plugins].jobs.iter().filter(|(_, j)| j.run == run && j.pending()).count();
        if count >= PLUGIN_EXECS_MAX + PLUGIN_QUEUE_MAX {
            return Err(Refusal::new(ErrorCode::QueueFull, "The plugin execution queue is full."));
        }
        let exec = cx.new_id();
        let state = if count < PLUGIN_EXECS_MAX { ExecState::Running } else { ExecState::Queued };
        let status = ExecStatusReply { exec, state, exit: None, refusal: None, stdout: None, stderr: None, duration_ms: None, cancelled: None, timed_out: None, truncated: None };
        let job = Job { finished: cx.unit(), run, credential: cx.credential().expect("worker"), command: Some(self), status, since: cx.now().mono };
        cx.model[Plugins].jobs.insert(exec, job);
        Ok(ExecReply { exec, state }.into())
    }
}
fn lookup<'a>(cx: &'a Cx<'_>, id: ExecId) -> Result<&'a Job, Refusal> {
    let run = worker::caller(cx)?;
    cx.model[Plugins]
        .jobs
        .get(&id)
        .filter(|j| j.run == run && Some(j.credential) == cx.credential() && (j.pending() || cx.now().mono < j.expires()))
        .ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Unknown execution."))
}
impl Handle<Plugins> for PluginExecStatus {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ExecStatusReply> {
        Ok(lookup(cx, self.exec)?.status.clone().into())
    }
}
impl Handle<Plugins> for PluginExecCancel {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let job = lookup(cx, self.exec)?;
        if job.pending() {
            let why = Refusal::new(ErrorCode::Cancelled, "Execution cancelled.");
            if job.command.is_some() {
                finish(cx, self.exec, Err(why));
            } else {
                cx.end_with::<Finish>(&why, |s| s.exec == self.exec);
            }
        }
        Ok(Done {}.into())
    }
}
pub(super) fn next(model: &Model, now: Moment) -> Option<Moment> {
    model[Plugins]
        .jobs
        .iter()
        .filter_map(|(_, j)| match j.status.state {
            ExecState::Done => Some(j.expires()),
            ExecState::Running if j.command.is_some() => Some(now),
            _ => None,
        })
        .min()
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let jobs = &mut cx.model[Plugins].jobs;
    jobs.remove_each(|_, j| !j.pending() && j.expires() <= now);
    let ids: Vec<_> = jobs.iter().filter(|(_, j)| j.status.state == ExecState::Running && j.command.is_some()).map(|(id, _)| *id).collect();
    for exec in ids {
        let job = cx.model[Plugins].jobs.change(&exec).unwrap();
        let run = job.run.clone();
        let command = job.command.take().unwrap();
        job.since = now;
        let step = Finish { run, exec };
        if !step.still(cx) {
            finish(cx, exec, Err(super::stale()));
            continue;
        }
        if let Err(why) = setup(cx, command).and_then(|work| cx.begin(on::work(work), step)) {
            finish(cx, exec, Err(why));
        }
    }
}
#[derive(PartialEq)]
struct Execute {
    program: launch::Run,
    input: Vec<u8>,
}
impl fmt::Debug for Execute {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("PluginExec")
    }
}
impl Work for Execute {
    type Made = Captured;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_millis(PLUGIN_EXEC_MS_MAX + 2000);
    fn work(self, outside: &mut dyn Outside) -> Result<Captured, Refusal> {
        outside.capture(&self.program, &self.input, PLUGIN_STREAM_MAX)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Finish {
    run: Run,
    exec: ExecId,
}
impl Unasked for Finish {
    fn still(&self, cx: &Cx<'_>) -> bool {
        current(cx.model, &self.run.plugin).as_ref() == Some(&self.run)
            && worker::active(cx, &self.run).is_some_and(|host| cx.model[Plugins].jobs.get(&self.exec).is_some_and(|j| j.credential == host.credential && j.pending()))
    }
}
impl Step for Finish {
    type Came = Captured;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Captured, Refusal>) -> Outcome<Done> {
        if self.still(cx) {
            finish(cx, self.exec, came);
        }
        Ok(Done {}.into())
    }
}
fn finish(cx: &mut Cx<'_>, exec: ExecId, came: Result<Captured, Refusal>) {
    let now = cx.now().mono;
    let unit = cx.unit();
    let jobs = &mut cx.model[Plugins].jobs;
    let job = jobs.change(&exec).unwrap();
    let active = job.status.state == ExecState::Running;
    let run = job.run.clone();
    let credential = job.credential;
    let status = &mut job.status;
    status.state = ExecState::Done;
    status.duration_ms = Count::new(now.since(job.since).as_millis() as u64);
    job.since = now;
    job.finished = unit;
    job.command = None;
    match came {
        Ok(output) => {
            status.stdout = Some(String::from_utf8_lossy(&output.out).into_owned());
            status.stderr = Some(String::from_utf8_lossy(&output.err).into_owned());
            status.truncated = Some(output.cut);
            match output.end {
                End::Stopped => status.cancelled = Some(true),
                End::TimeUp => status.timed_out = Some(true),
                End::Code(n) => status.exit = Some(Exit::Code(n)),
                End::Signal(n) => status.exit = Some(Exit::Signal(n)),
            }
        }
        Err(why) if why.code() == ErrorCode::Cancelled => status.cancelled = Some(true),
        Err(why) if why.code() == ErrorCode::Timeout => status.timed_out = Some(true),
        Err(why) => status.refusal = Some(why),
    }
    let status = status.clone();
    let mut done: Vec<_> = jobs.iter().filter(|(_, j)| j.run == run && !j.pending()).map(|(id, j)| (j.finished, *id)).collect();
    if done.len() > PLUGIN_RESULTS_MAX {
        done.sort_unstable();
        jobs.remove(&done[0].1);
    }
    if active {
        let next = jobs.iter().find(|(_, j)| j.run == run && j.status.state == ExecState::Queued).map(|(id, _)| *id);
        if let Some(id) = next {
            jobs.change(&id).unwrap().status.state = ExecState::Running;
        }
    }
    cx.private_event(credential, Happened::PluginExecDone(PluginExecDone { plugin: run.plugin, status }));
}
