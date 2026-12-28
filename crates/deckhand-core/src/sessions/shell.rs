//! Shells in tabs, typing into them, and copying from a terminal's selection.
//!
//! **A shell tab appears as starting before its program runs.** If its start fails before anything
//! ever ran and nobody typed into it, only that tab and its empty leaf go away (an old pane tree is
//! never restored). A shell started by splitting a pane computes its terminal size from the split
//! leaf at start time, not at request time.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::{
    ChildKey, Moment,
    launch::Role,
    message::{InputResult, Needs},
    record::Process,
};
use deckhand_protocol::{
    activity::ActivityState,
    authority::{Is, Target},
    caller::{Caller, Placement},
    command::{
        Wire,
        desk::{Direction, Done, PaneReply, ShellOpen, StartSize, TabReply, TerminalCopySelection, TerminalSendText},
    },
    error::{ErrorCode, Refusal},
    frame::Grid,
    id::{PaneId, SessionId, TabId},
    message::{CallWhat, CopySelection},
    text::Line,
    view::{ShellState, ShellTab},
};

use super::{
    Change, Closes, Front, Kind, Sessions, Side, Tab, To, agents, change,
    membership::not_now,
    open,
    panes::{self, own_session},
    shown,
};
use crate::{
    activity,
    engine::{Cx, GivenUp, Handle, LinkId, Outcome, Step, UnitNo, on},
    launch::{self, Env, For, How, LaunchPlan, Launches, MayRun, Owner, Speaker, Speaks, Spec},
    limits::holder::PIECE_MAX,
    model::{
        self, Model,
        place::{Place, Words},
    },
    terminal::{self, Prompt, StartsWith, Terminals},
    views::See,
    workspace::{self, For as FileFor},
};

/// How long a shell start waits for a client to report its newly created pane's layout.
const LAID_OUT_WAIT: Duration = Duration::from_secs(2);
/// How long `shell.open` / `pane.split(shell)` waits for the holder to confirm the process ran.
const START_WAIT: Duration = Duration::from_secs(15);
/// How long a newly started shell remains in `ShellState::Starting` while startup files run (plan §3.2).
const STARTUP_LIMIT: Duration = Duration::from_secs(3);
/// How long `terminal.send_text` waits for prior input bytes or holder conditional-write response.
const TYPE_WAIT: Duration = Duration::from_secs(2);

// ---- view state

/// Current state of a shell tab for views, close checks, and `terminal.send_text`.
/// One function decides (plan §3.2).
pub(super) fn state(model: &Model, tab: TabId) -> ShellState {
    let sessions = &model[Sessions];
    let Ok(row) = sessions.tab(tab) else { return ShellState::NotStarted };
    if sessions.shell_going.get(&tab).is_some() {
        return ShellState::Starting;
    }
    if sessions.exits.get(&tab).is_some() {
        return ShellState::Exited;
    }
    let Some(child) = row.child() else { return ShellState::NotStarted };
    let terminals = &model[Terminals];
    if terminals.is_starting(child) {
        return ShellState::Starting;
    }
    if model[Launches].get(child).is_some() && launch::may_run(model, child) == MayRun::No {
        return ShellState::Exited;
    }
    let front = terminals.front(child);
    let prompt = terminals.prompt(child);
    let alt = terminals.alt_screen(child);
    let in_startup = sessions.shell_startup.get(&tab).is_some() && !terminals.is_settled(child) && !alt;
    let front_busy = front.is_some_and(|f| !f.own || !f.same_program);
    let front_prompt = front.is_some_and(|f| f.own && f.same_program && f.line_editing);
    if in_startup {
        if prompt == Some(Prompt::Left) {
            return ShellState::Running;
        }
        if (prompt == Some(Prompt::Shown) && !front_busy) || front_prompt {
            return ShellState::AtPrompt;
        }
        return ShellState::Starting;
    }
    if terminals.running(child).is_some() || prompt == Some(Prompt::Left) || front_busy || alt {
        return ShellState::Running;
    }
    if prompt == Some(Prompt::Shown) || front_prompt {
        return ShellState::AtPrompt;
    }
    if terminals.is_live(child) || model[Launches].get(child).is_some_and(|s| matches!(s.how, How::Runs(_))) { ShellState::Unknown } else { ShellState::Running }
}

pub(super) fn shown(see: &See<'_>, tab: TabId) -> ShellTab {
    let sessions = &see.model[Sessions];
    let exit = sessions.exits.get(&tab).copied().flatten();
    let child = sessions.tab(tab).ok().and_then(Tab::child);
    let terminals = &see.model[Terminals];
    let program = child.and_then(|c| terminals.running(c)).map(Line::cleaned);
    let host = see.model.engine.setup().name.as_str();
    let folder = child.and_then(|c| terminals.folder(c, host)).and_then(|host_path| Place::new(host_path.as_str()).ok()).and_then(|place| see.file_of(&place));
    ShellTab { state: state(see.model, tab), folder, program, exit }
}

fn begin_startup_clock_with_age(cx: &mut Cx<'_>, tab: TabId, child: ChildKey, already: Duration) {
    let terminals = &cx.model[Terminals];
    if terminals.is_settled(child) || terminals.prompt(child).is_some() || terminals.alt_screen(child) {
        cx.model[Sessions].shell_startup.remove(&tab);
        return;
    }
    if let Some(left) = STARTUP_LIMIT.checked_sub(already)
        && !left.is_zero()
    {
        let deadline = cx.now().mono.after(left);
        cx.model[Sessions].shell_startup.insert(tab, deadline);
    } else {
        cx.model[Sessions].shell_startup.remove(&tab);
    }
}

fn begin_startup_clock(cx: &mut Cx<'_>, tab: TabId, child: ChildKey) {
    let already = cx.model[Terminals].initial_age(child);
    begin_startup_clock_with_age(cx, tab, child, already);
}

pub(super) fn next(model: &Model) -> Option<Moment> {
    model[Sessions].shell_startup.iter().map(|(_, at)| *at).min()
}

pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let expired: Vec<TabId> = cx.model[Sessions].shell_startup.iter().filter(|(_, at)| **at <= now).map(|(tab, _)| *tab).collect();
    for tab in expired {
        cx.model[Sessions].shell_startup.remove(&tab);
        if let Ok(row) = cx.model[Sessions].tab(tab)
            && let Some(child) = row.child()
        {
            terminal::ask_front(cx, child);
        }
        cx.end(&(), |step: &WaitForPrompt| step.tab == tab);
    }
}

// ---- opening a shell (tab or split pane)

fn default_folder(model: &Model, session: SessionId) -> Place {
    model[Sessions]
        .session(session)
        .ok()
        .and_then(|s| s.works_in().map(|w| w.folder.clone()))
        .or_else(|| workspace::chats(model).cloned())
        .or_else(|| model.engine.home().cloned())
        .unwrap_or_else(|| Place::new("/").expect("root"))
}

fn next_title(model: &Model, session: SessionId) -> Words {
    let sessions = &model[Sessions];
    let count = sessions.tabs.iter().filter(|(_, row)| row.session == session && row.kind == Kind::Shell).count();
    if count == 0 { Words::new("Shell") } else { Words::new(&format!("Shell {}", count + 1)) }
}

fn shell_program(model: &Model) -> (Place, Vec<String>) {
    let raw = launch::users_have(model, "SHELL").filter(|s| !s.is_empty()).unwrap_or("/bin/sh");
    let place = Place::new(raw).unwrap_or_else(|_| Place::new("/bin/sh").expect("sh"));
    let args = if place.name() == "sh" { vec![] } else { vec!["-l".into()] };
    (place, args)
}

fn shows_pane(model: &Model, link: LinkId, tab: TabId) -> bool {
    let sessions = &model[Sessions];
    let pane = sessions.tab(tab).ok().and_then(|row| sessions.layout(row.session).ok()?.pane_of(tab));
    pane.is_some_and(|pane| model[Terminals].shows_pane(link, pane))
}

fn starts_with(cx: &Cx<'_>, tab: TabId, size: Option<StartSize>) -> Result<StartsWith, Refusal> {
    let sessions = &cx.model[Sessions];
    let session = sessions.tab(tab)?.session;
    let pane = sessions.layout(session)?.pane_of(tab);
    let said = match size {
        Some(StartSize::Pane(grid)) => Some(grid),
        _ => {
            let laid = pane.is_some_and(|p| cx.model[Terminals].any_shows_pane(p));
            if laid { None } else { pane.and_then(|p| super::size_of(&cx.see(), p)).map(|(cols, rows)| Grid { cols, rows, width: 0, height: 0 }) }
        }
    };
    Ok(terminal::size_for(cx.model, cx.link(), said, pane, None))
}

fn begin_tab(cx: &mut Cx<'_>, session: SessionId, to: To, front: Front) -> Result<TabId, Refusal> {
    if cx.model[Sessions].session(session)?.is_atlas() && !cx.caller.is_user() {
        return Err(Refusal::new(ErrorCode::UserOnly, "Only the user opens a shell beside Atlas."));
    }
    let tab = cx.new_id();
    let title = next_title(cx.model, session);
    let row = Tab { session, title, child: None, kind: Kind::Shell, stays: false, agent: None };
    change(cx, session, Change::New { tab, row, to, front, preview: false })?;
    if front == Front::Keys {
        panes::looks_there(cx, session)?;
    }
    let no = cx.unit();
    cx.model[Sessions].shell_going.insert(tab, no);
    cx.model[Sessions].shell_starting.insert(tab, ());
    Ok(tab)
}

/// Starts the shell process for a provisional tab that is already in the layout.
fn start_now<R: ReplyOf>(cx: &mut Cx<'_>, job: ShellJob) -> Outcome<R> {
    if cx.model[Sessions].shell_going.get(&job.tab) != Some(&job.no) {
        return Err(Refusal::new(ErrorCode::Cancelled, "The shell tab was closed before it started."));
    }
    let with = starts_with(cx, job.tab, job.size)?;
    let (program, args) = shell_program(cx.model);
    let plan = LaunchPlan {
        spec: Spec { program, args, folder: job.folder.clone(), env: Env { is_for: For::User, sets: BTreeMap::new() } },
        role: Role::Terminal(with.size),
        placement: Placement::Host,
        speaks: Some(Speaks { speaker: Speaker::Script, tab: Some(job.tab), session: Some(job.session) }),
    };
    let child = launch::start(cx, Owner::Tab(job.tab), plan)?;
    terminal::starts_with(cx, child, Some(with));
    if let Some(row) = cx.model[Sessions].tabs.change(&job.tab) {
        row.child = Some(child.get());
    }
    cx.model[Sessions].shell_starting.remove(&job.tab);
    terminal::shows(cx, job.tab, Some(child), false);
    cx.wait(on::word(START_WAIT), StartingShell::<R> { job, child, _reply: std::marker::PhantomData })
}

/// Takes back only this tab (and its empty leaf) when its start fails before anything ran and
/// nobody typed into it. Never restores an old pane tree.
fn shell_fell(cx: &mut Cx<'_>, tab: TabId, why: &Refusal) {
    let sessions = &mut cx.model[Sessions];
    sessions.shell_going.remove(&tab);
    sessions.shell_starting.remove(&tab);
    sessions.shell_startup.remove(&tab);
    let Ok(row) = sessions.tab(tab).cloned() else { return };
    if let Some(child) = row.child() {
        if let Some(r) = cx.model[Sessions].tabs.change(&tab) {
            r.child = None;
        }
        if cx.model[Launches].get(child).is_some() {
            launch::let_go(cx, child);
        }
        terminal::shows(cx, tab, None, false);
    }
    let typed = cx.model[Sessions].typed.get(&tab).is_some();
    let closes = Closes { tabs: vec![tab], session: None, comments: None, after: cx.unit() };
    if typed || change(cx, row.session, Change::Close(closes)).is_err() {
        cx.model[Sessions].why.insert(tab, Words::new(why.message()));
    }
}

#[derive(Debug, Clone, PartialEq)]
struct ShellJob {
    tab: TabId,
    session: SessionId,
    folder: Place,
    size: Option<StartSize>,
    no: UnitNo,
}

trait ReplyOf: Wire + Sized + Clone + PartialEq + std::fmt::Debug + Send + Sync + 'static {
    fn make(cx: &Cx<'_>, job: &ShellJob) -> Result<Self, Refusal>;
}
impl ReplyOf for TabReply {
    fn make(_: &Cx<'_>, job: &ShellJob) -> Result<Self, Refusal> {
        Ok(TabReply { tab: job.tab, session: job.session })
    }
}
impl ReplyOf for PaneReply {
    fn make(cx: &Cx<'_>, job: &ShellJob) -> Result<Self, Refusal> {
        let pane = cx.model[Sessions].layout(job.session)?.pane_of(job.tab).ok_or_else(|| not_now("The shell pane is gone."))?;
        Ok(PaneReply { pane, tab: Some(job.tab) })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct LaidOutShell<R> {
    job: ShellJob,
    link: LinkId,
    _reply: std::marker::PhantomData<fn() -> R>,
}
impl<R: ReplyOf> Step for LaidOutShell<R> {
    type Came = ();
    type Reply = R;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<R> {
        // Timeout waiting for layout is fine: fall through and compute size from the pane tree at start time.
        if let Err(why) = came
            && why.code() != ErrorCode::Timeout
        {
            if cx.model[Sessions].shell_going.get(&self.job.tab).is_some() {
                shell_fell(cx, self.job.tab, &why);
            }
            return Err(why);
        }
        start_now(cx, self.job)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        if cx.model[Sessions].shell_going.get(&self.job.tab).is_some() {
            shell_fell(cx, self.job.tab, said);
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct StartingShell<R> {
    job: ShellJob,
    child: ChildKey,
    _reply: std::marker::PhantomData<fn() -> R>,
}
impl<R: ReplyOf> Step for StartingShell<R> {
    type Came = Result<(), Refusal>;
    type Reply = R;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Result<(), Refusal>, Refusal>) -> Outcome<R> {
        if let Err(why) = came.and_then(|inner| inner) {
            if cx.model[Sessions].shell_going.get(&self.job.tab).is_some() {
                shell_fell(cx, self.job.tab, &why);
            }
            return Err(why);
        }
        Ok(R::make(cx, &self.job)?.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        // `shell_going` is cleared only when `launch::News::Runs` confirms the child actually ran.
        // If it is still present, nothing ever ran -> clean up the provisional tab; otherwise keep the live shell.
        if cx.model[Sessions].shell_going.get(&self.job.tab).is_some() {
            shell_fell(cx, self.job.tab, said);
        }
    }
}

fn open_shell<R: ReplyOf>(cx: &mut Cx<'_>, session: SessionId, folder: Place, to: To, front: Front, size: Option<StartSize>) -> Outcome<R> {
    let tab = begin_tab(cx, session, to, front)?;
    let job = ShellJob { tab, session, folder, size, no: cx.unit() };
    match cx.link().filter(|_| size == Some(StartSize::NotLaidOut)) {
        Some(link) if !shows_pane(cx.model, link, tab) => cx.wait(on::word(LAID_OUT_WAIT), LaidOutShell::<R> { job, link, _reply: std::marker::PhantomData }),
        _ => start_now(cx, job),
    }
}

#[derive(Debug, Clone, PartialEq)]
struct OpenShellInFolder {
    session: SessionId,
    pane: Option<PaneId>,
    size: Option<StartSize>,
    ticket: u64,
}
impl Step for OpenShellInFolder {
    type Came = Place;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<TabReply> {
        let folder = match came {
            Ok(folder) => folder,
            Err(why) => {
                let _ = open::finish_open(cx, self.session, self.ticket);
                return Err(why);
            }
        };
        open::finish_open(cx, self.session, self.ticket)?;
        let session = cx.model[Sessions].session(self.session)?;
        if !cx.caller.is_user()
            && let Some(open_in) = session.works_in()
        {
            workspace::is_part_of(cx.model, open_in, &folder)?;
        }
        let to = self.pane.map_or(To::Side(Side::Main), |pane| To::Pane { pane, index: None });
        let front = panes::front(cx, Some(true));
        open_shell(cx, self.session, folder, to, front, self.size)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        let _ = open::finish_open(cx, self.session, self.ticket);
    }
}

impl Handle<Sessions> for ShellOpen {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let mut target = panes::about(cx, self.session)?;
        if let Some(folder) = &self.folder {
            let base = cx.model[Sessions].session(self.session)?.works_in().map(|w| &w.folder);
            let place = cx.place(folder, base)?;
            let reached = workspace::reach(cx.model, cx.caller, &place, FileFor::List)?;
            target.at = target.at.max(reached.at);
        }
        Ok(target)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<TabReply> {
        if let Some(pane) = self.pane {
            let owner = cx.model[Sessions].with_pane(pane)?;
            if owner != self.session {
                return Err(Refusal::new(ErrorCode::NotFound, format!("There is no {pane} in this session.")));
            }
            if cx.model[Sessions].layout(self.session)?.side_of(pane) == Some(Side::Files) {
                return Err(Refusal::new(ErrorCode::WrongKind, "A shell opens beside the session's agent, and not among its files."));
            }
        }
        if let Some(arg) = self.folder {
            let base = cx.model[Sessions].session(self.session)?.works_in().map(|w| &w.folder);
            let place = cx.place(&arg, base)?;
            let within = workspace::bounds(cx.model, cx.caller, &place, FileFor::List)?;
            let ticket = open::begin_open(cx, self.session)?;
            return cx
                .wait(on::work(agents::LooksIn { within, is_here: matches!(cx.caller, Caller::UserHere {}) }), OpenShellInFolder { session: self.session, pane: self.pane, size: self.size, ticket });
        }
        let folder = default_folder(cx.model, self.session);
        let to = self.pane.map_or(To::Side(Side::Main), |pane| To::Pane { pane, index: None });
        let front = panes::front(cx, Some(true));
        open_shell(cx, self.session, folder, to, front, self.size)
    }
}

/// Opens a new shell by splitting `pane` in `direction`. Size is computed from the newly split
/// leaf pane at start time.
pub(super) fn split(cx: &mut Cx<'_>, session: SessionId, pane: PaneId, direction: Direction, front: Front, size: Option<StartSize>) -> Outcome<PaneReply> {
    let folder = default_folder(cx.model, session);
    open_shell(cx, session, folder, To::Edge { pane, at: direction }, front, size)
}

// ---- terminal.send_text & terminal.copy_selection

fn agent_needs_user(model: &Model, session: SessionId) -> bool {
    shown::main_agent(model, session).is_some_and(|main| activity::does(model, main).is_some_and(|(st, _)| matches!(st, ActivityState::NeedsUser(_))))
}

fn payload_for(text: &str, submit: bool, takes_pastes: bool) -> Result<String, Refusal> {
    if takes_pastes && text.contains("\x1b[201~") {
        return Err(Refusal::new(ErrorCode::BadArguments, "Text contains a bracketed-paste end sequence."));
    }
    let mut out = if takes_pastes {
        let body = if submit { text.trim_end_matches(['\r', '\n']) } else { text };
        if !body.is_empty() && (body.contains('\n') || body.contains('\r')) { format!("\x1b[200~{body}\x1b[201~") } else { body.to_owned() }
    } else {
        text.to_owned()
    };
    if submit {
        out.push('\r');
    }
    if out.len() > PIECE_MAX {
        return Err(Refusal::new(ErrorCode::BadArguments, "Text is too long for a single terminal write."));
    }
    Ok(out)
}

fn needs_for_shell(model: &Model, tab: TabId, child: ChildKey) -> Needs {
    if state(model, tab) == ShellState::AtPrompt && model[Terminals].prompt(child) != Some(Prompt::Shown) { Needs::LineEditing } else { Needs::InFront }
}

fn send_controlled(cx: &mut Cx<'_>, tab: TabId, child: ChildKey, payload: String) -> Outcome<Done> {
    let needs = needs_for_shell(cx.model, tab, child);
    if let Some(ask) = terminal::type_if_idle(cx, child, needs, &payload) {
        return cx.wait(on::word(TYPE_WAIT), WaitInputResult { tab, child, ask });
    }
    if cx.model[Terminals].is_live(child) {
        return cx.wait(on::word(TYPE_WAIT), SendTextWait { tab, child, payload, submit: false });
    }
    Err(not_now("This shell is not accepting input."))
}

#[derive(Debug, Clone, PartialEq)]
struct WaitForPrompt {
    tab: TabId,
    child: ChildKey,
    text: String,
    submit: bool,
}
impl Step for WaitForPrompt {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came.map_err(|why| if why.code() == ErrorCode::Timeout { not_now("This shell did not reach a prompt in time.") } else { why })?;
        let tab = agents::tab(cx, self.tab)?;
        if tab.child() != Some(self.child) || state(cx.model, self.tab) == ShellState::Exited {
            return Err(Refusal::new(ErrorCode::Gone, "This shell has exited."));
        }
        if agent_needs_user(cx.model, tab.session) {
            return Err(not_now("This session's agent is waiting for the user."));
        }
        match state(cx.model, self.tab) {
            ShellState::AtPrompt | ShellState::Unknown => {
                let stands = terminal::stands(cx.model, self.child).ok_or_else(|| not_now("This shell's terminal is not ready."))?;
                let payload = payload_for(&self.text, self.submit, stands.takes_pastes)?;
                send_controlled(cx, self.tab, self.child, payload)
            }
            ShellState::Starting => Err(not_now("This shell is still starting.")),
            ShellState::Running => Err(not_now("A program is running in this shell. Wait for its prompt.")),
            ShellState::Exited => Err(Refusal::new(ErrorCode::Gone, "This shell has exited.")),
            ShellState::NotStarted => Err(not_now("This shell has not started yet.")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WaitInputResult {
    tab: TabId,
    child: ChildKey,
    ask: u64,
}
impl Step for WaitInputResult {
    type Came = InputResult;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<InputResult, Refusal>) -> Outcome<Done> {
        let result = came.map_err(|_| Refusal::new(ErrorCode::Busy, "The holder did not answer the conditional write in time."))?;
        match result {
            InputResult::Written => {
                terminal::ask_front(cx, self.child);
                Ok(Done {}.into())
            }
            InputResult::Busy => Err(not_now("A program is running in this shell or earlier input is still waiting.")),
            InputResult::Gone => Err(Refusal::new(ErrorCode::Gone, "This shell has exited.")),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct SendTextWait {
    tab: TabId,
    child: ChildKey,
    payload: String,
    submit: bool,
}
impl Step for SendTextWait {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came.map_err(|_| Refusal::new(ErrorCode::Busy, "This shell is busy reading earlier input."))?;
        let tab = agents::tab(cx, self.tab)?;
        let (kind, session) = (tab.kind, tab.session);
        if tab.child() != Some(self.child) {
            return Err(Refusal::new(ErrorCode::Gone, "This terminal has exited."));
        }
        if kind == Kind::Shell && state(cx.model, self.tab) == ShellState::Exited {
            return Err(Refusal::new(ErrorCode::Gone, "This shell has exited."));
        }
        if !cx.caller.is_user() {
            if agent_needs_user(cx.model, session) {
                return Err(not_now("This session's agent is waiting for the user."));
            }
            if !matches!(state(cx.model, self.tab), ShellState::AtPrompt | ShellState::Unknown) {
                return Err(not_now("This shell is no longer at its prompt."));
            }
            return send_controlled(cx, self.tab, self.child, self.payload);
        }
        if terminal::types(cx, self.child, &self.payload) {
            if kind == Kind::Shell && self.submit {
                terminal::ask_front(cx, self.child);
            }
            return Ok(Done {}.into());
        }
        Err(Refusal::new(ErrorCode::Busy, "This terminal is not accepting input right now."))
    }
}

impl Handle<Sessions> for TerminalSendText {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let tab = agents::tab(cx, self.tab)?;
        cx.not_itself(Some(self.tab), None)?;
        let is_own = own_session(cx) == Some(tab.session);
        if !cx.caller.is_user() {
            if is_own && tab.kind != Kind::App {
                return Err(Refusal::new(ErrorCode::UserOnly, "Whoever runs in a session cannot type into tabs beside it. Only the user does."));
            }
            if cx.model[Sessions].session(tab.session)?.is_atlas() {
                return Err(Refusal::new(ErrorCode::UserOnly, "Only the user types in Atlas's tabs."));
            }
        }
        let user_file_drop = cx.caller.is_user() && self.generated == Some(true) && self.submit != Some(true);
        if tab.kind == Kind::Agent || tab.agent.is_some() {
            if !user_file_drop {
                return Err(Refusal::new(ErrorCode::WrongKind, "Only for shells. To say something to an agent, use `agent.send`."));
            }
        } else if tab.kind != Kind::Shell {
            return Err(Refusal::new(ErrorCode::WrongKind, "This tab has no shell to type into."));
        }
        Ok(Target::new(panes::reach(cx, tab.session), Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let tab = agents::tab(cx, self.tab)?;
        let session = tab.session;
        let kind = tab.kind;
        let child = tab.child();
        let submit = self.submit == Some(true);
        if kind == Kind::Agent || tab.agent.is_some() {
            let child = child.ok_or_else(|| not_now("This agent has no running terminal."))?;
            let stands = terminal::stands(cx.model, child).ok_or_else(|| not_now("This terminal is not ready."))?;
            let payload = payload_for(self.text.as_str(), false, stands.takes_pastes)?;
            if terminal::types(cx, child, &payload) {
                return Ok(Done {}.into());
            }
            if cx.model[Terminals].is_live(child) {
                return cx.wait(on::word(TYPE_WAIT), SendTextWait { tab: self.tab, child, payload, submit: false });
            }
            return Err(not_now("This terminal is not accepting input."));
        }
        if !cx.caller.is_user() && agent_needs_user(cx.model, session) {
            return Err(not_now("This session's agent is waiting for the user."));
        }
        let st = state(cx.model, self.tab);
        match st {
            ShellState::Exited => return Err(Refusal::new(ErrorCode::Gone, "This shell has exited.")),
            ShellState::NotStarted => return Err(not_now("This shell has not started yet.")),
            ShellState::Starting if !cx.caller.is_user() => {
                let child = child.ok_or_else(|| not_now("This shell is still starting."))?;
                let wait = cx.model[Sessions].shell_startup.get(&self.tab).map_or(STARTUP_LIMIT, |deadline| deadline.since(cx.now().mono).max(Duration::from_millis(100)));
                return cx.wait(on::word(wait), WaitForPrompt { tab: self.tab, child, text: self.text.as_str().to_owned(), submit });
            }
            ShellState::Running if !cx.caller.is_user() => return Err(not_now("A program is running in this shell. Wait for its prompt.")),
            _ => {}
        }
        let child = child.ok_or_else(|| not_now("This shell has not started yet."))?;
        let stands = terminal::stands(cx.model, child).ok_or_else(|| not_now("This shell's terminal is not ready."))?;
        let payload = payload_for(self.text.as_str(), submit, stands.takes_pastes)?;
        if !cx.caller.is_user() {
            return send_controlled(cx, self.tab, child, payload);
        }
        if terminal::types(cx, child, &payload) {
            if submit {
                terminal::ask_front(cx, child);
            }
            return Ok(Done {}.into());
        }
        if cx.model[Terminals].is_live(child) {
            return cx.wait(on::word(TYPE_WAIT), SendTextWait { tab: self.tab, child, payload, submit });
        }
        Err(not_now("This shell is not accepting input."))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct CopiedSelection;
impl Step for CopiedSelection {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(came?.into())
    }
}

impl Handle<Sessions> for TerminalCopySelection {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let tab = agents::tab(cx, self.tab)?;
        if !cx.caller.is_user() && cx.model[Sessions].session(tab.session)?.is_atlas() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user copies from Atlas's tabs."));
        }
        if !cx.model[Terminals].has_tab(self.tab) && !matches!(tab.kind, Kind::Shell | Kind::Agent) {
            return Err(Refusal::new(ErrorCode::WrongKind, "This tab has no terminal."));
        }
        Ok(Target { harmless: true, ..Target::new(panes::reach(cx, tab.session), Is::Thing { started: false, taken_over: false }) })
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let tab = agents::tab(cx, self.tab)?;
        if !cx.model[Terminals].has_tab(self.tab) && tab.child().is_none() {
            return Err(not_now("This tab has no running terminal."));
        }
        cx.wait(on::call(None, CallWhat::CopySelection(CopySelection { tab: self.tab })), CopiedSelection)
    }
}

// ---- lifecycle & news

fn drop_waits(cx: &mut Cx<'_>, tab: TabId, why: &Refusal) {
    cx.end_with(why, |step: &LaidOutShell<TabReply>| step.job.tab == tab);
    cx.end_with(why, |step: &LaidOutShell<PaneReply>| step.job.tab == tab);
    cx.end(&Err(why.clone()), |step: &StartingShell<TabReply>| step.job.tab == tab);
    cx.end(&Err(why.clone()), |step: &StartingShell<PaneReply>| step.job.tab == tab);
    cx.end_with(why, |step: &WaitForPrompt| step.tab == tab);
    cx.end_with(why, |step: &WaitInputResult| step.tab == tab);
    cx.end_with(why, |step: &SendTextWait| step.tab == tab);
}

pub(super) fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let Some(row) = cx.model[Sessions].tabs.get(&tab).filter(|row| row.kind == Kind::Shell && row.agent.is_none()).cloned() else { return };
    drop_waits(cx, tab, &Refusal::new(ErrorCode::Cancelled, "Its tab was closed."));
    let sessions = &mut cx.model[Sessions];
    sessions.shell_going.remove(&tab);
    sessions.shell_starting.remove(&tab);
    sessions.shell_startup.remove(&tab);
    sessions.typed.remove(&tab);
    sessions.why.remove(&tab);
    if let Some(child) = row.child() {
        if cx.model[Launches].get(child).is_some() {
            launch::let_go(cx, child);
        }
        terminal::shows(cx, tab, None, false);
    }
}

pub(super) fn begins(cx: &mut Cx<'_>) {
    let abandoned: Vec<TabId> = cx.model[Sessions].shell_starting.iter().map(|(id, _)| *id).collect();
    for tab in abandoned {
        cx.model[Sessions].shell_starting.remove(&tab);
        if cx.model[Sessions].tab(tab).is_ok_and(|row| row.kind == Kind::Shell && row.agent.is_none() && row.child().is_none()) {
            // Core crashed while waiting on `LaidOutShell` before spawning a child: clean up provisional tab.
            shell_fell(cx, tab, &Refusal::new(ErrorCode::Interrupted, "The shell did not finish starting before Deckhand restarted."));
        }
    }
    let shells: Vec<_> = cx.model[Sessions].tabs.iter().filter(|(_, row)| row.kind == Kind::Shell && row.agent.is_none()).map(|(id, row)| (*id, row.clone())).collect();
    for (tab, row) in shells {
        // Never overwrite an installer-owned local-only terminal already registered by `harness::install::start`.
        if cx.model[Terminals].has_tab(tab) {
            continue;
        }
        if let Some(child) = row.child()
            && launch::may_run(cx.model, child) != MayRun::No
        {
            terminal::shows(cx, tab, Some(child), false);
        }
    }
}

fn tab_for_child(model: &Model, child: ChildKey) -> Option<TabId> {
    model[Sessions].tabs.iter().find(|(_, row)| row.kind == Kind::Shell && row.agent.is_none() && row.child() == Some(child)).map(|(id, _)| *id)
}

fn settle_waiters_for(cx: &mut Cx<'_>, tab: TabId) {
    let st = state(cx.model, tab);
    if st != ShellState::Starting {
        cx.model[Sessions].shell_startup.remove(&tab);
        cx.end(&(), |step: &WaitForPrompt| step.tab == tab);
    }
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    if let Some(terminal::News::Panes(link)) = news.of() {
        let link = *link;
        let ready: Vec<TabId> = cx.model[Sessions].shell_going.iter().map(|(tab, _)| *tab).filter(|tab| shows_pane(cx.model, link, *tab)).collect();
        cx.end(&(), |step: &LaidOutShell<TabReply>| step.link == link && ready.contains(&step.job.tab));
        cx.end(&(), |step: &LaidOutShell<PaneReply>| step.link == link && ready.contains(&step.job.tab));
    }
    if let Some(terminal::News::Attached { children, .. }) = news.of() {
        let live: Vec<(TabId, ChildKey, u64)> = cx.model[Sessions]
            .tabs
            .iter()
            .filter_map(|(id, row)| {
                if row.kind != Kind::Shell || row.agent.is_some() {
                    return None;
                }
                let child = row.child()?;
                let (_, _, rec) = children.iter().find(|(k, _, r)| *k == child && r.process == Process::Running)?;
                Some((*id, child, rec.age_ms))
            })
            .collect();
        for (tab, child, age_ms) in live {
            begin_startup_clock_with_age(cx, tab, child, Duration::from_millis(age_ms));
            terminal::ask_front(cx, child);
        }
    }
    if let Some(terminal::News::Typed { child, by, sent_off }) = news.of()
        && by.is_user()
        && let Some(tab) = tab_for_child(cx.model, *child)
    {
        if cx.model[Sessions].shell_going.get(&tab).is_some() {
            cx.model[Sessions].typed.insert(tab, ());
        }
        // Plan §3.2: if the user types while a command is waiting for the prompt, refuse the waiting command.
        let why = not_now("The user typed in this shell before it reached a prompt.");
        cx.end_with(&why, |step: &WaitForPrompt| step.tab == tab);
        if sent_off.is_some() {
            terminal::ask_front(cx, *child);
        }
    }
    if let Some(terminal::News::Status(child)) = news.of()
        && let Some(tab) = tab_for_child(cx.model, *child)
    {
        if cx.model[Terminals].is_settled(*child) {
            cx.model[Sessions].shell_startup.remove(&tab);
        }
        terminal::ask_front(cx, *child);
        settle_waiters_for(cx, tab);
    }
    if let Some(terminal::News::Front { child, .. }) = news.of()
        && let Some(tab) = tab_for_child(cx.model, *child)
    {
        settle_waiters_for(cx, tab);
    }
    if let Some(terminal::News::InputResult { child, ask, result }) = news.of() {
        cx.end(result, |step: &WaitInputResult| step.child == *child && step.ask == *ask);
    }
    if let Some(terminal::News::Accepted(child)) = news.of()
        && terminal::stands(cx.model, *child).is_some_and(|s| s.is_read)
    {
        cx.end(&(), |step: &SendTextWait| step.child == *child);
    }
    if matches!(news.of(), Some(terminal::News::HolderHasRoom)) {
        let ready: Vec<ChildKey> = cx.waiting::<SendTextWait>().filter(|step| terminal::stands(cx.model, step.child).is_some_and(|s| s.is_read)).map(|step| step.child).collect();
        if !ready.is_empty() {
            cx.end(&(), |step: &SendTextWait| ready.contains(&step.child));
        }
    }
    match news.of() {
        Some(launch::News::Runs { owner: Owner::Tab(tab), child, .. }) => {
            let (tab, child) = (*tab, *child);
            if let Ok(row) = cx.model[Sessions].tab(tab).cloned()
                && row.kind == Kind::Shell
                && row.agent.is_none()
            {
                let sessions = &mut cx.model[Sessions];
                sessions.shell_going.remove(&tab);
                sessions.typed.remove(&tab);
                sessions.why.remove(&tab);
                if let Some(session) = sessions.sessions.change(&row.session) {
                    session.unkept = false;
                }
                begin_startup_clock(cx, tab, child);
                terminal::ask_front(cx, child);
            }
            cx.end(&Ok(()), |step: &StartingShell<TabReply>| step.job.tab == tab && step.child == child);
            cx.end(&Ok(()), |step: &StartingShell<PaneReply>| step.job.tab == tab && step.child == child);
        }
        Some(launch::News::Failed { owner: Owner::Tab(tab), child, why }) => {
            let (tab, child, why) = (*tab, *child, why.clone());
            if cx.model[Sessions].tab(tab).is_ok_and(|row| row.kind == Kind::Shell && row.agent.is_none() && row.child() == Some(child)) {
                shell_fell(cx, tab, &why);
            }
            cx.end(&Err(why.clone()), |step: &StartingShell<TabReply>| step.job.tab == tab && step.child == child);
            cx.end(&Err(why), |step: &StartingShell<PaneReply>| step.job.tab == tab && step.child == child);
        }
        Some(launch::News::Over { owner: Owner::Tab(tab), child, .. }) => {
            let (tab, child) = (*tab, *child);
            cx.model[Sessions].shell_startup.remove(&tab);
            if cx.model[Sessions].shell_going.get(&tab).is_some() && cx.model[Sessions].tab(tab).is_ok_and(|row| row.kind == Kind::Shell && row.agent.is_none() && row.child() == Some(child)) {
                let why = Refusal::new(ErrorCode::Interrupted, "The shell ended before it could start.");
                shell_fell(cx, tab, &why);
                cx.end(&Err(why.clone()), |step: &StartingShell<TabReply>| step.job.tab == tab && step.child == child);
                cx.end(&Err(why), |step: &StartingShell<PaneReply>| step.job.tab == tab && step.child == child);
            } else {
                let gone = Refusal::new(ErrorCode::Gone, "This shell has exited.");
                cx.end_with(&gone, |step: &WaitForPrompt| step.tab == tab);
                cx.end_with(&gone, |step: &WaitInputResult| step.tab == tab);
                cx.end_with(&gone, |step: &SendTextWait| step.tab == tab);
            }
        }
        _ => {}
    }
}
