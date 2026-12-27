//! Shells in tabs, typing into them, and copying from a terminal's selection.
//!
//! **A shell tab appears as starting before its program runs.** If its start fails before anything
//! ever ran and nobody typed into it, only that tab and its empty leaf go away (an old pane tree is
//! never restored). A shell started by splitting a pane computes its terminal size from the split
//! leaf at start time, not at request time.

use std::{collections::BTreeMap, time::Duration};

use deckhand_holder_wire::{ChildKey, launch::Role};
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
    policy::Reach,
    text::Line,
    view::{ShellState, ShellTab},
};

use super::{
    Change, Closes, Front, Kind, Sessions, Side, Tab, To, agents, change,
    membership::not_now,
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
/// How long `terminal.send_text` waits for prior input bytes to drain before refusing as busy.
const TYPE_WAIT: Duration = Duration::from_secs(2);

// ---- view state

/// Current state of a shell tab for views, close checks, and `terminal.send_text`.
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
    if terminals.running(child).is_some() {
        return ShellState::Running;
    }
    if model[Launches].get(child).is_some() && launch::may_run(model, child) == MayRun::No {
        return ShellState::Exited;
    }
    match terminals.prompt(child) {
        Some(Prompt::Shown) => ShellState::AtPrompt,
        Some(Prompt::Left) => ShellState::Running,
        None if terminals.is_live(child) || model[Launches].get(child).is_some_and(|s| matches!(s.how, How::Runs(_))) => ShellState::Unknown,
        None => ShellState::Running,
    }
}

pub(super) fn shown(see: &See<'_>, tab: TabId) -> ShellTab {
    let sessions = &see.model[Sessions];
    let exit = sessions.exits.get(&tab).copied().flatten();
    let child = sessions.tab(tab).ok().and_then(Tab::child);
    let terminals = &see.model[Terminals];
    let program = child.and_then(|c| terminals.running(c)).map(Line::cleaned);
    let folder = child.and_then(|c| terminals.folder(c, "")).and_then(|host_path| Place::new(host_path.as_str()).ok()).and_then(|place| see.file_of(&place));
    ShellTab { state: state(see.model, tab), folder, program, exit }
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

fn the_pane_of(tab: TabId) -> String {
    format!("shell pane {tab}")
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
            let laid = cx.link().zip(pane).is_some_and(|(link, p)| cx.model[Terminals].shows_pane(link, p));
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
    terminal::shows(cx, job.tab, Some(child), false);
    cx.wait(on::word(START_WAIT), StartingShell::<R> { job, child, _reply: std::marker::PhantomData })
}

/// Takes back only this tab (and its empty leaf) when its start fails before anything ran and
/// nobody typed into it. Never restores an old pane tree.
fn shell_fell(cx: &mut Cx<'_>, tab: TabId, why: &Refusal) {
    let sessions = &mut cx.model[Sessions];
    sessions.shell_going.remove(&tab);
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
            return Err(why);
        }
        start_now(cx, self.job)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        shell_fell(cx, self.job.tab, said);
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
        came.and_then(|inner| inner)?;
        let sessions = &mut cx.model[Sessions];
        sessions.shell_going.remove(&self.job.tab);
        sessions.typed.remove(&self.job.tab);
        sessions.why.remove(&self.job.tab);
        if let Some(session) = sessions.sessions.change(&self.job.session) {
            session.unkept = false;
        }
        Ok(R::make(cx, &self.job)?.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        shell_fell(cx, self.job.tab, said);
    }
}

fn open_shell<R: ReplyOf>(cx: &mut Cx<'_>, session: SessionId, folder: Place, to: To, front: Front, size: Option<StartSize>) -> Outcome<R> {
    let tab = begin_tab(cx, session, to, front)?;
    let job = ShellJob { tab, session, folder, size, no: cx.unit() };
    match cx.link().filter(|_| size == Some(StartSize::NotLaidOut)) {
        Some(link) if !shows_pane(cx.model, link, tab) => cx.wait(on::end_of(&the_pane_of(tab), LAID_OUT_WAIT), LaidOutShell::<R> { job, link, _reply: std::marker::PhantomData }),
        _ => start_now(cx, job),
    }
}

#[derive(Debug, Clone, PartialEq)]
struct OpenShellInFolder {
    session: SessionId,
    pane: Option<PaneId>,
    size: Option<StartSize>,
}
impl Step for OpenShellInFolder {
    type Came = Place;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<TabReply> {
        let folder = came?;
        let session = cx.model[Sessions].session(self.session)?;
        if !cx.caller.is_user()
            && let Some(open) = session.works_in()
        {
            workspace::is_part_of(cx.model, open, &folder)?;
        }
        let to = self.pane.map_or(To::Side(Side::Main), |pane| To::Pane { pane, index: None });
        let front = panes::front(cx, None);
        open_shell(cx, self.session, folder, to, front, self.size)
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
            return cx.wait(on::work(agents::LooksIn { within, is_here: matches!(cx.caller, Caller::UserHere {}) }), OpenShellInFolder { session: self.session, pane: self.pane, size: self.size });
        }
        let folder = default_folder(cx.model, self.session);
        let to = self.pane.map_or(To::Side(Side::Main), |pane| To::Pane { pane, index: None });
        let front = panes::front(cx, None);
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

fn payload_for(text: &str, submit: bool, takes_pastes: bool) -> Result<String, Refusal> {
    let mut out = if takes_pastes && text.contains('\n') { format!("\x1b[200~{text}\x1b[201~") } else { text.to_owned() };
    if submit {
        out.push('\r');
    }
    if out.len() > PIECE_MAX {
        return Err(Refusal::new(ErrorCode::BadArguments, "Text is too long for a single terminal write."));
    }
    Ok(out)
}

#[derive(Debug, Clone, PartialEq)]
struct SendTextWait {
    tab: TabId,
    child: ChildKey,
    payload: String,
}
impl Step for SendTextWait {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came.map_err(|_| Refusal::new(ErrorCode::Busy, "This shell is busy reading earlier input."))?;
        let tab = agents::tab(cx, self.tab)?;
        if tab.child() != Some(self.child) || state(cx.model, self.tab) == ShellState::Exited {
            return Err(Refusal::new(ErrorCode::Gone, "This shell has exited."));
        }
        if !cx.caller.is_user() && state(cx.model, self.tab) != ShellState::AtPrompt {
            return Err(not_now("This shell is no longer at its prompt."));
        }
        if terminal::types(cx, self.child, &self.payload) {
            return Ok(Done {}.into());
        }
        Err(Refusal::new(ErrorCode::Busy, "This shell is not accepting input right now."))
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
        if tab.kind == Kind::Agent || tab.agent.is_some() {
            return Err(Refusal::new(ErrorCode::WrongKind, "Only for shells. To say something to an agent, use `agent.send`."));
        }
        if tab.kind != Kind::Shell {
            return Err(Refusal::new(ErrorCode::WrongKind, "This tab has no shell to type into."));
        }
        let at = if is_own { Reach::OwnSession } else { Reach::AllLocal };
        Ok(Target::new(at, Is::Thing { started: false, taken_over: false }))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let tab = agents::tab(cx, self.tab)?;
        let session = tab.session;
        let child = tab.child();
        if !cx.caller.is_user()
            && let Some(main) = shown::main_agent(cx.model, session)
            && activity::does(cx.model, main).is_some_and(|(st, _)| matches!(st, ActivityState::NeedsUser(_)))
        {
            return Err(not_now("This session's agent is waiting for the user."));
        }
        match state(cx.model, self.tab) {
            ShellState::Exited => return Err(Refusal::new(ErrorCode::Gone, "This shell has exited.")),
            ShellState::NotStarted | ShellState::Starting => return Err(not_now("This shell is still starting.")),
            ShellState::Running if !cx.caller.is_user() => return Err(not_now("A program is running in this shell. Wait for its prompt.")),
            ShellState::Unknown if !cx.caller.is_user() => return Err(not_now("This shell has not reported a prompt, so Deckhand cannot tell whether it is idle.")),
            ShellState::AtPrompt | ShellState::Running | ShellState::Unknown => {}
        }
        let child = child.ok_or_else(|| not_now("This shell has not started yet."))?;
        let stands = terminal::stands(cx.model, child).ok_or_else(|| not_now("This shell's terminal is not ready."))?;
        let payload = payload_for(self.text.as_str(), self.submit == Some(true), stands.takes_pastes)?;
        if terminal::types(cx, child, &payload) {
            return Ok(Done {}.into());
        }
        if cx.model[Terminals].is_live(child) {
            return cx.wait(on::word(TYPE_WAIT), SendTextWait { tab: self.tab, child, payload });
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
        let is_own = own_session(cx) == Some(tab.session);
        let at = if is_own { Reach::OwnSession } else { Reach::AllLocal };
        Ok(Target { harmless: true, ..Target::new(at, Is::Thing { started: false, taken_over: false }) })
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
    cx.end_with(why, |step: &SendTextWait| step.tab == tab);
}

pub(super) fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let Some(row) = cx.model[Sessions].tabs.get(&tab).filter(|row| row.kind == Kind::Shell && row.agent.is_none()).cloned() else { return };
    drop_waits(cx, tab, &Refusal::new(ErrorCode::Cancelled, "Its tab was closed."));
    let sessions = &mut cx.model[Sessions];
    sessions.shell_going.remove(&tab);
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
    let shells: Vec<_> = cx.model[Sessions].tabs.iter().filter(|(_, row)| row.kind == Kind::Shell && row.agent.is_none()).map(|(id, row)| (*id, row.clone())).collect();
    for (tab, row) in shells {
        if let Some(child) = row.child()
            && launch::may_run(cx.model, child) != MayRun::No
        {
            terminal::shows(cx, tab, Some(child), false);
        }
    }
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    if let Some(terminal::News::Panes(link)) = news.of() {
        let ready: Vec<TabId> = cx.model[Sessions].shell_going.iter().map(|(tab, _)| *tab).filter(|tab| shows_pane(cx.model, *link, *tab)).collect();
        for tab in ready {
            cx.end_of(&the_pane_of(tab), &Ok(()));
        }
    }
    if let Some(terminal::News::Typed { child, by, .. }) = news.of()
        && by.is_user()
    {
        let found = cx.model[Sessions].tabs.iter().find(|(_, row)| row.kind == Kind::Shell && row.agent.is_none() && row.child() == Some(*child)).map(|(id, _)| *id);
        if let Some(tab) = found
            && cx.model[Sessions].shell_going.get(&tab).is_some()
        {
            cx.model[Sessions].typed.insert(tab, ());
        }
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
            cx.end(&Ok(()), |step: &StartingShell<TabReply>| step.job.tab == *tab && step.child == *child);
            cx.end(&Ok(()), |step: &StartingShell<PaneReply>| step.job.tab == *tab && step.child == *child);
        }
        Some(launch::News::Failed { owner: Owner::Tab(tab), child, why }) => {
            cx.end(&Err(why.clone()), |step: &StartingShell<TabReply>| step.job.tab == *tab && step.child == *child);
            cx.end(&Err(why.clone()), |step: &StartingShell<PaneReply>| step.job.tab == *tab && step.child == *child);
        }
        Some(launch::News::Over { owner: Owner::Tab(tab), child, .. }) => {
            let why = Refusal::new(ErrorCode::Interrupted, "The shell ended before it could start.");
            cx.end(&Err(why.clone()), |step: &StartingShell<TabReply>| step.job.tab == *tab && step.child == *child);
            cx.end(&Err(why), |step: &StartingShell<PaneReply>| step.job.tab == *tab && step.child == *child);
        }
        _ => {}
    }
}
