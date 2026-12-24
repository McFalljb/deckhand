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
    activity::{ActivityState, Exit, Outcome},
    agent::{News, TurnEnd, WaitsFor},
    authority::AcceptToken,
    caller::Caller,
    command::{
        Command, CommandArgs, CommandName,
        agents::{ImageData, Tone},
        automation::{ExecStatusReply, RunRow, ServiceHealth, ServiceStatus},
        desk::NoticeKind,
        files::DocChange,
    },
    error::{ErrorCode, Refusal},
    frame::{Channel, Grid},
    hello::{Refused, Welcome},
    id::{AgentId, AskId, ConversationId, DocId, JobId, MailId, PaneId, PluginId, ProjectId, RequestId, ServiceId, SessionId, StoreEpoch, TabId, no_ids},
    json::{self, BadJson, Json, JsonLimits, Typed},
    limits::{CLIENT_BYTES_MAX, CLIENT_JSON, CORE_JSON, FRAME_BYTES_MAX, PASSED_ON_JSON},
    macros::{args, choice, names, union, wire},
    number::{Count, Serial},
    plugin::PluginBundle,
    policy::AgentRights,
    settings::NoticeSound,
    text::{FileArg, HarnessId, HostPath, Line, Secret, Text, Wall},
    version::OrNew,
    view::{AppState, BrowserTab, Mark, Selector, ViewDelta, ViewFull, ViewLarge, ViewRev},
};

// ---- asking the core
args! {
    /// A command, as its sender's own.
    pub struct Request { id: RequestId, command: Command }
    /// An agent's command on its way to another machine: as the agent's, never as the user's. A message of
    /// its own, so that nobody who overlooks a field takes it for the user's. `rights`: as the agent's own
    /// machine worked them out. The other applies its own rules on top.
    pub struct AgentRequest { id: RequestId, agent: AgentId, rights: AgentRights, command: Command }

    /// Again, or for other views: everything comes whole once more.
    pub struct ViewSubscribe { views: Vec<Selector> }
    pub struct ViewUnsubscribe {}
    /// `since`: the last event the client has, to be sent those it missed.
    pub struct EventsSubscribe { ; only: Vec<EventName>, session: SessionId, project: ProjectId, harness: HarnessId, since: EventPlace }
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
    pub struct Received { serial: Count }
    /// The agent was shown all news up to this one.
    pub struct NewsSeen { seq: Count }
    pub struct Ping { n: Count }
    /// The answer to a `call`.
    pub struct Answer { call: Count, answer: Final }
}

args! {
    /// Which event of which run of the core. `epoch`: as in every `ViewRev`. `seq` begins at 1 in each run, and goes up
    /// by one with every event, those that this client doesn't get included.
    #[derive(Copy, Eq, PartialOrd, Ord)]
    pub struct EventPlace { epoch: Serial, seq: Count }
    /// Where somebody is in a stream. `run`: which program it is of, since a restarted one begins at 0.
    pub struct StreamPlace { run: String, offset: Count }
}
choice! {
    /// `frame::SnapshotFormat`, in words.
    pub enum PictureFormat { Vt, Ghostty }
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
args! {
    /// `reply` is of the command's own type: `CommandArgs::Reply`. Its ids are seen only by who knows the
    /// command: `CommandName::ids_in_reply`. Where that isn't clear from the request, `Replied` says it.
    pub struct WithReply { reply: Typed }
    pub struct WithRefusal { refusal: Refusal }
}
union! {
    "end"
    /// How a command ended. Exactly one of these for each request, whatever happens meanwhile.
    pub enum Final {
        Ok(WithReply) = "ok",
        Refused(WithRefusal) = "refused",
    }
}

impl Final {
    pub fn ok<C: CommandArgs>(reply: &C::Reply) -> Self {
        Self::Ok(WithReply { reply: Typed::of(reply) })
    }
    /// The answer to a `C`. A reply that isn't one of `C`'s is a mistake of whoever sent it.
    pub fn read<C: CommandArgs>(self) -> Result<C::Reply, Refusal> {
        match self {
            Self::Ok(WithReply { reply }) => reply.read().map_err(|why| Refusal::new(ErrorCode::Internal, format!("The answer to {} can't be read: {why}.", C::NAME))),
            Self::Refused(WithRefusal { refusal }) => Err(refusal),
        }
    }
}
impl From<Refusal> for Final {
    fn from(refusal: Refusal) -> Self {
        Self::Refused(WithRefusal { refusal })
    }
}

wire! {
    pub struct Finally { answer: Final }
    /// The one `finished` is on its way.
    pub struct Pending {}
    /// The user has to agree first. A client that may ask them has the token, and sends `confirm.accept`
    /// with it. Then, or when they don't, `finished` follows.
    pub struct NeedsConfirmation { ask: AskId, summary: Text ; token: AcceptToken, detail: Text }

    /// `needs`: the view this speaks of. Whoever reads both a view stream and results that can overtake it
    /// waits until `Replica::covers` says so. It may name something that is gone again by then.
    /// `serial` counts a link's answers, for `received`.
    pub struct ResultMessage { id: RequestId, serial: Count, needs: ViewRev, result: Said }
    pub struct Finished { id: RequestId, serial: Count, needs: ViewRev, answer: Final }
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
    pub struct TerminalAttached { tab: TabId, channel: Channel, run: String, output: Count, input: Count, grid: Grid }
    /// It can't be shown, or not any more.
    pub struct TerminalGone { tab: TabId, refusal: Refusal }
}

// ---- documents
wire! {
    /// A batch as the document took it, for a client with a view of it (`doc.open` with `attach`): `changes` of
    /// the text at `rev - 1`. `by`: whose it was, as `serial` in that client's `doc.open`; a client moves its own
    /// unsent edits over the batch, and at one place the text of the lower serial comes first. Nobody gets their
    /// own `doc.edit` back, whose reply says the revision, but does get their undo and what the core did itself.
    /// `saved`: `command::files::unsaved`.
    pub struct DocPatch { doc: DocId, rev: Count, by: Serial, changes: Vec<DocChange> ; saved: Count }
    /// The batch that made `rev` can't be sent: open the document again, and send the unsent edits on that text.
    pub struct DocAnew { doc: DocId, rev: Count }
    /// The colours of the text at `rev`, for a browser that types in it. Each run is 16 times its length plus its
    /// token, in UTF-16 units with a line end as one. With `splice` they replace a part; without `runs` the
    /// document has none any more.
    pub struct DocSyntax { doc: DocId, rev: Count ; runs: Vec<u32>, splice: SyntaxSplice }
    /// Of the colours at revision `base`: from `at` on, `delete` units go.
    pub struct SyntaxSplice { base: Count, at: u32, delete: u32 }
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
    /// The dot of a tab moved (`TabRow.mark`), with an agent or without. Whoever wants to know how a tab is needs no other.
    TabChanged(TabChanged) = "tab.changed";
    /// An agent is at something else, also one without a tab.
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
    /// Every 30 seconds, for plugins that look at the time.
    Tick(Tick) = "core.tick";
}
wire! {
    /// `arguments` without texts and secrets, and only for a listener on this machine: nobody else could tell
    /// whose ids they are. A private reply isn't in it either.
    pub struct CommandEvent { command: OrNew<CommandName>, by: Caller, ok: bool ; arguments: Typed, code: ErrorCode }
    pub struct SessionOpened { session: SessionId ; project: ProjectId, harness: HarnessId, conversation: ConversationId }
    /// `emptied`: its last tab was closed, and it went with that.
    pub struct SessionClosed { session: SessionId, by: Caller, emptied: bool ; project: ProjectId, harness: HarnessId, conversation: ConversationId }
    pub struct SessionFocused { session: SessionId, title: Line }
    pub struct TabExited { tab: TabId, session: SessionId, outcome: Outcome ; exit: Exit }
    /// `waits_for`: what the user has to do, if `to` is `waiting` or `question` and it is known.
    pub struct TabChanged { tab: TabId, session: SessionId, from: Mark, to: Mark ; agent: AgentId, harness: HarnessId, waits_for: WaitsFor }
    pub struct AgentChanged { agent: AgentId, harness: HarnessId, from: ActivityState, to: ActivityState ; tab: TabId, session: SessionId }
    pub struct TurnFinished { agent: AgentId, harness: HarnessId, how: TurnEnd ; tab: TabId, session: SessionId, message: Line }
    pub struct PromptSubmitted { agent: AgentId, harness: HarnessId ; tab: TabId, session: SessionId, title: Line }
    pub struct ServiceChanged { service: ServiceId, status: ServiceStatus, health: ServiceHealth, restarts: u32 ; last_exit: Outcome, exit: Exit }
    pub struct JobFinished { job: JobId, name: Line, run: RunRow }
    pub struct NoticePosted { kind: NoticeKind, title: Line ; summary: Line, session: SessionId, tab: TabId }
    pub struct PluginActionEvent { plugin: PluginId, action: Line ; args: Json, session: SessionId, project: ProjectId }
    pub struct PluginExecDone { plugin: PluginId, status: ExecStatusReply }
    pub struct Tick {}

    pub struct Event { place: EventPlace, at: Wall, what: Happened }
    /// What came after `since`, the last event that the client has, up to `to`: that is gone. They can be of two runs, and
    /// then nobody knows how many it was. The views say how everything is.
    pub struct Missed { since: EventPlace, to: EventPlace }
    pub struct NewsMessage { news: Vec<News> }
    pub struct Toast { text: Line, tone: Tone }
    pub struct PluginBundles { plugins: Vec<PluginBundle> }
    pub struct Pong { n: Count }
}

// ---- what the core asks of a client
wire! {
    /// Something only this client can do. It answers once, with `answer`, however late.
    pub struct Call { call: Count, what: CallWhat }

    /// A command for a page, an app or an editor that lives in the window. The core has checked who asks and
    /// has had it confirmed. `doc.state` is answered only after everything that was typed in the document was sent.
    pub struct TabCall { tab: TabId, by: Caller, command: Command }
    pub struct CopyText { text: Text }
    /// Marked as hidden. The window clears it again after `clear_ms`, if it is still what it put there.
    pub struct CopySecret { secret: Secret, clear_ms: Count }
    pub struct CopySelection { tab: TabId }
    pub struct OpenOutside { url: Line }
    pub struct RevealPath { path: HostPath }
    pub struct GoTo { tab: TabId ; line: u32, column: u32, anchor: Line }
    /// A notice for a user who may look elsewhere, by the settings for its kind. `shown`: as a notification of the
    /// system, `in_front` also while Deckhand is in front. Otherwise only its sound is played. A click leads to the tab, the
    /// session or the job. `ask`, or `item` of `agent` with its `rev`: the only question that is open there, if it takes a
    /// text, so that the user can reply in the notification itself (`ask.answer`, `action_item.answer`). A plugin's
    /// notice never has one.
    pub struct Notify { kind: NoticeKind, title: Line, body: Line, shown: bool, in_front: bool, sound: NoticeSound ; session: SessionId, tab: TabId, job: JobId, agent: AgentId, ask: AskId, item: Line, rev: Count }
    /// Deckhand's own commands changed something in these folders: look again now.
    pub struct LookAgain { paths: Vec<HostPath> }
    /// `main_folder`: what it offers as the main folder while there is none. `found`: where Deckhand read of it. No view has
    /// them, since they come from the user's own instructions for agents.
    pub struct ShowSetup { open: bool ; main_folder: HostPath, found: Line }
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
    /// `door`: when it is ready, and when it moved to another screen.
    pub struct AppNews { tab: TabId, state: AppState ; message: Line, door: AppDoor }
    /// What an app's program needs to draw in its tab: the port its pictures go to and the key for this tab
    /// (`docs/ENGINE-BRIDGE.md`), the graphics device to make them on, and how often and how finely the screen shows them.
    pub struct AppDoor { service: Line, key: Secret, device: Count, fps: u32, scale: f64 }
    /// `background`: it was asked to open behind, with ⌘. `pane`: where the link was dropped.
    pub struct PopupNews { opener: TabId, url: String ; background: bool, pane: PaneId }
    /// The window's watcher saw these change.
    pub struct FilesNews { paths: Vec<FileArg> }
}
union! {
    "kind"
    #[allow(clippy::large_enum_variant, reason = "one at a time")]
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
        ViewLarge(ViewLarge) = "view.large",
        DocPatch(DocPatch) = "doc.patch",
        DocAnew(DocAnew) = "doc.anew",
        DocSyntax(DocSyntax) = "doc.syntax",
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

no_ids!(Channel);

// ---- reading and writing
/// A message as the bytes that are sent.
pub fn write(message: &impl Serialize) -> Vec<u8> {
    serde_json::to_vec(message).expect("a message is JSON")
}

impl Request {
    /// Whether it may be started now that a store of epoch `now` has nothing of it. One with an id of another epoch
    /// may have run before, and the store that knew is gone.
    pub fn may_start(&self, now: StoreEpoch) -> Result<(), Refusal> {
        let say = "It was sent before the last restart of that machine, and nobody can tell whether it was done.";
        if self.id.never_ran(now) { Ok(()) } else { Err(Refusal::new(ErrorCode::Interrupted, say)) }
    }
}

/// Why a client's message wasn't taken, and which request to answer, if it says so.
#[derive(Debug, Clone, PartialEq)]
pub struct BadMessage {
    pub request: Option<RequestId>,
    pub refusal: Refusal,
}

/// Reads what a client sent. The link stays usable after a bad one, which is told as exactly what is wrong as it
/// lets us. Good or bad, it takes at most `READ_FACTOR_MAX` times its size in memory.
pub fn read_client(bytes: &[u8]) -> Result<ClientMessage, BadMessage> {
    read_asked(bytes, CLIENT_BYTES_MAX, CLIENT_JSON)
}
/// The same on the link of another machine: whatever its Deckhand took from a client is read here, too, with what it
/// put around it.
pub fn read_passed_on(bytes: &[u8]) -> Result<ClientMessage, BadMessage> {
    read_asked(bytes, FRAME_BYTES_MAX, PASSED_ON_JSON)
}
fn read_asked(bytes: &[u8], most: u32, limits: JsonLimits) -> Result<ClientMessage, BadMessage> {
    let bad = |request, code, message: String| BadMessage { request, refusal: Refusal::new(code, message) };
    let sent = || json::words(bytes, [&["type"], &["id"], &["command", "type"]]);
    let request = |id: &Value| id.as_str().and_then(|id| id.parse().ok());
    if bytes.len() > most as usize {
        let [_, id, _] = sent();
        return Err(bad(request(&id), ErrorCode::TooLarge, format!("A message has at most {most} bytes, and this one {}.", bytes.len())));
    }
    json::check(bytes, limits).map_err(|BadJson(why)| bad(None, ErrorCode::BadMessage, format!("This can't be read: {why}.")))?;
    json::parse(bytes).map_err(|why| {
        let why = json::why(&why);
        let [kind, id, command] = sent();
        let request = request(&id);
        match command.as_str() {
            Some(name) if kind == "command" || kind == "agent_command" => match CommandName::from_name(name) {
                Some(name) => bad(request, ErrorCode::BadArguments, format!("{name}: {why}.")),
                None => bad(request, ErrorCode::UnknownCommand, format!("There is no command {:?}.", json::short(name))),
            },
            _ => bad(request, ErrorCode::BadMessage, format!("This isn't a message that a client can send: {why}.")),
        }
    })
}

/// What a client does with something that the core sent.
#[derive(Debug, Clone, PartialEq)]
#[allow(clippy::large_enum_variant, reason = "one at a time")]
pub enum FromCore {
    Message(CoreMessage),
    /// A message or an event of a later build.
    Skip,
    /// The core asks for something this build can't do. It is sent this, so that it doesn't wait.
    Answer(Answer),
}

pub fn read_core(bytes: &[u8]) -> Result<FromCore, BadJson> {
    json::check(bytes, CORE_JSON)?;
    json::parse(bytes).map(FromCore::Message).or_else(|why| {
        let why = json::why(&why);
        let [kind, event, call] = json::words(bytes, [&["type"], &["what", "event"], &["call"]]);
        let new = |name: &Value, known: &[&str]| name.as_str().is_some_and(|name| !known.contains(&name));
        match call.as_u64().and_then(Count::new) {
            _ if new(&kind, CoreMessage::KINDS) || kind == "event" && new(&event, Happened::KINDS) => Ok(FromCore::Skip),
            Some(call) if kind == "call" => Ok(FromCore::Answer(Answer { call, answer: Refusal::new(ErrorCode::ClientOutdated, format!("This client can't do that: {why}.")).into() })),
            _ => Err(BadJson(why)),
        }
    })
}
