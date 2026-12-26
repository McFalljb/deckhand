//! A domain for the engine's own tests, so that they don't change with a real one. What it does is written in the text of
//! a `terminal.send_text`: `set a 1; act build; set a 2`. After whatever waits, the rest is done in the next step.

use std::{
    collections::BTreeMap,
    fmt::{Debug, Display},
    marker::PhantomData,
    time::Duration,
};

use deckhand_files::save::Saved;
use deckhand_holder_wire::{ChildKey, launch::Role};
use deckhand_protocol::{
    activity::NonEmpty,
    agent::{Reply, ReplyNews},
    authority::{Is, Target},
    caller::{Caller, Placement},
    command::{
        Command,
        agents::Tone,
        desk::{Done, NoticeKind, TerminalSendText},
        files::{DiskHasNothing, OnDisk},
        library::LedgerKind,
        pages::{BrowserUpload, BrowserWait, LoadedEvent, PageEvent},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, MailId, ServiceId, SessionId, TabId},
    message::{CallWhat, CopySecret, CopyText, CoreMessage, OpenOutside, Toast},
    number::Positive,
    policy::Reach,
    table::Table,
    text::{FileArg, Line, Secret, SomeLine, Text, Wall, WebAddress},
    view::{AskRow, Asked, AskedInTerminal, ViewName, Views},
};

use crate::{
    activity::{self, Answer},
    engine::{
        self, Cx, On, Outcome, Step, Unasked, Warning,
        command::{AnyCommand, Told, told},
        io::{
            Effect, LinkId, Outside, Pool, Save, Work,
            files::{Found, Item, Last, New, NewFile, NewFolder},
        },
        links::News::Came,
        on,
    },
    harness,
    launch::{self, Env, For, LaunchPlan, Speaker, Speaks, Spec},
    ledger,
    model::{
        Domain, Model, News as AnyNews,
        place::{Place, Way, Words},
        rows::{Rows, state},
    },
    tables,
    views::See,
};

state! {
    pub struct Probe {
        rows: Kept<String, String> = "probe",
        live: Live<String, String>,
        loose: Loose<String, String>,
        /// What `engine::stand_in` was told to show.
        shows: Live<ViewName, Views>,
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
    pub fn set_live(&mut self, key: &str, row: &str) {
        self.live.insert(key.into(), row.into());
    }
    pub fn unset(&mut self, key: &str) {
        self.rows.remove(&key.into());
    }
    pub fn forget(&mut self, key: &str) {
        self.live.remove(&key.into());
    }
    /// A browser or another machine, which the domains that pair them don't know yet. `None`: not any more.
    pub fn pair(&mut self, who: &impl Display, key: Option<&str>) {
        let who = format!("paired {who}");
        match key {
            Some(key) => self.set(&who, key),
            None => self.unset(&who),
        }
    }
    pub fn key_of(&self, who: &impl Display) -> Option<&str> {
        self.row(&format!("paired {who}"))
    }
    pub(crate) fn shows(&self) -> &Rows<ViewName, Views> {
        &self.shows
    }
    pub(crate) fn show(&mut self, view: ViewName, it: Option<Views>) {
        match it {
            Some(it) => drop(self.shows.insert(view, it)),
            None => drop(self.shows.remove(&view)),
        }
    }
    /// What was said of texts for an agent's terminal, each by its number.
    #[cfg(test)]
    pub fn composed(&self) -> Vec<(u64, harness::How)> {
        use harness::How::{Dropped, Taken, Unsure};
        let how = |how: &str| [Taken, Dropped, Unsure].into_iter().find(|it| format!("{it:?}") == how).expect("one of them");
        self.live("composed").unwrap_or_default().lines().map(|line| line.split_once(' ').map(|(n, is)| (n.parse().unwrap(), how(is))).unwrap()).collect()
    }
    pub fn loose(&self, key: &str) -> Option<&str> {
        self.loose.get(key).map(|row| &**row)
    }
}
impl Domain for Probe {
    /// Work of its own: `live["due"]` is a job that it wants to begin.
    fn next(model: &Model, now: crate::engine::Now) -> Option<deckhand_holder_wire::Moment> {
        model.probe.rows.get(&"due".into()).map(|_| now.mono)
    }
    fn keeps_awake(&self, _: crate::engine::Now) -> bool {
        self.row("awake").is_some()
    }
    fn due(cx: &mut Cx<'_>) {
        if let Some(script) = cx.model.probe.rows.remove(&"due".into()) {
            does(cx, &script);
        }
    }
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        match news {
            AnyNews::Links(news) => {
                if let Came(link) = news
                    && cx.model.probe.row("greets").is_some()
                {
                    cx.send(*link, CoreMessage::Toast(Toast { text: Line::new("Hello").unwrap(), tone: Tone::Info }));
                }
                cx.model.probe.live.insert("links".into(), format!("{news:?}"));
            }
            AnyNews::Terminals(news) => {
                let before = cx.model.probe.live("holder").map_or(String::new(), |all| format!("{all}\n"));
                cx.model.probe.live.insert("holder".into(), format!("{before}{news:?}"));
            }
            AnyNews::Launches(news) => launched(cx, news),
            AnyNews::Ledger(news) => {
                let before = cx.model.probe.live("ledger").map_or(String::new(), |all| format!("{all}\n"));
                cx.model.probe.live.insert("ledger".into(), format!("{before}{news:?}"));
            }
            AnyNews::Memory(news) => {
                let before = cx.model.probe.live("memory").map_or(String::new(), |all| format!("{all}\n"));
                cx.model.probe.live.insert("memory".into(), format!("{before}{news:?}"));
            }
            AnyNews::Settings(news) if cx.model.probe.row("listens").is_some() => {
                let before = cx.model.probe.live("settings").map_or(String::new(), |all| format!("{all}\n"));
                cx.model.probe.set_live("settings", &format!("{before}{news:?}"));
            }
            AnyNews::Activity(activity::News::Rang { notice, again, .. }) if cx.model.probe.row("listens").is_some() => {
                let before = cx.model.probe.live("rang").map_or(String::new(), |all| format!("{all}\n"));
                cx.model.probe.set_live("rang", &format!("{before}{:?}{}", notice.kind, if *again { " again" } else { "" }));
            }
            AnyNews::Harnesses(harness::News::Composed { held, how }) => {
                let before = cx.model.probe.live("composed").map_or(String::new(), |all| format!("{all}\n"));
                cx.model.probe.set_live("composed", &format!("{before}{} {how:?}", held.1));
            }
            AnyNews::Activity(activity::News::Untold(agent)) => cx.model.probe.set_live("untold", &agent.to_string()),
            _ => {}
        }
    }
}
/// Whose program the row `child.2`, `child.agent-3` or `child.u/web` names: that of tab 2, of agent 3 without a tab, or of a service.
pub fn owner(row: &str) -> launch::Owner {
    let (_, whose) = row.split_once('.').expect("a kind and an owner");
    if let Some(agent) = whose.strip_prefix("agent-") {
        return launch::Owner::Agent(AgentId::here(agent.parse::<u64>().unwrap()));
    }
    whose.parse::<u64>().map_or_else(|_| launch::Owner::Service(ServiceId::named(whose).unwrap()), |tab| launch::Owner::Tab(TabId::here(tab)))
}
/// Whose agent a script starts.
pub const AGENT: u64 = 7;
pub fn spec() -> Spec {
    let place = |path: &str| Place::new(path).unwrap();
    Spec { program: place("/home/ada/bin/pi"), args: vec!["--key".into(), "an argument's secret".into()], folder: place("/w/site"), env: Env { is_for: For::User, sets: BTreeMap::new() } }
}
pub fn plan(speaker: Speaker) -> LaunchPlan {
    let speaks = Speaks { speaker, tab: Some(TabId::here(1)), session: Some(SessionId::here(1)) };
    LaunchPlan { spec: spec(), role: Role::Stdio, placement: Placement::Host, speaks: Some(speaks) }
}
/// `child.2`: tab 2 has a program from now on. `next.2`: it has another as soon as that runs. `child.u/web`: a service has it.
pub fn launch(cx: &mut Cx<'_>, row: &str, plan: LaunchPlan) -> Result<ChildKey, Refusal> {
    let child = launch::start(cx, owner(row), plan)?;
    cx.model.probe.set(row, &child.get().to_string());
    Ok(child)
}
/// Whoever has a program here doesn't want it any more: `child.2`. Whether there was one.
pub fn closes(cx: &mut Cx<'_>, row: &str) -> bool {
    let Some(child) = cx.model.probe.rows.remove(&row.into()) else { return false };
    launch::let_go(cx, ChildKey::new(child.parse().unwrap()).unwrap());
    true
}
/// Of whom this core has said that there is no program any more.
pub fn gone(model: &Model) -> impl Iterator<Item = ChildKey> {
    model.probe.live("gone").unwrap_or_default().lines().map(|child| ChildKey::new(child.parse().unwrap()).unwrap())
}
/// It owns programs. A row `child.2` is the key of the one that tab 2 has, and `next.2` of one that takes its place once it runs,
/// and only then. With a row `keeps` a tab stays when its program is over. Else both go, as with a service. `live["launched"]` is
/// all that was heard, and `live["gone"]` of which there is no program any more.
fn launched(cx: &mut Cx<'_>, news: &launch::News) {
    use launch::News as L;
    let nobody_knows = || Refusal::new(ErrorCode::Interrupted, "Nobody can tell how it went.");
    let (child, whose, how, came) = match news {
        L::Runs { child, owner, program } => (*child, owner, format!("runs {} {}", program.pid, program.started), Ok(())),
        L::Failed { child, owner, why } => (*child, owner, format!("failed {}", why.code()), Err(why.clone())),
        L::Over { child, owner, exit } => (*child, owner, format!("over {exit:?}"), Err(nobody_knows())),
        L::Gone(child) => {
            assert_eq!(launch::may_run(cx.model, *child), launch::MayRun::No, "it is gone, they say");
            let before = cx.model.probe.live("gone").map_or(String::new(), |all| format!("{all}\n"));
            return cx.model.probe.set_live("gone", &format!("{before}{}", child.get()));
        }
    };
    let before = cx.model.probe.live("launched").map_or(String::new(), |all| format!("{all}\n"));
    cx.model.probe.live.insert("launched".into(), format!("{before}{} {how}", child.get()));
    cx.end(&came, |step: &Started| step.0 == child);

    let rows = &mut cx.model.probe.rows;
    let has = |(name, row): &(&String, &String)| (name.starts_with("child.") || name.starts_with("next.")) && **row == child.get().to_string();
    let Some(name) = rows.iter().find(has).map(|(name, _)| name.clone()) else {
        // (what the news before this one said had it let go of, or it is one of `sessions`)
        let is_an_agents = matches!(whose, launch::Owner::Tab(tab) if cx.model.sessions.tab(*tab).is_ok_and(|tab| tab.agent.is_some()));
        return assert!(is_an_agents || cx.model.launch.get(child).is_none(), "nobody has it, and it isn't let go of");
    };
    assert_eq!(*whose, owner(&name), "news of {name} for somebody else");
    let goes = match (news, name.strip_prefix("next.")) {
        (L::Runs { .. }, Some(tab)) => rows.insert(format!("child.{tab}"), child.get().to_string()).map(|old| ChildKey::new(old.parse().unwrap()).unwrap()),
        (L::Runs { .. }, None) => return,
        (L::Over { .. }, None) if rows.get(&"keeps".into()).is_some() => return,
        (L::Over { .. }, _) => Some(child),
        (L::Failed { .. } | L::Gone(_), _) => None,
    };
    rows.remove(&name);
    goes.into_iter().for_each(|child| launch::let_go(cx, child));
}
/// Whoever wants to hear how a start went: `start child.1`.
#[derive(Debug, Clone, PartialEq)]
struct Started(ChildKey);
impl Step for Started {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came??;
        Ok(Done {}.into())
    }
}
/// A job that nobody asked for, and what is done after it.
pub fn begin(cx: &mut Cx<'_>, job: &str, then: &str) -> Result<(), Refusal> {
    cx.begin(on::work(Acts(job.into())), Rest::<String>(then.into(), PhantomData))
}
/// The same for a new file.
pub fn begin_to_save(cx: &mut Cx<'_>, to: &str, text: &str) -> Result<(), Refusal> {
    cx.begin(on::work(a_new_file(to, text)), Rest::<Saved>(String::new(), PhantomData))
}
/// The same for a change of files that a script can't say.
pub fn begin_to_change(cx: &mut Cx<'_>, change: ledger::Change, then: &str) -> Result<(), Refusal> {
    let on = ledger::change(cx, change)?;
    cx.begin(on, Rest(then.into(), PhantomData))
}
/// The same for a page that the window opens outside.
pub fn begin_to_open(cx: &mut Cx<'_>, url: &str, then: &str) -> Result<(), Refusal> {
    cx.begin(on::call(None, CallWhat::OpenOutside(OpenOutside { url: WebAddress::new(url).unwrap() })), Rest(then.into(), PhantomData))
}
fn a_new_file(to: &str, text: &str) -> Save {
    Save { to: Place::new(to).unwrap(), text: text.as_bytes().into(), instead_of: OnDisk::Nothing(DiskHasNothing {}), within: None }
}
/// Whatever a script waits for ends with this, if the rest of it is this.
pub fn ends_with(cx: &mut Cx<'_>, rest: &str, why: &Refusal) {
    cx.end_with(why, |step: &Rest<String>| step.0.contains(rest));
    cx.end_with(why, |step: &Rest<deckhand_protocol::json::Typed>| step.0.contains(rest));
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

/// Each with its answer, if that has come.
fn questions_of(model: &Model, agent: AgentId) -> impl Iterator<Item = (String, Option<String>)> {
    let all = model.probe.live("owed").unwrap_or_default().to_string();
    let its: Vec<_> =
        all.lines().filter_map(|line| line.strip_prefix(&format!("{agent} "))).map(|line| line.split_once(' ').map_or((line.into(), None), |(mail, said)| (mail.into(), Some(said.into())))).collect();
    its.into_iter()
}
/// The domains that stand above `activity`: `live["tab_9"]` is a tab without an agent, like `working The shell`, and a line `agt_1 mail_3`
/// in `live["owed"]` is a question of agent 1 that is still to be answered. With an answer behind it, that has come: `agt_1 mail_3 Yes`.
pub struct Above;
impl activity::Tabs for Above {
    fn look(&self, see: &See<'_>, tab: TabId) -> Option<activity::Tab> {
        let (mark, title) = see.model.probe.live(&tab.to_string())?.split_once(' ').expect("a dot and a title");
        let is = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
        Some(activity::Tab { mark: serde_json::from_value(mark.into()).unwrap(), title: Line::new(title).unwrap(), target: Target::new(Reach::OwnSession, is) })
    }
}
impl activity::Answered for Above {
    fn answer(&self, model: &Model, agent: AgentId, to: &MailId) -> Answer {
        let its = questions_of(model, agent).find(|(mail, _)| *mail == to.to_string());
        its.map_or(Answer::NotYours, |(_, said)| match said {
            None => Answer::ToCome,
            Some(said) => Answer::Over(ReplyNews { mail: *to, from: agent, reply: Reply::Text(Text::new(said).unwrap()) }),
        })
    }
    fn is_owed(&self, model: &Model, agent: AgentId) -> bool {
        questions_of(model, agent).any(|(_, said)| said.is_none())
    }
}

/// One view is there or isn't, as `recoverable` says, whoever makes it.
pub fn comes_or_goes(view: ViewName, see: &See<'_>, into: &mut Views) {
    engine::stand_in::shows(view, see, into);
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
/// `gone`, `far`, `lost` and `is` say what a script finds. One that begins with `of x` finds `gone.x` and so on instead.
fn found<'a>(cx: &'a Cx<'_>, what: &str) -> Option<&'a str> {
    let script = cx.command_text();
    let of = script.strip_prefix("of ").and_then(|rest| rest.split(';').next());
    cx.model.probe.row(&of.map_or(what.into(), |of| format!("{what}.{of}")))
}
impl AnyCommand for Script {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        if found(cx, "gone").is_some_and(|how| how != "once begun" || !cx.has_begun()) {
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
    fn asks(&self, cx: &Cx<'_>) -> String {
        // `is`: what stands behind the name that it was given
        found(cx, "is").map_or("Do it?".into(), |it| format!("Do it to {it}?"))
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
        // `or`: it goes on with this if it didn't come, where `WHY` is with which code
        match (came, self.0.split_once(" or ")) {
            (Ok(_), Some((rest, _))) => run(cx, rest),
            (Ok(_), None) => run(cx, &self.0),
            (Err(why), Some((_, rest))) => run(cx, &rest.replace("WHY", why.code().as_str())),
            (Err(refusal), None) => Err(refusal),
        }
    }
}

/// What a script waits for with `part x`. `live["x"]` says whether it still did when that came.
#[derive(Debug, Clone, PartialEq)]
pub struct Part(pub String);
impl Step for Part {
    type Came = String;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<String, Refusal>) -> Outcome<Done> {
        let how = came.as_ref().map_or_else(|why| why.code().as_str(), |_| "done");
        let is_awaited = cx.is_awaited::<String>(&self.0);
        cx.model.probe.set_live(&self.0, &format!("{how}, awaited: {is_awaited}"));
        cx.end_of(&self.0, &came);
        Ok(Done {}.into())
    }
}
impl Unasked for Part {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<String>(&self.0))
    }
}

/// The rest of a script, if the file was written. Else it is refused, as whoever saves a text says it.
#[derive(Debug, Clone, PartialEq)]
struct Saves(String);
impl Step for Saves {
    type Came = Saved;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saved, Refusal>) -> Outcome<Done> {
        match came? {
            Saved::Saved(_) | Saved::NotKept(..) => run(cx, &self.0),
            Saved::Untouched(_) | Saved::KeptBeside(..) => Err(Refusal::new(ErrorCode::NoAccess, "The file wasn't saved.")),
        }
    }
}

/// Whatever comes of a wait, in one word under this name in `live`: `ok`, or why not.
#[derive(Debug, Clone, PartialEq)]
pub struct Notes(pub String);
impl Step for Notes {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        cx.model.probe.set_live(&self.0, &came.map_or_else(|why| why.code().to_string(), |()| "ok".into()));
        Ok(Done {}.into())
    }
}
impl Unasked for Notes {
    fn still(&self, _: &Cx<'_>) -> bool {
        true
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
            "lasts" => cx.lasts(),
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
                let wait = BrowserWait { tab: TabId::here(1), until: PageEvent::Loaded(LoadedEvent {}), timeout_ms: with.parse().ok().and_then(Positive::new) };
                return go_on(cx, on::window(TabId::here(1), wait), rest);
            }
            "upload" => {
                let upload = BrowserUpload { tab: TabId::here(1), selector: SomeLine::new("input").unwrap(), paths: NonEmpty::new(vec![FileArg::new("a.txt").unwrap()]).unwrap() };
                return go_on(cx, on::window(TabId::here(1), upload), rest);
            }
            "forgets" => drop(go_on(cx, on::work(Looks(with.into())), "")?),
            "refuse" => return Err(Refusal::new(ErrorCode::NotNow, with)),
            "panic" => panic!("as the test wants"),
            "end" => cx.end(&with.to_string(), |step: &Rest<String>| step.0.contains(with)),
            "begin" => begin(cx, with, "")?,
            "start" => {
                // (whose it is stands in its arguments, for whoever looks at what the holder is told)
                let mut plan = plan(Speaker::Agent(AgentId::here(AGENT)));
                plan.spec.args.push(with.into());
                let child = launch(cx, with, plan)?;
                return cx.wait(on::word(launch::WAIT), Started(child));
            }
            // (a job of nobody's, for whoever waits for the end of it)
            "part" => {
                cx.begin(on::work(Acts(with.into())), Part(with.into()))?;
                return go_on(cx, on::end_of::<String>(&with, Duration::from_secs(60)), rest);
            }
            // (`change /w/a:x>y & /w/n~old>new`: see `parts`. With `purge` nothing of it is kept)
            "change" | "purge" if with.contains("=>") => return cx.wait(on::work(Sees(with.into())), Changes { what: this.trim().into(), rest: rest.into() }),
            "change" | "purge" => return changes(cx, what == "change", with, vec![], rest),
            // (something that is only in the store, and that an undo sets back)
            "choose" => {
                let before = cx.model.probe.row(two().0).unwrap_or("-").to_string();
                cx.model.probe.set(two().0, two().1);
                let what = Line::new(two().0).unwrap();
                ledger::chosen(cx, LedgerKind::Prompt, Line::new("chosen").unwrap(), what, a_script(&format!("choose {} {before}", two().0)));
            }
            "wait" => return go_on(cx, on::word::<String>(Duration::from_secs(30)), rest),
            "copy" => return go_on(cx, on::call(None, CallWhat::CopyText(CopyText { text: Text::new(with).unwrap() })), rest),
            // (somebody else is named, and it must not go there)
            "secret" => {
                let what = CallWhat::CopySecret(CopySecret { secret: Secret::new("s3"), clear_ms: 1.into() });
                return go_on(cx, on::call(with.parse().map(LinkId).ok(), what), rest);
            }
            "open" => return go_on(cx, on::call(None, CallWhat::OpenOutside(OpenOutside { url: WebAddress::new(with).unwrap() })), rest),
            "do" => return go_on(cx, on::command(a_script(with.trim_matches(['(', ')']))), rest),
            "look" => return go_on(cx, on::work(Looks(with.into())), rest),
            "act" => return go_on(cx, on::work(Acts(with.into())), rest),
            // (a new file)
            "save" => return cx.wait(on::work(a_new_file(two().0, two().1)), Saves(rest.into())),
            other => panic!("a script can't {other}"),
        }
    }
    Ok(Done {}.into())
}
fn go_on<C: Debug + 'static>(cx: &mut Cx<'_>, on: On<C>, rest: &str) -> Outcome<Done> {
    cx.wait(on, Rest::<C>(rest.into(), PhantomData))
}

/// What a script wants changed, in parts with ` & ` between them. `/w/a:x>y`: a file that says x is to say y, where `-` is nothing and
/// `{a=x,b/c=y}` a folder with these files. `/w/n~x>y`: one line of a file. `/w/a=>/w/b`: it moves, as somebody `saw` it.
fn parts(text: &str, saw: Vec<Item>) -> Vec<ledger::Part> {
    let place = |path: &str| Place::new(path).unwrap();
    let line = |text: &str| (text != "-").then(|| text.as_bytes().into());
    let mut saw = saw.into_iter();
    let part = |part: &str| {
        if let Some((_, to)) = part.split_once("=>") {
            return ledger::Part::Move { item: saw.next().expect("it was looked at"), to: place(to) };
        }
        let (what, to) = part.split_once('>').expect("what it is to be");
        if let Some((at, was)) = what.split_once(':') {
            let was = new(was).map_or(ledger::Image::Nothing, |new| ledger::Image::of_new(&new));
            return ledger::Part::Whole { at: place(at), was, to: new(to) };
        }
        let (at, was) = what.split_once('~').expect("a kind of part");
        ledger::Part::Line { at: place(at), was: line(was), to: line(to) }
    };
    text.split(" & ").map(part).collect()
}
fn new(text: &str) -> Option<New> {
    let file = |text: &str| NewFile { text: text.as_bytes().into(), mode: 0o644 };
    let all = text.strip_prefix('{').and_then(|all| all.strip_suffix('}'));
    let files = |all: &str| all.split(',').filter_map(|one| one.split_once('=')).map(|(way, text)| (Way::new(way).unwrap(), file(text))).collect();
    match (text, all) {
        ("-", _) => None,
        (_, Some(all)) => Some(New::Folder(NewFolder { mode: 0o755, files: files(all) })),
        _ => Some(New::File(file(text))),
    }
}
/// The rest of a script that changes files. The row `kind` says what they are.
fn changes(cx: &mut Cx<'_>, is_kept: bool, text: &str, saw: Vec<Item>, rest: &str) -> Outcome<Done> {
    let kind = if cx.model.probe.row("kind") == Some("settings") { LedgerKind::Settings } else { LedgerKind::Skill };
    let (action, summary) = (Line::new("saved").unwrap(), Some(Words::new(text)));
    let on = ledger::change(cx, ledger::Change { kind, action, summary, why: None, parts: parts(text, saw), is_kept })?;
    go_on(cx, on, rest)
}
#[derive(Debug, Clone, PartialEq)]
struct Changes {
    what: String,
    rest: String,
}
impl Step for Changes {
    type Came = Vec<Item>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Item>, Refusal>) -> Outcome<Done> {
        let (how, text) = self.what.split_once(' ').expect("it has parts");
        changes(cx, how == "change", text, came?, &self.rest)
    }
}
/// What is to move, as it is now.
#[derive(Debug, PartialEq)]
struct Sees(String);
impl Work for Sees {
    type Made = Vec<Item>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<Item>, Refusal> {
        let mut seen = vec![];
        for (from, _) in self.0.split(" & ").filter_map(|part| part.split_once("=>")) {
            let Found { real, is } = outside.files().at(&Place::new(from).unwrap(), Last::Itself)?;
            seen.push(Item { at: real, is: is.ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Nothing is there to be moved."))? });
        }
        Ok(seen)
    }
}

#[derive(Debug, PartialEq)]
pub struct Looks(pub String);
impl Work for Looks {
    type Made = String;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<String, Refusal> {
        unless_stopped(outside, self.0)
    }
}
#[derive(Debug, PartialEq)]
pub struct Acts(pub String);
impl Work for Acts {
    type Made = String;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(20);
    fn work(self, outside: &mut dyn Outside) -> Result<String, Refusal> {
        unless_stopped(outside, self.0)
    }
}
fn unless_stopped(outside: &dyn Outside, made: String) -> Result<String, Refusal> {
    if outside.cancelled() { Err(Refusal::new(ErrorCode::Interrupted, "It was stopped half way.")) } else { Ok(made) }
}
