//! A domain for the engine's own tests, so that they don't change with a real one. What it does is written in the text of
//! a `terminal.send_text`: `set a 1; act build; set a 2`. After whatever waits, the rest is done in the next step.

use std::{fmt::Debug, marker::PhantomData, time::Duration};

use deckhand_holder_wire::{
    ChildKey,
    launch::{Confinement, Launch, Role, Size},
    message::ToHolder,
};
use deckhand_protocol::{
    authority::{Is, Target},
    caller::Caller,
    command::{
        Command,
        desk::{Done, NoticeKind, TerminalSendText},
        files::{DiskHasNothing, OnDisk},
        pages::{BrowserUpload, BrowserWait, LoadedEvent, PageEvent},
    },
    error::{ErrorCode, Refusal},
    id::{AskId, TabId},
    message::{CallWhat, CopySecret, CopyText, OpenOutside},
    policy::Reach,
    table::Table,
    text::{Line, Secret, Text, Wall},
    view::{AskRow, Asked, AskedInTerminal, ViewName, Views},
};

use crate::{
    activity,
    engine::{
        Cx, On, Outcome, Step, Unasked, Warning,
        command::{AnyCommand, Told, told},
        io::{Effect, LinkId, Outside, Pool, Save, Work},
        on,
    },
    model::{Domain, News as AnyNews, place::Place, rows::state},
    tables,
    terminal::{self, Fate},
    views::See,
};

state! {
    pub struct Probe {
        rows: Kept<String, String> = "probe",
        live: Live<String, String>,
        loose: Loose<String, String>,
    }
}
#[derive(Debug)]
pub enum News {}

impl Probe {
    pub fn row(&self, key: &str) -> Option<&str> {
        self.rows.get(&key.into()).map(|row| &**row)
    }
    pub fn live(&self, key: &str) -> Option<&str> {
        self.live.get(&key.into()).map(|row| &**row)
    }
    pub fn set(&mut self, key: &str, row: &str) {
        self.rows.insert(key.into(), row.into());
    }
    pub fn unset(&mut self, key: &str) {
        self.rows.remove(&key.into());
    }
    pub fn forget(&mut self, key: &str) {
        self.live.remove(&key.into());
    }
    pub fn loose(&self, key: &str) -> Option<&str> {
        self.loose.get(key).map(|row| &**row)
    }
}
impl Domain for Probe {
    /// Work of its own: `live["due"]` is a job that it wants to begin.
    fn next(&self, now: crate::engine::Now) -> Option<deckhand_holder_wire::Moment> {
        self.rows.get(&"due".into()).map(|_| now.mono)
    }
    fn due(cx: &mut Cx<'_>) {
        if let Some(script) = cx.model.probe.rows.remove(&"due".into()) {
            does(cx, &script);
        }
    }
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        match news {
            AnyNews::Links(news) => drop(cx.model.probe.live.insert("links".into(), format!("{news:?}"))),
            AnyNews::Terminals(news) => {
                let before = cx.model.probe.live("holder").map_or(String::new(), |all| format!("{all}\n"));
                cx.model.probe.live.insert("holder".into(), format!("{before}{news:?}"));
                a_start_is_over(cx, news);
            }
            _ => {}
        }
    }
}
/// A job that nobody asked for, and what is done after it.
pub fn begin(cx: &mut Cx<'_>, job: &str, then: &str) -> Result<(), Refusal> {
    cx.begin(on::work(Acts(job.into())), Rest::<String>(then.into(), PhantomData))
}
/// The same for a new file.
pub fn begin_to_save(cx: &mut Cx<'_>, to: &str, text: &str) -> Result<(), Refusal> {
    cx.begin(on::work(a_new_file(to, text)), Rest::<deckhand_files::save::Saved>(String::new(), PhantomData))
}
fn a_new_file(to: &str, text: &str) -> Save {
    Save { to: Place::new(to).unwrap(), text: text.as_bytes().into(), instead_of: OnDisk::Nothing(DiskHasNothing {}) }
}
pub fn does(cx: &mut Cx<'_>, script: &str) {
    run(cx, script).map(drop).expect("nobody hears of a refusal");
}

/// A question of its own, beside the engine's.
pub fn in_confirmations(see: &See<'_>, all: &mut Table<AskId, AskRow>) {
    let Some(ask) = see.model.probe.row("question").map(|id| id.parse().unwrap()) else { return };
    let asked = Asked::Terminal(AskedInTerminal { question: Line::new("Go on?").unwrap() });
    all.0.insert(ask, AskRow { ask, by: Caller::Core {}, at: Wall::at(0), asked, until: None, project: None, session: None, tab: None });
}

/// One view is there or isn't, as `recoverable` says, whoever makes it.
pub fn comes_or_goes(view: ViewName, see: &See<'_>, into: &mut Views) {
    if view == ViewName::Recoverable
        && let Some(is_there) = see.model.probe.row("recoverable")
    {
        into.recoverable = (is_there == "yes").then(Table::default);
    }
}

pub fn a_script(script: &str) -> Command {
    TerminalSendText { tab: TabId::here(1), text: Text::new(script).unwrap(), submit: None, generated: None }.into()
}
/// Every command as it is, but for the one that is a script.
pub(crate) fn handlers(command: &Command) -> &dyn AnyCommand {
    match command {
        Command::TerminalSendText(_) => &Script,
        Command::SkillScope(_) => &Granted,
        other => tables::handlers(other),
    }
}
/// (Its text is in the command that is run.)
struct Script;
/// `gone`, `far` and `lost` say what a script finds. One that begins with `of x` finds `gone.x` and so on instead.
fn found<'a>(cx: &'a Cx<'_>, what: &str) -> Option<&'a str> {
    let script = cx.command_text();
    let of = script.strip_prefix("of ").and_then(|rest| rest.split(';').next());
    cx.model.probe.row(&of.map_or(what.into(), |of| format!("{what}.{of}")))
}
impl AnyCommand for Script {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if found(cx, "gone").is_some() {
            return Err(Refusal::new(ErrorCode::NotFound, "There is no such thing any more."));
        }
        let at = if found(cx, "far").is_some() { Reach::AllLocal } else { Reach::OwnSession };
        Ok(Target::new(at, Is::Thing { started: true, taken_over: false }))
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        // `lost` is what would be lost, and `title` what it is called just now
        let lost = found(cx, "lost")?;
        Some(Warning::new(&lost, format!("{} would be lost.", cx.model.probe.row("title").unwrap_or(lost))))
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        "Do it?".into()
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        let script = cx.command_text();
        run(cx, &script).map(told)
    }
}

/// Something that a grant can cover: `grant` says whether one does.
struct Granted;
impl AnyCommand for Granted {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: cx.model.probe.row("grant").is_some() }))
    }
    fn warns(&self, _: &Cx<'_>) -> Option<Warning> {
        None
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        "Write it?".into()
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        run(cx, "granted at first; look skill; granted then").map(told)
    }
}

/// The rest of a script, once a `C` came.
pub struct Rest<C>(String, PhantomData<fn() -> C>);
impl<C> PartialEq for Rest<C> {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}
impl<C> Clone for Rest<C> {
    fn clone(&self) -> Self {
        Self(self.0.clone(), PhantomData)
    }
}
impl<C> Debug for Rest<C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}
impl<C: Debug + 'static> Step for Rest<C> {
    type Came = C;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<C, Refusal>) -> Outcome<Done> {
        // `or`: it goes on with this if it didn't come
        match (came, self.0.split_once(" or ")) {
            (Ok(_), Some((rest, _))) => run(cx, rest),
            (Ok(_), None) => run(cx, &self.0),
            (Err(_), Some((_, rest))) => run(cx, rest),
            (Err(refusal), None) => Err(refusal),
        }
    }
}

impl<C: Debug + 'static> Unasked for Rest<C> {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.model.probe.row("unwanted").is_none()
    }
}

fn run(cx: &mut Cx<'_>, script: &str) -> Outcome<Done> {
    let mut rest = script;
    while !rest.is_empty() {
        // (`do (…)`: what is in the brackets is another command's)
        let end = if rest.starts_with("do (") { rest.find(')').map(|at| at + 1) } else { rest.find(';') };
        let (this, after) = rest.split_at(end.unwrap_or(rest.len()));
        let after = after.trim_start_matches(';');
        rest = after.trim_start();
        let (what, with) = this.trim().split_once(' ').unwrap_or((this.trim(), ""));
        let two = || with.split_once(' ').unwrap_or((with, ""));
        match what {
            "set" => drop(cx.model.probe.rows.insert(two().0.into(), two().1.into())),
            "unset" => drop(cx.model.probe.rows.remove(&with.into())),
            "live" => drop(cx.model.probe.live.insert(two().0.into(), two().1.into())),
            "loose" => drop(cx.model.probe.loose.insert(two().0.into(), two().1.into())),
            "bell" => activity::post(cx, NoticeKind::Finished, with, None),
            "see" => drop(cx.see().file(&Place::new(with).unwrap())),
            "of" => {}
            "granted" => {
                let granted = cx.granted().to_string();
                cx.model.probe.set(with, &granted);
            }
            "after" => {
                let after = format!("{:?}", cx.came_after());
                cx.model.probe.set(with, &after);
            }
            // (it begins itself again, in the same turn)
            "round" => {
                cx.end(&String::new(), |step: &Rest<String>| step.0 == "round");
                cx.begin(on::word::<String>(Duration::from_secs(30)), Rest::<String>("round".into(), PhantomData))?;
            }
            "page" => {
                let wait = BrowserWait { tab: TabId::here(1), until: PageEvent::Loaded(LoadedEvent {}), timeout_ms: with.parse().ok() };
                return go_on(cx, on::window(TabId::here(1), wait), rest);
            }
            "upload" => {
                let upload = BrowserUpload { tab: TabId::here(1), selector: Line::new("input").unwrap(), paths: vec![] };
                return go_on(cx, on::window(TabId::here(1), upload), rest);
            }
            "forgets" => drop(go_on(cx, on::work(Looks(with.into())), "")?),
            "refuse" => return Err(Refusal::new(ErrorCode::NotNow, with)),
            "panic" => panic!("as the test wants"),
            "end" => cx.end(&with.to_string(), |step: &Rest<String>| step.0.split(';').any(|word| word.trim().strip_prefix(with).is_some_and(|rest| rest.is_empty() || rest.starts_with(' ')))),
            "begin" => begin(cx, with, "")?,
            "wait" => return go_on(cx, on::word::<String>(Duration::from_secs(30)), rest),
            "copy" => return go_on(cx, on::call(None, CallWhat::CopyText(CopyText { text: Text::new(with).unwrap() })), rest),
            // (somebody else is named, and it must not go there)
            "secret" => {
                let what = CallWhat::CopySecret(CopySecret { secret: Secret::new("s3"), clear_ms: 1.into() });
                return go_on(cx, on::call(with.parse().map(LinkId).ok(), what), rest);
            }
            "open" => return go_on(cx, on::call(None, CallWhat::OpenOutside(OpenOutside { url: Line::new(with).unwrap() })), rest),
            "do" => return go_on(cx, on::command(a_script(with.trim_matches(['(', ')']))), rest),
            "look" => return go_on(cx, on::work(Looks(with.into())), rest),
            "act" => return go_on(cx, on::work(Acts(with.into())), rest),
            // (a program with this number for its key)
            "start" => return start(cx, with, rest),
            // (a new file)
            "save" => return go_on(cx, on::work(a_new_file(two().0, two().1)), rest),
            other => panic!("a script can't {other}"),
        }
    }
    Ok(Done {}.into())
}
/// The holder starts a program. The rest is done once it is known to run.
fn start(cx: &mut Cx<'_>, key: &str, rest: &str) -> Outcome<Done> {
    let child = key.parse().ok().and_then(ChildKey::new).expect("a number");
    if !cx.holder_has_room() {
        return Err(Refusal::new(ErrorCode::NotNow, "Nobody can start it now."));
    }
    let size = Size { columns: 80, rows: 24, width: 0, height: 0 };
    let launch = Launch { argv: vec!["/bin/sh".into()], env: vec![], cwd: String::new(), label: "1.0-ab".into(), role: Role::Terminal(size), confinement: Confinement };
    cx.tell_holder(&ToHolder::Spawn { key: child, launch }, Effect::Acts).expect("it fits");
    cx.wait(on::word(Duration::from_secs(30)), Started { child, rest: rest.into() })
}
#[derive(Debug, Clone, PartialEq)]
struct Started {
    child: ChildKey,
    rest: String,
}
impl Step for Started {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Result<(), Refusal>, Refusal>) -> Outcome<Done> {
        came??;
        run(cx, &self.rest)
    }
}
fn a_start_is_over(cx: &mut Cx<'_>, news: &terminal::News) {
    let never = || Err(Refusal::new(ErrorCode::NotNow, "It never ran."));
    match news {
        terminal::News::Started { child, fate: Fate::Ran(_) } => cx.end(&Ok(()), |step: &Started| step.child == *child),
        terminal::News::Started { child, fate: Fate::Failed { .. } } | terminal::News::Refused { child, .. } => cx.end(&never(), |step: &Started| step.child == *child),
        terminal::News::Attached { holder, children } => {
            // What the list doesn't have never came there. Unless it was told another holder: then nobody knows.
            let same = cx.model.probe.live.insert("instance".into(), format!("{holder:?}")).is_some_and(|before| before == format!("{holder:?}"));
            let gone = if same { never() } else { Err(Refusal::new(ErrorCode::Interrupted, "Whoever was to start it is gone.")) };
            cx.end(&gone, |step: &Started| !children.iter().any(|(key, _)| *key == step.child));
            for (child, fate) in children {
                a_start_is_over(cx, &terminal::News::Started { child: *child, fate: *fate });
            }
        }
        _ => {}
    }
}
fn go_on<C: Debug + 'static>(cx: &mut Cx<'_>, on: On<C>, rest: &str) -> Outcome<Done> {
    cx.wait(on, Rest::<C>(rest.into(), PhantomData))
}

#[derive(Debug, PartialEq)]
struct Looks(String);
impl Work for Looks {
    type Made = String;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, _: &mut dyn Outside) -> Result<String, Refusal> {
        Ok(self.0)
    }
}
#[derive(Debug, PartialEq)]
struct Acts(String);
impl Work for Acts {
    type Made = String;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<String, Refusal> {
        if outside.cancelled() { Err(Refusal::new(ErrorCode::Interrupted, "It was stopped half way.")) } else { Ok(self.0) }
    }
}
