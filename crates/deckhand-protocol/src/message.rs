//! What goes over a link after the hello, both ways. A message is one JSON object with its `type`: in a
//! frame of channel 0, or on a line of its own.
//!
//! **Asking.** A client sends `command` with a request id of its own. It gets one `result`: the final answer,
//! `pending`, or a question for the user that comes first. After one of the last two, one `finished` follows
//! with the final answer. If the link is lost in between, the client says in its next hello which answers it
//! has, and is sent the others. If even that fails, `request.outcome` says what became of the request.
//!
//! **The core asks, too.** It sends `call` to the client that can do it, and gets one `answer`.

use serde::Serialize;
use serde_json::Value;

use crate::{
    activity::{ActivityState, Outcome},
    agent::{News, TurnEnd},
    caller::Caller,
    command::{
        Command, CommandArgs, CommandName,
        agents::{ImageData, Tone},
        automation::{ExecStatusReply, RunRow, ServiceStatus},
        desk::NoticeKind,
    },
    error::{ErrorCode, Refusal},
    frame::{Channel, Grid},
    hello::{Refused, Welcome},
    id::{AgentId, AskId, ConversationId, HasIds, JobId, MailId, PaneId, PluginId, ProjectId, RequestId, SeeId, ServiceId, SessionId, TabId, no_ids},
    json::{self, BadJson},
    limits::{CLIENT_JSON, CORE_JSON},
    macros::{args, choice, names, union, wire},
    plugin::PluginBundle,
    policy::AgentRights,
    text::{FileArg, HarnessId, HostPath, Line, Secret, Text, Wall},
    view::{AppState, BrowserTab, Selector, ViewDelta, ViewFull, ViewRev},
};

// ---- asking the core
/// A command, as its sender's own.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Request {
    pub id: RequestId,
    pub command: Command,
}

args! {
    /// An agent's command on its way to another machine: as the agent's, never as the user's. A message of
    /// its own, so that nobody who overlooks a field takes it for the user's. `rights`: as the agent's own
    /// machine worked them out. The other applies its own rules on top.
    pub struct AgentRequest { id: RequestId, agent: AgentId, rights: AgentRights, command: Command }

    /// Again, or for other views: everything comes whole once more.
    pub struct ViewSubscribe { views: Vec<Selector> }
    pub struct ViewUnsubscribe {}
    /// `since`: the last event the client has, to be sent those it missed.
    pub struct EventsSubscribe { ; only: Vec<EventName>, session: SessionId, project: ProjectId, harness: HarnessId, since: u64 }
    pub struct EventsUnsubscribe {}

    /// The size of every pane on this client's screen, when it attaches and whenever one changes: by the
    /// layout, the font or the screen's scale. All of them each time. It is a hint, never a permission.
    pub struct Panes { panes: Vec<PaneSize> }
    #[derive(Copy, Eq)]
    pub struct PaneSize { pane: PaneId, grid: Grid }
    /// What only this client knows of itself, whenever it changes. A hint, too.
    pub struct Facts { focused: bool, hidden: bool ; usage_visible: bool, light: bool, scale: f64, fps: u32 }

    /// Shows a terminal on this client. `have`: what it still has of it.
    pub struct TerminalAttach { tab: TabId, formats: Vec<PictureFormat> ; have: StreamPlace }
    pub struct TerminalDetach { tab: TabId }
    /// Every answer up to this serial arrived, and needn't be kept.
    pub struct Received { serial: u64 }
    /// The agent was shown all news up to this one.
    pub struct NewsSeen { seq: u64 }
    pub struct Ping { n: u64 }
}

wire! {
    /// Where somebody is in a stream. `run`: which program it is of, since a restarted one begins at 0.
    pub struct StreamPlace { run: String, offset: u64 }
}
choice! {
    /// `frame::SnapshotFormat`, in words.
    pub enum PictureFormat { Vt, Ghostty }
}

/// The answer to a `call`.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(deny_unknown_fields)]
pub struct Answer {
    pub call: u64,
    pub answer: Final,
}

union! {
    "type"
    /// What a client sends once its hello was accepted.
    #[allow(clippy::large_enum_variant, reason = "one at a time")]
    pub enum ClientMessage {
        Command(Request) = "command",
        AgentCommand(AgentRequest) = "agent_command",
        ViewSubscribe(ViewSubscribe) = "view.subscribe",
        ViewUnsubscribe(ViewUnsubscribe) = "view.unsubscribe",
        EventsSubscribe(EventsSubscribe) = "events.subscribe",
        EventsUnsubscribe(EventsUnsubscribe) = "events.unsubscribe",
        Panes(Panes) = "panes",
        Facts(Facts) = "facts",
        TerminalAttach(TerminalAttach) = "terminal.attach",
        TerminalDetach(TerminalDetach) = "terminal.detach",
        Received(Received) = "received",
        NewsSeen(NewsSeen) = "news.seen",
        /// Only from this machine's window.
        TabReport(TabReportMessage) = "tab.report",
        Answer(Answer) = "answer",
        Ping(Ping) = "ping",
    }
}

// ---- the core's answers
/// How a command ended. Exactly one of these for each request, whatever happens meanwhile.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
#[cfg_attr(feature = "export", derive(ts_rs::TS, schemars::JsonSchema))]
#[serde(tag = "end")]
pub enum Final {
    /// `reply` is of the command's own type: `CommandArgs::Reply`.
    #[serde(rename = "ok")]
    Ok { reply: Value },
    #[serde(rename = "refused")]
    Refused { refusal: Refusal },
}

impl Final {
    pub fn ok<C: CommandArgs>(reply: &C::Reply) -> Self {
        Self::Ok { reply: serde_json::to_value(reply).expect("a reply is JSON") }
    }
    /// The answer to a `C`. A reply that isn't one of `C`'s is a mistake of whoever sent it.
    pub fn read<C: CommandArgs>(self) -> Result<C::Reply, Refusal> {
        match self {
            Self::Ok { reply } => serde_json::from_value(reply).map_err(|why| Refusal::new(ErrorCode::Internal, format!("The answer to {} can't be read: {why}.", C::NAME))),
            Self::Refused { refusal } => Err(refusal),
        }
    }
}
impl From<Refusal> for Final {
    fn from(refusal: Refusal) -> Self {
        Self::Refused { refusal }
    }
}
/// A reply's own ids aren't seen here, since only its command says what it is: `CommandName::ids_in_reply`.
impl HasIds for Final {
    fn each_id(&mut self, see: SeeId<'_>) {
        if let Self::Refused { refusal } = self {
            refusal.each_id(see);
        }
    }
}

wire! {
    pub struct Finally { answer: Final }
    /// The one `finished` is on its way.
    pub struct Pending {}
    /// The user has to agree first. A client that may ask them has the token, and sends `confirm.accept`
    /// with it. Then, or when they don't, `finished` follows.
    pub struct NeedsConfirmation { ask: AskId, summary: Text ; token: Secret, detail: Text }

    /// `needs`: the view this speaks of. Whoever reads both a view stream and results that can overtake it
    /// waits until `Replica::covers` says so. It may name something that is gone again by then.
    /// `serial` counts a link's answers, for `received`.
    pub struct ResultMessage { id: RequestId, serial: u64, needs: ViewRev, result: Said }
    pub struct Finished { id: RequestId, serial: u64, needs: ViewRev, answer: Final }
}
union! {
    "state"
    /// What is said to a command at once.
    pub enum Said {
        Final(Finally) = "final",
        Pending(Pending) = "pending",
        NeedsConfirmation(NeedsConfirmation) = "needs_confirmation",
    }
}

// ---- terminals
wire! {
    /// The terminal is on `channel` now. Its bytes go on at `output` or a snapshot comes first; what the user
    /// types goes on at `input`, so nothing that had arrived is typed again.
    pub struct TerminalAttached { tab: TabId, channel: Channel, run: String, output: u64, input: u64, grid: Grid }
    /// It can't be shown, or not any more.
    pub struct TerminalGone { tab: TabId, refusal: Refusal }
}

// ---- events
macro_rules! events {
    ($( $(#[$m:meta])* $v:ident($t:ty) = $name:tt; )*) => {
        names! { pub enum EventName { $( $(#[$m])* $v = $name ),* } }
        union! {
            "event"
            /// Something that happened, for whoever listens. What is so now is in the views.
            pub enum Happened { $( $(#[$m])* $v($t) = $name ),* }
        }
        impl Happened {
            pub fn name(&self) -> EventName {
                match self { $( Self::$v(_) => EventName::$v ),* }
            }
        }
    };
}
events! {
    /// A command was done or refused.
    Command(CommandEvent) = "command";
    SessionOpened(SessionOpened) = "session.opened";
    SessionClosed(SessionClosed) = "session.closed";
    SessionFocused(SessionFocused) = "session.focused";
    /// A tab's program ended.
    TabExited(TabExited) = "tab.exited";
    AgentChanged(AgentChanged) = "agent.changed";
    TurnFinished(TurnFinished) = "turn.finished";
    /// The user, or somebody for them, gave an agent something to do.
    PromptSubmitted(PromptSubmitted) = "prompt.submitted";
    ServiceChanged(ServiceChanged) = "service.changed";
    JobFinished(JobFinished) = "job.finished";
    NoticePosted(NoticePosted) = "notice.posted";
    /// For the plugin whose action it is.
    PluginAction(PluginActionEvent) = "plugin.action";
    /// For the plugin that ran it.
    PluginExecDone(PluginExecDone) = "plugin.exec_done";
    /// Once a minute, for plugins that look at the time.
    Tick(Tick) = "core.tick";
}
wire! {
    /// `arguments` without texts and secrets. A private reply isn't in it either.
    pub struct CommandEvent { command: CommandName, by: Caller, ok: bool ; arguments: Value, code: ErrorCode }
    pub struct SessionOpened { session: SessionId ; project: ProjectId, harness: HarnessId, conversation: ConversationId }
    pub struct SessionClosed { session: SessionId, by: Caller ; project: ProjectId }
    pub struct SessionFocused { session: SessionId, title: Line }
    pub struct TabExited { tab: TabId, session: SessionId, outcome: Outcome ; exit_code: i32 }
    pub struct AgentChanged { agent: AgentId, harness: HarnessId, from: ActivityState, to: ActivityState ; tab: TabId, session: SessionId }
    pub struct TurnFinished { agent: AgentId, harness: HarnessId, how: TurnEnd ; tab: TabId, session: SessionId, message: Line }
    pub struct PromptSubmitted { agent: AgentId, harness: HarnessId ; tab: TabId, session: SessionId, title: Line }
    pub struct ServiceChanged { service: ServiceId, status: ServiceStatus, restarts: u32 ; last_exit: Outcome }
    pub struct JobFinished { job: JobId, name: Line, run: RunRow }
    pub struct NoticePosted { kind: NoticeKind, title: Line ; summary: Line, session: SessionId, tab: TabId }
    pub struct PluginActionEvent { plugin: PluginId, action: Line ; args: Value, session: SessionId, project: ProjectId }
    pub struct PluginExecDone { plugin: PluginId, status: ExecStatusReply }
    pub struct Tick {}

    /// `seq` goes up by one with every event of this run of the core, those that this client doesn't get included.
    pub struct Event { seq: u64, at: Wall, what: Happened }
    /// These events are gone. The views say how everything is.
    pub struct Missed { from: u64, to: u64 }
    pub struct NewsMessage { news: Vec<News> }
    pub struct Toast { text: Line, tone: Tone }
    pub struct PluginBundles { plugins: Vec<PluginBundle> }
    pub struct Pong { n: u64 }
}

// ---- what the core asks of a client
wire! {
    /// Something only this client can do. It answers once, with `answer`, however late.
    pub struct Call { call: u64, what: CallWhat }

    /// A command for a page, an app or an editor that lives in the window. The core has checked who asks and
    /// has had it confirmed.
    pub struct TabCall { tab: TabId, by: Caller, command: Command }
    pub struct CopyText { text: Text }
    /// Marked as hidden. The window clears it again after `clear_ms`, if it is still what it put there.
    pub struct CopySecret { secret: Secret, clear_ms: u64 }
    pub struct CopySelection { tab: TabId }
    pub struct OpenOutside { url: Line }
    pub struct RevealPath { path: HostPath }
    pub struct GoTo { tab: TabId ; line: u32, column: u32, anchor: Line }
    /// The system's notification, with its sound.
    pub struct Notify { title: Line, body: Line, sound: bool ; session: SessionId, tab: TabId }
    /// Deckhand's own commands changed something in these folders: look again now.
    pub struct LookAgain { paths: Vec<HostPath> }
    pub struct ShowSetup { open: bool }
    /// The form for a job, filled in.
    pub struct ShowJobForm { open: bool ; job: JobId, text: Text }
    /// The core ends on purpose. The window ends, too, and doesn't try again.
    pub struct CloseWindow { why: Line }

    /// `steer`: into the turn that runs, instead of after it.
    pub struct GivePrompt { text: Text, wake: bool, steer: bool ; images: Vec<ImageData>, from: MailId }
    pub struct SetTitle { title: Line }
    pub struct ReloadSettings {}
    pub struct InterruptTurn {}
    pub struct UsePanel { panel: Line, row: Line ; action: Line, text: Text }
}
union! {
    "do"
    #[allow(clippy::large_enum_variant, reason = "one at a time")]
    pub enum CallWhat {
        // of this machine's window
        Tab(TabCall) = "tab",
        CopyText(CopyText) = "copy_text",
        CopySecret(CopySecret) = "copy_secret",
        CopySelection(CopySelection) = "copy_selection",
        OpenOutside(OpenOutside) = "open_outside",
        Reveal(RevealPath) = "reveal",
        GoTo(GoTo) = "go_to",
        Notify(Notify) = "notify",
        LookAgain(LookAgain) = "look_again",
        ShowSetup(ShowSetup) = "show_setup",
        ShowJobForm(ShowJobForm) = "show_job_form",
        CloseWindow(CloseWindow) = "close_window",
        // of an integration that said it can
        Prompt(GivePrompt) = "prompt",
        SetTitle(SetTitle) = "set_title",
        Reload(ReloadSettings) = "reload",
        Interrupt(InterruptTurn) = "interrupt",
        Panel(UsePanel) = "panel",
    }
}
impl CallWhat {
    /// Whether only the window of the core's own machine may be asked. Never a browser or another machine.
    pub fn is_for_window(&self) -> bool {
        match self {
            Self::Tab(_) | Self::CopyText(_) | Self::CopySecret(_) | Self::CopySelection(_) | Self::OpenOutside(_) | Self::Reveal(_) | Self::GoTo(_) | Self::Notify(_) => true,
            Self::LookAgain(_) | Self::ShowSetup(_) | Self::ShowJobForm(_) | Self::CloseWindow(_) => true,
            Self::Prompt(_) | Self::SetTitle(_) | Self::Reload(_) | Self::Interrupt(_) | Self::Panel(_) => false,
        }
    }
}

args! {
    /// What a page, an app or the files of a tab did by themselves. It is somebody else's word: it changes
    /// what is shown of that tab, and nothing else.
    pub struct TabReportMessage { what: TabNews }
    pub struct PageNews { tab: TabId, title: String, page: BrowserTab }
    pub struct AppNews { tab: TabId, state: AppState ; message: Line }
    pub struct PopupNews { opener: TabId, url: String }
    /// The window's watcher saw these change.
    pub struct FilesNews { paths: Vec<FileArg> }
}
union! {
    "kind"
    pub enum TabNews {
        Page(PageNews) = "page",
        App(AppNews) = "app",
        /// A page opened another one, which gets a tab beside it.
        Popup(PopupNews) = "popup",
        Files(FilesNews) = "files",
    }
}

union! {
    "type"
    /// What the core sends.
    #[allow(clippy::large_enum_variant, reason = "one at a time")]
    pub enum CoreMessage {
        Welcome(Welcome) = "welcome",
        Refused(Refused) = "refused",
        Result(ResultMessage) = "result",
        Finished(Finished) = "finished",
        ViewFull(ViewFull) = "view.full",
        ViewDelta(ViewDelta) = "view.delta",
        TerminalAttached(TerminalAttached) = "terminal.attached",
        TerminalGone(TerminalGone) = "terminal.gone",
        Event(Event) = "event",
        Missed(Missed) = "missed",
        /// For an agent, through its integration.
        News(NewsMessage) = "news",
        /// The code of the approved plugins' panels, for a window.
        PluginBundles(PluginBundles) = "plugin.bundles",
        Call(Call) = "call",
        Toast(Toast) = "toast",
        Pong(Pong) = "pong",
    }
}

macro_rules! by_hand {
    ($($t:ident { $($f:ident),* })*) => { $(
        impl HasIds for $t {
            fn each_id(&mut self, see: SeeId<'_>) { $( self.$f.each_id(see); )* }
        }
        #[cfg(test)]
        impl crate::sample::Sample for $t {
            fn sample(from: &mut crate::sample::Source) -> Self { Self { $( $f: crate::sample::Sample::sample(from) ),* } }
        }
    )* };
}
by_hand! { Request { id, command } Answer { call, answer } }
no_ids!(Channel);

// ---- reading and writing
/// A message as the bytes that are sent.
pub fn write(message: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(message).expect("a message is JSON")
}

/// Why a client's message wasn't taken, and which request to answer, if it says so.
#[derive(Debug, Clone, PartialEq)]
pub struct BadMessage {
    pub request: Option<RequestId>,
    pub refusal: Refusal,
}

/// Reads what a client sent. The link stays usable after a bad one.
pub fn read_client(bytes: &[u8]) -> Result<ClientMessage, BadMessage> {
    let bad = |request, code, message: String| BadMessage { request, refusal: Refusal::new(code, message) };
    json::check(bytes, CLIENT_JSON).map_err(|BadJson(why)| bad(None, ErrorCode::BadMessage, format!("This can't be read: {why}.")))?;
    serde_json::from_slice(bytes).map_err(|why| {
        // Say what is wrong as exactly as the message lets us.
        let any: Value = serde_json::from_slice(bytes).unwrap_or_default();
        let request = any["id"].as_str().and_then(|id| id.parse().ok());
        let is_command = matches!(any["type"].as_str(), Some("command" | "agent_command"));
        match any["command"]["type"].as_str() {
            Some(name) if is_command => match CommandName::from_name(name) {
                Some(name) => bad(request, ErrorCode::BadArguments, format!("{name}: {why}.")),
                None => bad(request, ErrorCode::UnknownCommand, format!("There is no command {:?}.", name.chars().take(80).collect::<String>())),
            },
            _ => bad(request, ErrorCode::BadMessage, format!("This isn't a message that a client can send: {why}.")),
        }
    })
}

/// Reads what the core sent.
pub fn read_core(bytes: &[u8]) -> Result<CoreMessage, BadJson> {
    json::read(bytes, CORE_JSON)
}
