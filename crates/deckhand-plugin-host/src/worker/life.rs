//! One worker, from its first link to its end: it is loaded, hears what happens, and the core is told how its runs end.

use std::{
    convert::Infallible,
    path::Path,
    time::{Duration, Instant},
};

use deckhand_client::{Answer, Client, Heard, Place, Who};
use deckhand_protocol::{
    command::{
        Command, CommandName,
        automation::{PluginReport, PluginRun, PluginRunEnd, RunFailed, WentWell},
    },
    error::{ErrorCode, Refusal},
    json::Typed,
    limits::WORKER_SOURCE_BYTES_MAX,
    message::{Event, EventName, EventsSubscribe, Happened},
    plugin::{ManifestAction, WorkerSettings},
    text::{HostPath, Text},
};

use crate::{
    ask::{Asked, StayedAway, version},
    log::Log,
    sandbox::{self, Budget, Host, MISSED, Manifest, NoReply, Worker},
};

/// For the first link. A core with a lot to do has answered by then.
const COMES: Duration = Duration::from_secs(30);
/// For what the core answers by itself.
const ANSWERS: Duration = Duration::from_secs(5);
/// Nothing happens for so long at a time, and then it is waited for again.
const QUIET: Duration = Duration::from_secs(3600);
/// So many events can wait: here, and in the core for whoever missed some.
const WAITING_MAX: usize = 2 * 1024;

/// Until it is over, which is logged, in one line.
pub fn run(socket: &HostPath, settings: WorkerSettings, log: Log) {
    let name = settings.plugin.to_string();
    let Err(why) = live(socket, settings, &log);
    log.say(format!("[{name}] its worker has ended: {}", why.replace('\n', " ")));
}

/// A worker ends when its link is over for good (it was switched off, say), when it can't be loaded, or when the core doesn't
/// take a report. The core counts its failures, and nobody else.
///
/// **A run in which an answer stayed away says nothing about the worker** (`Asked`). It is logged, and reported neither as one that
/// failed nor as one that went well. A worker that is loaded meanwhile ends without a report, for nobody knows what it lacks: to start
/// it again is the core's.
fn live(socket: &HostPath, settings: WorkerSettings, log: &Log) -> Result<Infallible, String> {
    let WorkerSettings { plugin, package, token, source, actions, budget, events } = settings;
    let place = Place { socket: Path::new(socket.as_str()).into(), who: Who::Plugin { token, plugin: plugin.clone(), package }, version: version() };
    let core = Client::connect(place, Instant::now() + COMES).map_err(|why| why.to_string())?;
    let budget = Budget { memory_bytes: budget.memory_bytes.get() as usize, steps: budget.steps.get(), time: Duration::from_millis(budget.time_ms.into()) };
    let mut desk = Desk { core, asked: Asked::in_runs_of(budget.time), name: plugin.to_string(), log };
    let events: Option<Vec<String>> = events.map(|events| events.into_iter().map(|it| it.event.into_string()).collect());
    let manifest = Manifest { handlers: actions.iter().map(|it| handler_of(it).into()).collect(), events };
    let load = |desk: &mut Desk| {
        let name = format!("{plugin}/worker/main.js");
        let loaded = match source.len() {
            1..=WORKER_SOURCE_BYTES_MAX => Worker::load(&source, &name, &manifest, budget, desk),
            _ => Err(format!("a worker has 1 to {WORKER_SOURCE_BYTES_MAX} bytes, and this one {}", source.len())),
        };
        if let Some(StayedAway { command, known }) = desk.asked.unanswered() {
            return Err(format!("it can't be loaded now, through no fault of its own: {command}: {known}"));
        }
        loaded.map_err(|why| {
            let told = desk.failed(PluginRun::Load, &why).err().map(|why| format!(" (and the core wasn't told: {why})"));
            format!("it can't be loaded: {why}{}", told.unwrap_or_default())
        })
    };

    // (before it is loaded: so it misses nothing between what it reads then and what it hears later)
    if desk.core.welcome().has(CommandName::StateGet) {
        let only = manifest.events.as_deref().map(|events| EventName::ALL.iter().copied().filter(|name| sandbox::is_declared(Some(events), name.as_str())).collect());
        desk.core.listen(EventsSubscribe { only, session: None, project: None, harness: None, since: None }, Instant::now() + ANSWERS).map_err(|why| why.to_string())?;
    }
    let mut worker = load(&mut desk)?;
    let mut counts_anew = true;
    loop {
        // (events that came before can still wait here)
        if let Some(why) = desk.core.over() {
            return Err(why.to_string());
        }
        let Some(heard) = desk.hears(Instant::now() + QUIET)? else { continue };
        let ran = match &heard {
            Heard::Missed => worker.dispatch(MISSED, "{}", "", &mut desk),
            Heard::Event(event) => {
                let action = if let Happened::PluginAction(it) = &event.what { it.action.as_str() } else { "" };
                let handler = actions.iter().find(|it| it.id.as_str() == action).map_or(action, handler_of);
                worker.dispatch(event.what.name().as_str(), &told(event), handler, &mut desk)
            }
        };
        match (desk.asked.unanswered(), ran) {
            (Some(StayedAway { command, known }), _) => desk.log(&format!("{command}: {known} So this run counts neither as one that failed nor as one that went well.")),
            (None, Ok(ran)) if ran && counts_anew => {
                counts_anew = false;
                desk.reports(PluginRunEnd::Well(WentWell {}))?;
            }
            (None, Ok(_)) => {}
            (None, Err(why)) => {
                counts_anew = true;
                desk.failed(PluginRun::Handler, &why)?;
            }
        }
        if worker.is_dead() {
            desk.forgets()?;
            worker = load(&mut desk)?;
        }
    }
}

/// The name under which the worker has what this action does.
fn handler_of(action: &ManifestAction) -> &str {
    action.handler.as_ref().unwrap_or(&action.id).as_str()
}

/// An event as a handler sees it: what happened, with when.
fn told(event: &Event) -> String {
    let what = Typed::of(&event.what);
    let fields = what.text().strip_prefix('{').expect("it says which event it is");
    format!(r#"{{"at":{},{fields}"#, Typed::of(&event.at).text())
}

/// The core and the log, as one worker reaches them.
struct Desk<'a> {
    core: Client,
    asked: Asked,
    name: String,
    log: &'a Log,
}

impl Desk<'_> {
    fn hears(&mut self, until: Instant) -> Result<Option<Heard>, String> {
        self.core.next_event(until).map_err(|why| why.to_string())
    }
    /// What waits for an engine that is dead is told to nobody.
    fn forgets(&mut self) -> Result<(), String> {
        for _ in 0..WAITING_MAX {
            if self.hears(Instant::now())?.is_none() {
                break;
            }
        }
        Ok(())
    }
    fn failed(&mut self, during: PluginRun, why: &str) -> Result<(), String> {
        let error = Text::new(why).expect("the sandbox cuts its errors");
        self.reports(PluginRunEnd::Failed(RunFailed { during, error }))
    }
    /// An error: the core doesn't answer, or doesn't take it. Whoever isn't counted runs no more.
    fn reports(&mut self, ended: PluginRunEnd) -> Result<(), String> {
        match self.core.call(PluginReport { ended, plugin: None }, Instant::now() + ANSWERS) {
            Ok(Answer::Done(_)) => Ok(()),
            Ok(Answer::Refused(refusal)) => Err(refusal.to_string()),
            Ok(Answer::Asks(_)) => Err("the user is asked about a report".into()),
            Err(unanswered) => Err(unanswered.to_string()),
        }
    }
}

impl Host for Desk<'_> {
    fn call(&mut self, command: Command, until: Instant) -> Result<String, NoReply> {
        // Its own word would begin the count of its failures anew.
        if let Command::PluginReport(_) = command {
            return Err(Refusal::new(ErrorCode::Unsupported, "Deckhand says itself how a run of a worker ended.").into());
        }
        self.asked.ask(Ok(&mut self.core), command, until)
    }
    fn log(&mut self, line: &str) {
        self.log.say(format!("[{}] {line}", self.name));
    }
}
