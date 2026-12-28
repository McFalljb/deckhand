//! A domain for the engine's own tests, so that they don't change with a real one. What it does is written in the text of
//! a `terminal.send_text`: `set a 1; act build; set a 2`. After whatever waits, the rest is done in the next step.

use std::{
    fmt::{Debug, Display},
    marker::PhantomData,
    time::Duration,
};

use deckhand_files::save::Saved;
use deckhand_protocol::{
    activity::NonEmpty,
    agent::Confinement,
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::{
        Command,
        agents::Tone,
        desk::{Done, NoticeKind, TerminalSendText},
        files::{DiskHasNothing, OnDisk},
        pages::{BrowserUpload, BrowserWait, LoadedEvent, PageEvent},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, AskId, NoticeId, ProjectId, TabId},
    message::{AppDoor, CallWhat, CopySecret, CopyText, CoreMessage, OpenOutside, Toast},
    number::{Count, Positive},
    policy::{AgentRights, Control, Level, Policies, Policy, PolicyChange, PolicyControl, PolicyReach, Reach},
    table::Table,
    text::{FileArg, Line, Secret, SomeLine, Text, Wall, WebAddress},
    view::{AskRow, Asked, AskedInTerminal, NoticeRow, NotificationsView, ViewName, Views},
};

use crate::{
    engine::{
        self, Cx, Now, On, Outcome, Own, Step, Unasked, Warning,
        above::{self, Above},
        command::{AnyCommand, Told, by, not_built, told},
        io::{Effect, LinkId, Outside, Pool, Save, Work},
        links::News::Came,
        on,
    },
    model::{
        Domain, Model, News as AnyNews,
        place::Place,
        rows::{Far, Rows, state},
    },
    views::{self, See},
};

state! {
    pub struct Probe {
        rows: Kept<String, String> = "probe",
        /// Rows that are only in the store.
        far: Far<String, String> = "far/probe",
        live: Live<String, String>,
        loose: Loose<String, String>,
        /// What of a script the domains do that this core has.
        words: Loose<(), Words>,
        /// What a core without `policy` lets an agent do.
        rights: Kept<AgentId, AgentRights> = "probe_rights",
        /// What a core without `policy` lets scripts do.
        everywhere: Live<(), Policy>,
        /// What a core without `activity` has in its bell.
        bell: Kept<NoticeId, NoticeRow> = "probe_bell",
        /// What `engine::stand_in` was told to show.
        shows: Live<ViewName, Views>,
    }
}
#[derive(Debug)]
pub enum News {}
/// What a word of a script comes to that a domain above the engine has: `Cast::words`. It is given the word, what stands behind it, and
/// the rest of the script.
pub type Say = fn(&mut Cx<'_>, &str, &str, &str) -> Word;
pub enum Word {
    /// The script goes on.
    Said,
    /// It is over with this, or whatever waits goes on with it: `go_on`.
    Ends(Outcome<Done>),
    /// Nobody here has it.
    Unknown,
}
#[derive(Clone, Copy)]
struct Words(&'static Say);

impl Probe {
    pub(super) fn speaks(&mut self, words: &'static Say) {
        self.words.insert((), Words(words));
    }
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
    /// One more line.
    pub fn adds(&mut self, key: &str, line: &str) {
        let before = self.live(key).map_or(String::new(), |all| format!("{all}\n"));
        self.set_live(key, &format!("{before}{line}"));
    }
    pub fn unset(&mut self, key: &str) {
        self.rows.remove(&key.into());
    }
    pub fn takes(&mut self, key: &str) -> Option<String> {
        self.rows.remove(&key.into())
    }
    pub fn far(&mut self) -> &mut Far<String, String> {
        &mut self.far
    }
    pub fn read_far(cx: &Cx<'_>, key: &str) -> Result<Option<String>, Refusal> {
        cx.read(&cx.model[Probe].far, &key.into())
    }
    pub fn rows(&mut self) -> &mut Rows<String, String> {
        &mut self.rows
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
    pub fn shows(&self) -> &Rows<ViewName, Views> {
        &self.shows
    }
    pub fn show(&mut self, view: ViewName, it: Option<Views>) {
        match it {
            Some(it) => drop(self.shows.insert(view, it)),
            None => drop(self.shows.remove(&view)),
        }
    }
    pub fn loose(&self, key: &str) -> Option<&str> {
        self.loose.get(key).map(|row| &**row)
    }
    /// Sets the machine policy for scripts in tests without `policy`.
    pub fn policy(&mut self, policy: Policy) {
        self.everywhere.insert((), policy);
    }
}
impl Domain for Probe {
    /// The engine's own, and those that are a script.
    fn command(command: &Command) -> Option<Box<dyn AnyCommand + '_>> {
        match command {
            Command::ConfirmAccept(it) => Some(by::<Own, _>(it)),
            Command::ConfirmCancel(it) => Some(by::<Own, _>(it)),
            Command::RequestCancel(it) => Some(by::<Own, _>(it)),
            Command::RequestOutcome(it) => Some(by::<Own, _>(it)),
            _ => is_a_script(command).map(|it| it as _),
        }
    }
    /// The engine's own, and what a core without `activity` has in its bell.
    fn view(view: ViewName, see: &See<'_>, into: &mut Views) {
        match view {
            ViewName::Confirmations => {
                let mut all = engine::questions(see);
                in_confirmations(see, &mut all);
                into.confirmations = Some(all);
            }
            ViewName::Notifications => into.notifications = Some(bell(see)),
            ViewName::Agents => into.agents = Some(Table::default()),
            ViewName::Client => into.client = views::client(see).into(),
            ViewName::Actions => into.actions = views::actions(see).into(),
            _ => {}
        }
        comes_or_goes(view, see, into);
    }
    fn names_agents(view: ViewName) -> bool {
        matches!(view, ViewName::Confirmations | ViewName::Notifications | ViewName::Client)
    }
    /// Work of its own: `live["due"]` is a job that it wants to begin.
    fn next(model: &Model, now: Now) -> Option<deckhand_holder_wire::Moment> {
        model[Probe].rows.get(&"due".into()).map(|_| now.mono)
    }
    fn keeps_awake(model: &Model, _: Now) -> bool {
        model[Probe].row("awake").is_some()
    }
    fn due(cx: &mut Cx<'_>) {
        if let Some(script) = cx.model[Probe].rows.remove(&"due".into()) {
            does(cx, &script);
        }
    }
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        if let Some(news) = news.of() {
            if let Came(link) = news
                && cx.model[Probe].row("greets").is_some()
            {
                cx.send(*link, CoreMessage::Toast(Toast { text: Line::new("Hello").unwrap(), tone: Tone::Info }));
            }
            cx.model[Probe].live.insert("links".into(), format!("{news:?}"));
        }
    }
}
/// A job that nobody asked for, and what is done after it.
pub fn begin(cx: &mut Cx<'_>, job: &str, then: &str) -> Result<(), Refusal> {
    cx.begin(on::work(Acts(job.into())), Rest::<String>(then.into(), PhantomData))
}
/// The same for one that only looks, among those that have to do with files.
pub fn begin_to_look(cx: &mut Cx<'_>, job: &str, then: &str) -> Result<(), Refusal> {
    cx.begin(on::work(Looks(job.into())), Rest::<String>(then.into(), PhantomData))
}
/// The same for a new file.
pub fn begin_to_save(cx: &mut Cx<'_>, to: &str, text: &str) -> Result<(), Refusal> {
    cx.begin(on::work(a_new_file(to, text)), Rest::<Saved>(String::new(), PhantomData))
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
    let Some(ask) = see.model[Probe].row("question").map(|id| id.parse().unwrap()) else { return };
    let asked = Asked::Terminal(AskedInTerminal { question: Line::new("Go on?").unwrap() });
    all.0.insert(ask, AskRow { ask, by: Caller::Core {}, at: Wall::at(0), asked, until: None, project: None, session: None, tab: None });
}

/// The core is one for the tests of its clients (`deckhand-sim stand-in`): `live` has this.
pub const STANDS_IN: &str = "stand-in";
pub fn stands_in(model: &Model) -> bool {
    model.has(Probe) && model[Probe].live(STANDS_IN).is_some()
}

// ---- in place of the domains above the engine, for a core without them
/// Where the program of an app tab draws: `door tab_1` has it.
pub fn door(model: &Model, tab: TabId) -> Option<AppDoor> {
    let service = Line::new(model[Probe].row(&format!("door {tab}"))?).expect("a line");
    Some(AppDoor { service, key: Secret::new("0f"), device: 7.into(), fps: 120, scale: 2.0 })
}
pub fn app_said(cx: &mut Cx<'_>, _: LinkId, tab: TabId, line: &[u8]) {
    let before = cx.model[Probe].live("app said").unwrap_or_default().to_string();
    cx.model[Probe].set_live("app said", &format!("{before}{tab}: {}\n", String::from_utf8_lossy(line)));
}
fn not_paired() -> Refusal {
    Refusal::new(ErrorCode::NotAccepting, "It isn't paired with this Deckhand.")
}
/// An agent of a tab has what the user's choices, these alone, give it. (`policy` has them for all of a project, and one more from
/// whoever started it.)
pub fn is_on(cx: &mut Cx<'_>, agent: AgentId, _: ProjectId, level: Level, rest: Vec<PolicyChange>) {
    let mut all = Policies::new(Policy::preset(level));
    rest.into_iter().for_each(|change| drop(all.change(None, change)));
    let rights = all.rights(None, AgentRole::TabAgent, Confinement::None, true).expect("it can be read");
    cx.model[Probe].rights.insert(agent, rights);
}
/// The same on this level, and maybe further than its session. (`Desk::may`)
pub fn may(cx: &mut Cx<'_>, agent: u64, level: Level, reach: Option<Reach>) {
    is_on(cx, AgentId::here(agent), ProjectId::here(agent), level, bounds(reach));
}
/// (A script is the command of somebody who may handle the whole workspace.)
pub fn bounds(reach: Option<Reach>) -> Vec<PolicyChange> {
    let role = AgentRole::TabAgent;
    let control = PolicyChange::Control(PolicyControl { role, control: Control::Workspace });
    [control].into_iter().chain(reach.map(|reach| PolicyChange::Reach(PolicyReach { role, reach }))).collect()
}
/// Something rings, as `activity::post` has it.
pub fn rings(cx: &mut Cx<'_>, title: &str) {
    let (notice, at) = (cx.new_id(), cx.now().wall);
    let row = NoticeRow {
        notice,
        kind: NoticeKind::Finished,
        title: Line::cleaned(title),
        at,
        read: false,
        by: None,
        summary: None,
        session: None,
        conversation: None,
        tab: None,
        job: None,
        ended: None,
        service: None,
        plugin: None,
        project: None,
        harness: None,
    };
    cx.model[Probe].bell.insert(notice, row);
}
/// Its bell, the newest first.
pub fn bell(see: &See<'_>) -> NotificationsView {
    let rows: Vec<_> = see.model[Probe].bell.iter().rev().map(|(_, row)| row.clone()).collect();
    NotificationsView { unread: Count::new(rows.len() as u64).expect("a few"), rows }
}
pub const ABOVE: Above = Above {
    rights: above::Rights {
        stands: |model, agent| model[Probe].rights.get(agent).ok_or(None),
        may_ask_here: |_, agent| agent.machine.is_none(),
        everywhere: |model| {
            static STRICTEST: std::sync::LazyLock<Policy> = std::sync::LazyLock::new(Policy::unread);
            model[Probe].everywhere.get(&()).unwrap_or(&STRICTEST)
        },
    },
    agents: above::Agents { is_shown: |_, _| true, is_tab_shown: |_, _| true, ..above::Agents::NOBODY },
    apps: above::Apps { door, app_said, ..above::Apps::NOBODY },
    browsers: above::Browsers { lets_in: |model, device, key| (model[Probe].key_of(device) == Some(key.reveal())).then_some(()).ok_or_else(not_paired) },
    machines: above::Machines { lets_in: |model, machine| model[Probe].key_of(&machine).map(drop).ok_or_else(not_paired), ..above::Machines::NOBODY },
    ..Above::NOBODY
};

/// One view is there or isn't, as `recoverable` says, whoever makes it.
pub fn comes_or_goes(view: ViewName, see: &See<'_>, into: &mut Views) {
    if view == ViewName::Recoverable
        && let Some(is_there) = see.model[Probe].row("recoverable")
    {
        into.recoverable = (is_there == "yes").then(Table::default);
    }
}

pub fn a_script(script: &str) -> Command {
    TerminalSendText { tab: TabId::here(1), text: Text::new(script).unwrap(), submit: None, generated: None }.into()
}
/// (Its text is in the command that is run.)
struct Script;
/// `gone`, `far`, `lost` and `is` say what a script finds. One that begins with `of x` finds `gone.x` and so on instead.
fn found<'a>(cx: &'a Cx<'_>, what: &str) -> Option<&'a str> {
    let script = cx.command_text();
    let of = script.strip_prefix("of ").and_then(|rest| rest.split(';').next());
    cx.model[Probe].row(&of.map_or(what.into(), |of| format!("{what}.{of}")))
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
        Some(Warning::new(&lost, format!("{} would be lost.", cx.model[Probe].row("title").unwrap_or(lost))))
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        // `is`: what stands behind the name that it was given
        found(cx, "is").map_or("Do it?".into(), |it| format!("Do it to {it}?"))
    }
    fn propose(&self, _: &mut Cx<'_>) -> Result<Told, Refusal> {
        Err(Refusal::new(ErrorCode::Internal, "Script doesn't propose."))
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        let script = cx.command_text();
        run(cx, &script).map(told)
    }
}

/// Every command that is a script, in place of the domain that has it: for `Domains::commands`.
pub fn is_a_script(command: &Command) -> Option<Box<dyn AnyCommand>> {
    match command {
        Command::TerminalSendText(it) if it.submit.is_none() && it.generated.is_none() && it.tab == TabId::here(1) => Some(Box::new(Script)),
        Command::SkillScope(_) => Some(Box::new(Granted)),
        _ => None,
    }
}
/// Something that a grant can cover: `grant` says whether one does.
struct Granted;
impl AnyCommand for Granted {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let at = if cx.model[Probe].row("paired").is_some() { Reach::PairedMachines } else { Reach::OwnSession };
        Ok(Target::new(at, Is::LibraryItem { granted: cx.model[Probe].row("grant").is_some() }))
    }
    fn warns(&self, _: &Cx<'_>) -> Option<Warning> {
        None
    }
    fn asks(&self, _: &Cx<'_>) -> String {
        "Write it?".into()
    }
    fn propose(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        run(cx, "set proposed 1; granted at first; look skill; granted then").map(told)
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        run(cx, "granted at first; look skill; granted then").map(told)
    }
}

/// The rest of a script, once a `C` came.
pub struct Rest<C>(String, PhantomData<fn() -> C>);
impl<C> Rest<C> {
    pub fn new(rest: &str) -> Self {
        Self(rest.into(), PhantomData)
    }
}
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
        cx.model[Probe].set_live(&self.0, &format!("{how}, awaited: {is_awaited}"));
        cx.end_of(&self.0, &came);
        Ok(Done {}.into())
    }
}
impl Unasked for Part {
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
        cx.model[Probe].set_live(&self.0, &came.map_or_else(|why| why.code().to_string(), |()| "ok".into()));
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
        cx.model[Probe].row("unwanted").is_none()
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
            "confirm" => {
                let now = cx.model[Probe].row(with).unwrap_or_default();
                if let Some(asks) = cx.confirm(Warning::new(&now, format!("Remove {now}?")))? {
                    return Ok(asks);
                }
            }
            "set" => drop(cx.model[Probe].rows.insert(two().0.into(), two().1.into())),
            "unset" => drop(cx.model[Probe].rows.remove(&with.into())),
            "live" => drop(cx.model[Probe].live.insert(two().0.into(), two().1.into())),
            "loose" => drop(cx.model[Probe].loose.insert(two().0.into(), two().1.into())),
            "see" => drop(cx.see().file(&Place::new(with).unwrap())),
            "of" => {}
            "lasts" => cx.lasts(),
            "granted" => {
                let granted = cx.granted().to_string();
                cx.model[Probe].set(with, &granted);
            }
            "after" => {
                let after = format!("{:?}", cx.came_after());
                cx.model[Probe].set(with, &after);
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
            // (a job of nobody's, for whoever waits for the end of it)
            "part" => {
                cx.begin(on::work(Acts(with.into())), Part(with.into()))?;
                return go_on(cx, on::end_of::<String>(&with, Duration::from_secs(60)), rest);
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
            _ => {
                let say = *cx.model[Probe].words.get(&()).expect("the test's core was given some").0;
                match say(cx, what, with, rest) {
                    Word::Said => {}
                    Word::Ends(outcome) => return outcome,
                    Word::Unknown => panic!("a script can't {what}"),
                }
            }
        }
    }
    Ok(Done {}.into())
}
pub fn go_on<C: Debug + 'static>(cx: &mut Cx<'_>, on: On<C>, rest: &str) -> Outcome<Done> {
    cx.wait(on, Rest::<C>(rest.into(), PhantomData))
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

// ---- a cast without the program's tables
/// A command that no domain of a test's core has.
pub struct Nobodys;
impl AnyCommand for Nobodys {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        Err(not_built(cx.asked().name()))
    }
    fn warns(&self, _: &Cx<'_>) -> Option<Warning> {
        None
    }
    fn asks(&self, cx: &Cx<'_>) -> String {
        cx.asked().name().about().into()
    }
    fn propose(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        Err(not_built(cx.asked().name()))
    }
    fn run(&self, cx: &mut Cx<'_>) -> Result<Told, Refusal> {
        Err(not_built(cx.asked().name()))
    }
}
/// The words of a script for such a core.
pub fn says(cx: &mut Cx<'_>, what: &str, with: &str, _: &str) -> Word {
    if what == "bell" {
        rings(cx, with);
        return Word::Said;
    }
    Word::Unknown
}
