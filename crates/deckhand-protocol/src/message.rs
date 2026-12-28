//! What goes over a link after the hello, both ways. A message is one JSON object with its `type`: in a
//! frame of channel 0, or on a line of its own.
//!
//! # What a client and the core promise each other
//! Whoever writes a client reads this first. The core's engine holds each of these, and proves it by its number
//! (`deckhand-core`, `engine/proofs/promises.rs`). `deckhand-sim stand-in` is that same engine, for the tests of a client.
//!
//! 1. **A link is of one run of a client, and its hello says which** (`hello::ClientRun`), on the first link too. A run is one
//!    start of a program, or one loading of a page. Whoever starts makes an id of its own, and never copies one to another page
//!    or program, nor how far its request ids have come. A run has one link at a time: the one that was opened last. Every other
//!    ends, and so does one whose hello comes late, also if the newer one is gone by then. All of this holds for as long as the
//!    core knows the run. It forgets one that has no link and nothing to come back for.
//!    - The core knows the run: it goes on, with the answers that it missed (4).
//!    - It doesn't: the run is this client's from now on.
//!    - The run asked something of the core before that was started anew: its answers aren't there any more, and
//!      `request.outcome` says what became of each request.
//!    - The run is somebody else's: the hello is refused with `already_exists`. That is every other caller, and the same one
//!      with another token. So whoever comes as somebody else than before, like a page whose browser was paired again, begins a
//!      new run. (Only after a start of the core may the token be another one.)
//!
//!    A link that named no run can send no commands, and everything else.
//! 2. **Nothing is passed over in silence.** Whoever waits for an answer gets one, or loses the link and hears why:
//!    - a command that can't be read or is too large, too deep or has too many keys: that request is refused, if the message
//!      says its id. The link goes on;
//!    - one that doesn't, or whose id isn't of this link's run, and a second hello, whatever it says: the link ends;
//!    - a hint that nobody waits for (`panes`, `facts`), or a kind of message of a later build: the core notes it in its log.
//! 3. **Each command has its `result` before anything is answered that came after it:** `final`, `pending` or
//!    `needs_confirmation`. After `pending` and `needs_confirmation` one `finished` follows, in any order with others.
//!    - So a `pong` says that all commands before its `ping` have their `result`, and a client can tell when one was lost. It
//!      waits for nothing else, and not for the user either. One that doesn't come in the time that a client gives it means a
//!      dead link. A question that stays open never does.
//!    - **An id that is sent again while its request still runs gets no second `result`,** whatever is sent with it.
//!    - One that is over gets its answer once more, and if it changed nothing, it is done anew for that. If its answer isn't
//!      kept, it is refused: `already_done` says that it was done, and `interrupted` that nobody can tell.
//! 4. **The welcome comes first, and says which answers come again** (`hello::Again`): after which serial, and up to which.
//!    Every answer after that is new. Without `again` the core has nothing of this run, and counts from 1.
//!    - A client keeps the serial up to which it has every answer, and says it in `received` and in its next hello. It isn't the
//!      highest one that it has seen: what is missing before that would never come.
//!    - **It sends nothing else before it has read the welcome:** only that says from where the core counts now. Whatever `after`
//!      is, the client takes it as its own and goes on from there:
//!      - more than the `received` of its hello: the answers between were let go, and never come. It asks with
//!        `request.outcome` what became of each request that is still open.
//!      - less than that: the core counts anew, for it was started anew or had forgotten this run. All that comes now is new,
//!        also under a number that was there before. (Whoever took the larger one would pass over the next answers, and then
//!        say that it has them.)
//!    - It may say less than it has: while an earlier request is open that may never have arrived, so that the core can still say
//!      `not_run` of it. Then what it has comes again, and it passes over that. And it goes by `up_to`, the last answer that the
//!      core gave: if it has more than that, the core counts anew.
//!    - What comes again can begin with a `finished` whose `pending` was read on an earlier link, or was let go and never came.
//!      It is taken like any other.
//!    - A new answer brings its streams, right behind it. What comes again brings none, also if they were cut off with their
//!      link: whoever still needs one reads it anew, with a new id.
//!    - It is what was said, also if its reader couldn't ask for it any more. But whoever asks for it once more, with
//!      `request.outcome` or with the same id, has to be somebody who may send such a command now. Everybody else hears only
//!      that it was done, or that it was refused and with which code.
//!    - The core keeps the answers for an hour without a link at the longest, and fewer if they are too many.
//!    - A second welcome, or an answer to an id that this client never sent, is a mistake of the core's: end the link.
//! 5. **`Welcome.commands` are those that this caller can do something with,** at once or after the user's yes, as of the
//!    hello. Whether one can be done to a certain thing, its answer says.
//! 6. **A link that the core ends says why, in its last message:** `refused`, in place of a welcome or at any time later. A
//!    link that ends without it was lost, or the core has stopped: come back. **It ends the link, and not what was asked.** What
//!    was sent before `refused` was read can be done or go on, whatever the code: its answer comes again on the next link, or
//!    `request.outcome` says what became of it. What to do after it hangs on its code:
//!    - `switched_off`: the user turned this way in off, web access for example. Stop, keep the pairing, and let the user try
//!      again;
//!    - `unknown_token`, `not_accepting`: this client isn't let in any more. Stop, and forget the token or the pairing;
//!    - `client_outdated`, `core_outdated`, `not_deckhand`: stop, and say so. `bad_message`, `hello_first`, `too_large`: the
//!      same, for one of the two has a mistake in it;
//!    - `already_exists`: another link has this run, or, for the window, a newer window is there. Whoever opened that link
//!      itself needs this one no more. Everybody else begins a new run, and a window ends;
//!    - `queue_full`: this client didn't read what it was sent. `too_many_links`, `timeout` and all others: come back, a
//!      little later each time.
//! 7. **A question says what its reader may answer.** Whoever is given the token may say yes (`confirm.accept`), and
//!    `may_cancel` says whether they may say no (`confirm.cancel`): to what they asked themselves, or could have agreed to. The
//!    user at the core's own machine may drop any. The view `confirmations` says the same of each question as the `result`.
//! 8. **Views.** `view.subscribe` brings everything whole, once. An empty one ends the views and brings nothing, like
//!    `view.unsubscribe`. An answer says in `needs` which revision shows what it speaks of. Whoever shows views holds the answer
//!    back until they have it (`Replica::covers`). It comes on this link or, if that is lost, with the first views of the next.
//!    A client without views can take the answer as it is.
//! 9. **Views never go back.** The first whole of a view after a welcome shows all that there is, and so it covers every `needs`
//!    that was told before. **It does so by itself:** whoever held an answer back on an earlier link gives it out then, and
//!    compares nothing. That is so if the core knows nothing of the run any more (a welcome without `again`), and if it was
//!    started anew. After that first one the revisions of a link only go up, and each is given once.
//!
//!    From link to link they go up as well, and so do the epochs, but for one case: the store isn't the one before, for an older
//!    one was put back, *and* the clock was set back. So take the first whole as it is, whatever its number.
//!
//! 10. **Terminals** (proven in `terminal/viewers/tests.rs`).
//!    - **Who is meant.** Each `terminal.attach` has a number, and one answer that names it: `terminal.attached` or
//!      `terminal.gone`. What comes unasked names the channel that it ends: the tab has another terminal or none, or typing goes
//!      on there anew. A client takes what names the last number that it sent, or the channel that it has, and nothing else.
//!      From the moment that it asks again or detaches it has no channel there.
//!    - **What it shows.** Another `run` than before: it forgets all that it had and typed. If `output` is where it is (`have`),
//!      the bytes go on there, and else a snapshot comes first. One can come at any time, in the place of bytes that were too
//!      many, or for what the one before couldn't say. Then all goes on from its offset, and it is shown from its end. Before
//!      the first one a client has nothing to go on from: it types only once it has that.
//!    - `Resize` and `Scroll` stand among the bytes, at their offset. What a client's own copy of the terminal would answer to
//!      the program goes nowhere: the core has answered.
//!    - **Credit.** On each channel 256 KiB of `Data` can be on their way. The client gives them back with `Credit`, once it has
//!      read them, and soon also the last few: a new snapshot waits for those. Nothing else counts.
//!    - **What was typed was taken, refused, or never heard of.** Taken is all up to `input`, and what the core's `Credit` adds
//!      to that. If `refused` is more than the client has heard of, or `takes` is false, all that it typed after that was
//!      refused, and it never sends it again; else the core has never heard of it, and it does.
//!    - **`Data` is what the user types, `Report` what the terminal says by itself:** the mouse, a wheel that turns into arrow
//!      keys, the keyboard's coming and going. Both count in one offset, and what is sent again is sent as what it was. Only
//!      `Data` says that the user is there. A `Report` can be thrown away while the program doesn't read.
//!    - **How large a terminal is, only the core says:** its `Resize` holds from its offset on. A client's says how much room it
//!      has there, whatever its offset: after each `attached`, and when that changes. Whoever typed or got the keyboard last
//!      decides, and everybody else scales or scrolls. `panes` is for terminals that aren't there yet.
//!    - `Focus` is said whether or not the program asked for it.
//!    - `ghostty` is only for the window of the core's own machine. Everybody else has to read `vt`.
//!
//! **The core asks, too.** It sends `call` to the client that can do it, and gets one `answer`. If the link ends before,
//! nobody waits for that any more.

use std::collections::BTreeMap;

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
    macros::{args, choice, names, one_of, union, wire},
    number::{Count, Positive, Serial},
    plugin::PluginBundle,
    policy::AgentRights,
    settings::NoticeSound,
    text::{AppLine, FileArg, HarnessId, Heading, HostPath, Line, Secret, Text, Wall, WebAddress},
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

    /// Latest home policy for an agent that has visited this peer. No rights means withdrawal.
    pub struct Visitor { agent: AgentId ; rights: AgentRights }
    /// Only a named action of the exact approved package travels as a plugin.
    pub struct PluginRequest { id: RequestId, call: crate::plugin::PluginCall }

    /// Again, or for other views: everything comes whole once more.
    pub struct ViewSubscribe { views: Vec<Selector> }
    pub struct ViewUnsubscribe {}
    /// `since`: the last event the client has, to be sent those it missed.
    pub struct EventsSubscribe { ; only: Vec<EventName>, session: SessionId, project: ProjectId, harness: HarnessId, since: EventPlace }
    pub struct EventsUnsubscribe {}

    /// The size of every pane on this client's screen, when it attaches and whenever one changes: by the
    /// layout, the font or the screen's scale. All of them each time. It is a hint, never a permission. `room`: what they
    /// share, on a client that lays panes out.
    pub struct Panes { panes: Vec<PaneSize> ; room: PaneRoom }
    #[derive(Copy, Eq)]
    pub struct PaneSize { pane: PaneId, grid: Grid }
    /// The room of all panes of a session together, the lines between them too, as if none were zoomed: in points, not in
    /// pixels of the screen. By it the core knows whether a pane can be split, and how large a new one will be.
    /// `cell_w` and `cell_h`: a letter in a terminal. `around_w` and `around_h`: what a pane with a shell has beside its
    /// terminal, like its tabs.
    #[derive(Copy)]
    pub struct PaneRoom { width: u32, height: u32, cell_w: f64, cell_h: f64, around_w: f64, around_h: f64 }
    /// What only this client knows of itself, whenever it changes. A hint, too.
    pub struct Facts { focused: bool, hidden: bool ; usage_visible: bool, light: bool, scale: f64, fps: u32 }

    /// Shows a terminal on this client. `attach`: a number of the client's own, another one each time on a link. The answer
    /// names it. `have`: what it still has of it.
    pub struct TerminalAttach { tab: TabId, attach: Count, formats: Vec<PictureFormat> ; have: TerminalPlace }
    /// The `run` that `terminal.attached` named, how far the client has read, and how often it has heard that something typed
    /// was refused.
    pub struct TerminalPlace { run: String, offset: Count, refused: Count }
    pub struct TerminalDetach { tab: TabId }
    /// Every answer up to this serial arrived, none is missing, and they needn't be kept.
    pub struct Received { serial: Count }
    /// The agent was shown all news up to this one.
    pub struct NewsSeen { seq: Count }
    pub struct Ping { n: Count }
    /// The answer to a `call`.
    pub struct Answer { call: Count, answer: Final }

    /// The window is about to start the program of an app tab, and waits for what that needs: `app.env`. What it then
    /// knows of the program, it says in `tab.report`. `attempt`: which start of this tab's it is, by the window's own count.
    pub struct AppStarts { tab: TabId, attempt: Count }
    /// A line for the app, as it is: it is shown or not, what the user typed in it, what an agent asks it.
    pub struct ToApp { tab: TabId, attempt: Count, line: AppLine }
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
        Visitor(Visitor) = "visitor",
        PluginCommand(PluginRequest) = "plugin_command",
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
        /// Only from this machine's window, as the next one is.
        AppStarts(AppStarts) = "app.starts",
        AppLine(ToApp) = "app.line",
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
    /// with it. Then, or when they don't, `finished` follows. `may_cancel`: whether this client may say no, as in
    /// `view::AskedToConfirm`.
    pub struct NeedsConfirmation { ask: AskId, summary: Text, may_cancel: bool ; token: AcceptToken, detail: Text }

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
one_of! {
    /// Whom this is for: whoever sent that `terminal.attach`, or, if nobody asked, whoever has the terminal on that channel,
    /// which is over with it.
    pub enum TerminalTo { Attach(Count) = "attach", Channel(Channel) = "channel" }
}
wire! {
    /// The terminal is on `channel` now. Its bytes go on at `output`, or a snapshot comes first. What was typed there was taken
    /// up to `input`, and something was refused so many times. `takes`: whether anything typed is taken from now on. If not, the
    /// program reads no more, or only the window of its own machine may type.
    pub struct TerminalAttached { tab: TabId, to: TerminalTo, channel: Channel, run: String, output: Count, input: Count, refused: Count, takes: bool, grid: Grid }
    /// It can't be shown, or not any more.
    pub struct TerminalGone { tab: TabId, to: TerminalTo, refusal: Refusal }
}

// ---- documents
wire! {
    /// A batch as the document took it, for a client with a view of it (`doc.open` with `attach`): `changes` of
    /// the text at `rev - 1`. `by`: whose it was, as `serial` in that client's `doc.open`; a client moves its own
    /// unsent edits over the batch, and at one place the text of the lower serial comes first. **With the same serial what
    /// is in the text already comes first:** one's own undo, before what one typed until it came back. Nobody gets their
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

// ---- the apps that this machine's window hosts
wire! {
    /// What its program gets in its environment, the token of this start among it. `attempt`: the one of the `app.starts` that it
    /// answers. The window starts nothing with that of another: it can come late, and that token is no longer good.
    pub struct AppEnv { tab: TabId, attempt: Count, env: BTreeMap<String, Secret> }
    /// A line of the app's, as it is: the answer to one that the window gave it, or the boxes for Inspect.
    pub struct FromApp { tab: TabId, line: AppLine }
    /// The app is connected, or isn't any more. `app`: what it calls itself.
    pub struct AppLink { tab: TabId, up: bool ; app: Line }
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
    /// Without `how` nobody knows how.
    pub struct TurnFinished { agent: AgentId, harness: HarnessId ; how: TurnEnd, tab: TabId, session: SessionId, message: Line }
    /// `title`: how the prompt begins, at most 64 bytes and without what is secret in it.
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
    /// Changes for this window link, starting from empty. Forget removals before accepting new generations.
    pub struct PluginBundles { plugins: Vec<PluginBundle>, removed: Vec<PluginId> }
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
    pub struct OpenOutside { url: WebAddress }
    pub struct RevealPath { path: HostPath }
    pub struct GoTo { tab: TabId ; line: Positive, column: Positive, anchor: Heading }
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

    /// `steer`: into the turn that runs, instead of after it. `expands`: a slash command at its beginning is run, as if the user had
    /// typed it. Otherwise it is text like any other.
    ///
    /// `delivery` counts up from 1 for each agent, and is this prompt's own, whatever link it goes over. Whoever lost the answer asks again
    /// with the same one. **An integration types each once:** the second is refused with `already_done`, or with `interrupted` if nobody
    /// can tell whether the first was typed. It knows that for as long as its program runs.
    pub struct GivePrompt { delivery: Positive, text: Text, wake: bool, steer: bool, expands: bool ; images: Vec<ImageData>, from: MailId }
    pub struct SetTitle { title: Line }
    pub struct ReloadSettings {}
    pub struct InterruptTurn {}
    /// `press`: a number that no other has. An integration that opens a file for it says it in `file.show`, before it answers this.
    pub struct UsePanel { panel: Line, row: Line, press: Count ; action: Line, text: Text }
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
    /// `number`: of this report, for every tab of this window together: a later one has a higher one, and the core passes over
    /// whatever isn't newer than what it has. After each welcome the window says all its open pages again, and may count anew.
    /// `document`: which one is in the tab. Each that is loaded there has another number, and the same one keeps its own.
    pub struct PageNews { tab: TabId, number: Count, document: Count, title: String, page: BrowserTab }
    /// `pid`: of the program that the window has started, which alone may use the token of that start. `door`: when it is
    /// ready, and when it moved to another screen. The app's hello is answered once both are known.
    pub struct AppNews { tab: TabId, attempt: Count, state: AppState ; message: Line, pid: u32, door: AppDoor, exit: Exit }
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
        /// For this machine's window only, as the next two are.
        AppEnv(AppEnv) = "app.env",
        AppSaid(FromApp) = "app.said",
        AppLink(AppLink) = "app.link",
        /// The code of the approved plugins' panels, for a window.
        PluginBundles(PluginBundles) = "plugin.bundles",
        Call(Call) = "call",
        Toast(Toast) = "toast",
        Pong(Pong) = "pong",
    }
}

impl CoreMessage {
    /// Whether only the window of the core's own machine may be sent it.
    pub fn is_for_window(&self) -> bool {
        matches!(self, Self::AppEnv(_) | Self::AppSaid(_) | Self::AppLink(_) | Self::PluginBundles(_))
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

/// Why a client's message wasn't taken, and who waits for an answer to it.
#[derive(Debug, Clone, PartialEq)]
pub struct BadMessage {
    pub refusal: Refusal,
    pub waits: Waits,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Waits {
    /// This request is refused, and the link goes on.
    Request(RequestId),
    /// Nobody can tell for what: the link ends.
    Somebody,
    /// It was a hint, or of a kind that this build doesn't have.
    Nobody,
}

/// What nobody gets an answer to. A client isn't told that one of these couldn't be read. (To an `answer`, whoever asked for
/// it is told that it didn't come.)
const HINTS: &[&str] = &["view.unsubscribe", "events.unsubscribe", "panes", "facts", "terminal.detach", "received", "news.seen", "tab.report", "app.line", "answer"];

/// Reads what a client sent. The link stays usable after a bad one that says which request it is, and that is told as
/// exactly what is wrong as it lets us. Good or bad, it takes at most `READ_FACTOR_MAX` times its size in memory.
pub fn read_client(bytes: &[u8]) -> Result<ClientMessage, BadMessage> {
    read_asked(bytes, CLIENT_BYTES_MAX, CLIENT_JSON)
}
/// The same on the link of another machine: whatever its Deckhand took from a client is read here, too, with what it
/// put around it.
pub fn read_passed_on(bytes: &[u8]) -> Result<ClientMessage, BadMessage> {
    read_asked(bytes, FRAME_BYTES_MAX, PASSED_ON_JSON)
}
fn read_asked(bytes: &[u8], most: u32, limits: JsonLimits) -> Result<ClientMessage, BadMessage> {
    let too_large = || (ErrorCode::TooLarge, format!("A message has at most {most} bytes, and this one {}.", bytes.len()));
    let read = if bytes.len() > most as usize { Err(too_large()) } else { json::check(bytes, limits).map_err(|BadJson(why)| (ErrorCode::BadMessage, format!("This can't be read: {why}."))) };
    let read = read.and_then(|()| json::parse(bytes).map_err(|why| wrong(bytes, &json::why(&why))));
    let read = read.and_then(|message| match &message {
        ClientMessage::Command(Request { command, .. }) | ClientMessage::AgentCommand(AgentRequest { command, .. }) => one_line(command, bytes).map(|()| message),
        ClientMessage::Panes(Panes { room: Some(room), .. }) => room.check().map_err(|why| wrong(bytes, why)).map(|()| message),
        _ => Ok(message),
    });
    read.map_err(|(code, message)| {
        let [kind, id] = json::words(bytes, [&["type"], &["id"]]);
        let waits = match (id.as_str().and_then(|id| id.parse().ok()), kind.as_str()) {
            // (one who says hello waits for a welcome, whatever else it says, and there is only one on a link)
            (_, Some("hello")) => Waits::Somebody,
            (Some(request), _) => Waits::Request(request),
            (None, Some(kind)) if HINTS.contains(&kind) || !ClientMessage::KINDS.contains(&kind) => Waits::Nobody,
            (None, _) => Waits::Somebody,
        };
        BadMessage { refusal: Refusal::new(code, message), waits }
    })
}
impl PaneRoom {
    /// Whether panes can have this room: what isn't so would make a size of a new terminal that is none. (Asked here, as
    /// it isn't a `checked!` type.)
    pub fn check(&self) -> Result<(), &'static str> {
        let Self { width, height, cell_w, cell_h, around_w, around_h } = *self;
        let is_room = |points: f64| (0. ..=65_535.).contains(&points);
        let fits = [width.into(), height.into(), around_w, around_h].into_iter().all(is_room) && [cell_w, cell_h].iter().all(|points| (1. ..=1000.).contains(points));
        if fits { Ok(()) } else { Err("panes have a room of 0 to 65535 points, and a letter in them has 1 to 1000 points") }
    }
}
/// What is wrong with JSON that isn't a message.
fn wrong(bytes: &[u8], why: &str) -> (ErrorCode, String) {
    let [kind, command] = json::words(bytes, [&["type"], &["command", "type"]]);
    match command.as_str() {
        // (its name is in the sentence, so what is wrong with it is said as if it came by itself)
        Some(name) if kind == "command" || kind == "agent_command" => wrong_command(name, &json::within("command", why)),
        _ => (ErrorCode::BadMessage, format!("This isn't a message that a client can send: {why}.")),
    }
}
fn wrong_command(name: &str, why: &str) -> (ErrorCode, String) {
    match CommandName::from_name(name) {
        Some(name) => (ErrorCode::BadArguments, format!("{name}: {why}.")),
        None => (ErrorCode::UnknownCommand, format!("There is no command {:?}.", json::short(name))),
    }
}
/// An app gets its parameters verbatim. Check the original bytes, before `Json` made a line of them.
fn one_line(command: &Command, bytes: &[u8]) -> Result<(), (ErrorCode, String)> {
    if matches!(command, Command::AppCall(_)) && bytes.iter().any(|c| matches!(c, b'\r' | b'\n')) {
        return Err(wrong_command("app.call", "a call to an app must be one line"));
    }
    Ok(())
}
/// One command by itself, for a program of ours that sends what somebody else wrote: a plugin's worker, a script. It is
/// refused as the core would refuse it.
pub fn read_command(bytes: &[u8]) -> Result<Command, Refusal> {
    let refuse = |(code, message): (_, String)| Refusal::new(code, message);
    json::check(bytes, CLIENT_JSON).map_err(|BadJson(why)| refuse((ErrorCode::BadMessage, format!("This can't be read: {why}."))))?;
    let command = json::parse(bytes).map_err(|why| {
        let ([kind], why) = (json::words(bytes, [&["type"]]), json::why(&why));
        refuse(wrong_command(kind.as_str().unwrap_or_default(), &why))
    })?;
    one_line(&command, bytes).map_err(refuse)?;
    Ok(command)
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
