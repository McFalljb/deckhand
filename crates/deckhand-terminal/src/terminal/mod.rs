//! Terminal emulators and the core's side of the holder's children.
//!
//! **For the domains above,** beside `News`:
//!
//! - `shows`: which child a tab shows, whenever that changes. Whoever looks at the tab is told, and moves on with it.
//! - `size_for`: what a new terminal starts with. If the command said that its pane isn't laid out yet, wait for `News::Panes`.
//! - `room_for`: how much room all panes together have, chosen the same way.
//! - `stands`, `types`: only for `harness::composer`, which types for somebody.
//! - `starts_with`: whoever starts a terminal says what `size_for` said, right after `launch::start`.
//!
//! **Whether a terminal is there says its row in `children`, and nothing else does.** `screens` is only its memory, and stays for one
//! turn more: a command that lets it go can still be refused. So everybody asks `screen`.

mod adopt;
mod checkpoint;
mod child;
mod look;
mod marks;
mod picture;
mod recover;
mod size;
mod tail;
mod typing;
mod viewers;
mod vt;

use std::{collections::VecDeque, time::Duration};

use deckhand_holder_wire::{
    ChildKey, Instance, Moment,
    attach::Attached,
    launch::{Kind, Size},
    message::{Code, Fault, InputResult, Needs, Piece, ToCore, ToHolder},
    record::{ChildRecord, Front as HolderFront, Process, Step},
};
use deckhand_protocol::{
    activity::Exit,
    caller::Caller,
    frame::{Channel, Frame, SnapshotFormat},
    id::{PaneId, TabId},
    message::Panes,
    settings::SettingName,
};

pub use crate::limits::PICTURE_FOR_MACHINE_MAX;
use adopt::{Arrived, Returns};
use child::Child;
pub use marks::Prompt;
use picture::{For, Later};
pub use recover::{AUTO_DELAYS, AUTO_STEADY, AutoSchedule, HolderAction, holder_action, holder_from_another_build, holder_recover_failed, holder_status};
use size::LaidOut;
pub use size::{StartsWith, room_for, size_for};
use tail::Tail;
use typing::Typing;
pub use typing::{Stands, stands, types};
use viewers::{At, Shown, Viewer};
pub use viewers::{attach, detach, flows, said_on, scrolls_down};
use vt::Vt;

use crate::{
    engine::{
        Cx, LinkId,
        above::{self, ForEngine},
        command::commands,
        io::{Effect, ProcessId},
        links,
    },
    model::{self, Domain, Model, rows::state},
    settings::{self, Settings},
};

#[derive(Clone, Debug, Default, PartialEq)]
struct Stdio {
    output: u64,
    errors: u64,
    ended: Option<ChildRecord>,
}

state! {
    pub struct Terminals {
        /// The holder that there is a link to.
        holder: Live<(), (Instance, u32)>,
        /// Session holder lifecycle for `holder.{replace,recover,restart}` and `StatusView`.
        life: Live<(), recover::HolderLife>,
        /// Automatic recovery backoff schedule for a proven-dead holder.
        auto_recover: Live<(), recover::AutoSchedule>,
        /// Per link: Child may arrive before the last Output and Errors frames.
        stdio: Live<ChildKey, Stdio>,
        /// The terminals that the holder was asked to start, until their programs run.
        starts: Live<ChildKey, Option<StartsWith>>,
        /// Those that it has, and that somebody wants.
        children: Live<ChildKey, Child>,
        /// Those that a core before this one had, and that aren't read back yet: `adopt`.
        returns: Live<ChildKey, Returns>,
        /// The one that was read back last, for its first turn. And the one whose file is still set aside, and whether that is good.
        arrived: Live<(), Arrived>,
        tried: Live<(), (ChildKey, bool)>,
        /// A worker is at the pictures on the drive, and whether a core that ends waits for that: `checkpoint`.
        at_drive: Live<(), bool>,
        /// Whose files are to go.
        litter: Live<ChildKey, ()>,
        /// The holder has said what it has, and the files of all others aren't gone yet.
        sweeps: Live<(), ()>,
        /// The next picture for the drive isn't taken before that, nor in the first turn after a key. The last one failed.
        kept_from: Live<(), Moment>,
        has_key: Live<(), ()>,
        cant_keep: Live<(), ()>,
        /// This core ends, and waits no longer than that for the drive.
        leaves_by: Live<(), Moment>,
        /// What `types` has sent, until it `counts`.
        typed: Live<ChildKey, String>,
        /// Whose output was read last, of those with some that waits.
        read_last: Live<(), ChildKey>,
        /// The terminals don't have the colours of now.
        repaints: Live<(), ()>,
        fronts: Live<ChildKey, Front>,
        /// What the holder last reported for a terminal's foreground group and termios (`ToCore::FrontIs`).
        front_seen: Live<ChildKey, HolderFront>,
        /// Only the latest sample requested since Enter can tell us who has the terminal.
        front_ask: Live<ChildKey, u64>,
        /// Output already here at submission. An old prompt, including replay after a crash, cannot clear it.
        submitted: Kept<ChildKey, u64> = "shell_submitted",
        /// How old the child already was (in ms) when this core first saw it from the holder.
        initial_age_ms: Live<ChildKey, u64>,
        /// Terminals that have observed OSC 133 or alternate screen (startup is one-way).
        settled: Live<ChildKey, ()>,
        /// Monotonic request id for `ToHolder::Front` / `ToHolder::InputIfIdle`.
        ask_seq: Live<(), u64>,
        /// Which child each tab shows.
        shown: Live<TabId, Shown>,
        viewers: Live<At, Viewer>,
        /// These links have no room for more of their terminals now.
        full: Live<LinkId, ()>,
        /// How a client has laid its panes out.
        panes: Live<LinkId, LaidOut>,
        /// What any terminal was given last.
        last_size: Live<(), Size>,
        /// No picture is made before that, and none for these before their own time.
        pictures_from: Live<(), Moment>,
        /// Only news changes these. See above: `screen`.
        screens: Loose<ChildKey, Screen>,
        /// Output that has come, and that its terminal hasn't read.
        waits: Loose<ChildKey, VecDeque<u8>>,
        no_picture: Loose<(ChildKey, For), Later>,
    }
}
/// A child's terminal: what it shows, what it printed last for whoever looks, and what is typed for it.
pub(super) struct Screen {
    vt: Vt,
    tail: Tail,
    typing: Typing,
    decides: Option<size::Decides>,
    /// Its program was told so, if it asked.
    has_keyboard: bool,
    /// How many bytes of the terminal's answers there was no room for, since the program doesn't read.
    unanswered: usize,
}
impl Screen {
    /// What the terminal itself says to its program.
    fn answers(&mut self, bytes: &[u8]) {
        self.unanswered += if self.typing.puts(bytes) { 0 } else { bytes.len() };
    }
}
#[derive(Debug, Clone)]
pub enum News {
    /// There is a link to this holder, and these are all the children that it has. `launch` says what becomes of them: `settled`.
    Attached { holder: Instance, children: Vec<(ChildKey, Kind, ChildRecord)> },
    /// The link is gone. The children may live on.
    HolderGone,
    /// It can be told something large again.
    HolderHasRoom,
    /// How the start of a child stands.
    Started { child: ChildKey, fate: Fate },
    /// The holder doesn't do something that it was asked for this child.
    Refused { child: ChildKey, code: Code },
    /// Its program has ended, and so has its output. Without an `exit` nobody knows how.
    Exited { child: ChildKey, exit: Option<Exit> },
    /// The user has typed something there: a key, and not what the terminal says of the mouse or of the keyboard.
    ///
    /// `sent_off`: it ended with Enter. The holder has that once it has accepted so many bytes (`Stands::accepted`).
    Typed { child: ChildKey, by: Caller, sent_off: Option<u64> },
    /// The holder has said how much it has of what was typed for this child: `stands`.
    Accepted(ChildKey),
    /// The program changed what it reports (OSC 7501) or whether it takes bracketed pastes.
    Status(ChildKey),
    /// The program printed live bytes on its terminal.
    Printed(ChildKey),
    /// This client has said how large its panes are: `size_for`.
    Panes(LinkId),
    /// Bytes printed on stdout by a non-terminal (`Kind::Stdio`) child.
    StdioOutput { child: ChildKey, offset: u64, bytes: Box<[u8]> },
    /// Bytes printed on stderr by a non-terminal (`Kind::Stdio`) child.
    StdioErrors { child: ChildKey, offset: u64, bytes: Box<[u8]> },
    /// The holder's latest record for a `Kind::Stdio` child (on attach or change).
    StdioRecord { child: ChildKey, record: ChildRecord },
    /// The holder reported a terminal's foreground group and line-editing state.
    Front { child: ChildKey, ask: u64, front: HolderFront },
    /// The holder answered a conditional write (`ToHolder::InputIfIdle`).
    InputResult { child: ChildKey, ask: u64, result: InputResult },
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fate {
    /// Nobody knows yet whether it runs.
    Starting,
    Ran(ProcessId),
    /// It ran, and `Exited` follows.
    Ended(ProcessId),
    /// It is certain that it never ran. `errno`: the system's reason.
    Failed {
        step: Step,
        errno: i32,
    },
}
impl Domain for Terminals {
    const FOR_ENGINE: ForEngine = ForEngine::Terminals(FOR_ENGINE);
    commands! { HolderReplace HolderRecover HolderRestart }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(links::News::Went(link)) = news.of() {
            viewers::went(cx, *link);
        }
        match news.of() {
            // (a command can do this, and still be refused)
            Some(settings::News::Colours) => _ = cx.model[Terminals].repaints.insert((), ()),
            Some(settings::News::Set(SettingName::KeepSessions)) => says_whether_to_keep(cx),
            _ => {}
        }
    }
    fn check(model: &Model) {
        let it = &model[Terminals];
        for screen in it.screens.values() {
            screen.tail.check();
            screen.typing.check();
        }
        it.check_viewers();
        it.check_children();
        recover::check(model);
    }
}
/// What it does for the engine.
pub const FOR_ENGINE: above::Terminals = above::Terminals {
    attached,
    holder_said,
    holder_has_room,
    holder_gone,
    holder_from_another_build,
    holder_recover_failed,
    says_whether_to_keep,
    starts: |cx, child| starts_with(cx, child, None),
    work_at: |model| model[Terminals].work_at(),
    goes_on,
    attach,
    detach,
    said_on,
    flows,
    panes,
    keeps_screens: checkpoint::keeps_screens,
};
/// Up to the last `max_bytes` printed bytes of a terminal, decoded lossily for status-rule matching.
pub fn recent_text(model: &Model, child: ChildKey, max_bytes: usize) -> Option<String> {
    let bytes = model[Terminals].screen(child)?.tail.recent(max_bytes);
    Some(String::from_utf8_lossy(&bytes).into_owned())
}
/// Forward only what a viewer can read, and only on its own local channel.
pub fn relay(cx: &mut Cx<'_>, link: LinkId, channel: Channel, frame: Frame<'_>) {
    let local = match frame {
        Frame::Data { offset, bytes, .. } => Frame::Data { channel, offset, bytes },
        Frame::Snapshot { offset, grid, format: SnapshotFormat::Vt, bytes, .. } => Frame::Snapshot { channel, offset, grid, format: SnapshotFormat::Vt, bytes },
        Frame::Resize { offset, grid, .. } => Frame::Resize { channel, offset, grid },
        Frame::Scroll { offset, .. } => Frame::Scroll { channel, offset },
        Frame::Credit { bytes, .. } => Frame::Credit { channel, bytes },
        _ => unreachable!("only checked viewer frames"),
    };
    let mut wire = Vec::new();
    local.write(&mut wire);
    cx.show(Sole(()), link, wire);
}

/// Says that it is `terminal` that speaks to the holder: nobody else can make one.
pub struct Sole(());
impl above::SpeaksForTerminals for Sole {}
#[cfg(any(test, feature = "testing"))]
impl Sole {
    pub fn of_a_test() -> Self {
        Self(())
    }
}

// ---- the session holder

/// Whether the children go on once this core is gone. The holder hears it when the store has it, and first of all on each link:
/// what it was told on another one may be from before.
pub fn says_whether_to_keep(cx: &mut Cx<'_>) {
    let setup = cx.model.engine.setup();
    let sessions = cx.model[Settings].keeps_sessions() || setup.is_tried || setup.gives_way;
    if cx.model[Terminals].holder().is_some() {
        cx.tell_holder(Sole(()), &ToHolder::Keep { sessions }, Effect::Writes).expect("it always fits");
    }
}

pub fn attached(cx: &mut Cx<'_>, it: Attached) {
    cx.model[Terminals].holder.insert((), (it.instance, it.holder.revision));
    recover::on_attached(cx, &it);
    for (key, _, record) in &it.children {
        cx.model[Terminals].initial_age_ms.insert(*key, record.age_ms);
    }
    says_whether_to_keep(cx);
    cx.tell(News::Attached { holder: it.instance, children: it.children });
}
/// `launch` has decided over each child on the holder's list. Those that somebody `wants` go on. Of any other nothing is asked, and
/// nothing is typed there: it is only news that it has ended. Whatever isn't on the list is gone.
pub fn settled(cx: &mut Cx<'_>, all: &[(ChildKey, Kind, ChildRecord)], wants: impl Fn(&Model, ChildKey) -> bool) {
    let is_gone = |key: &ChildKey| !all.iter().any(|(listed, ..)| listed == key);
    cx.model[Terminals].starts.remove_each(|key, _| is_gone(key));
    let gone: Vec<_> = cx.model[Terminals].all().into_iter().chain(cx.model[Terminals].returns.iter().map(|(key, _)| *key)).filter(is_gone).collect();
    gone.into_iter().for_each(|key| adopt::is_let_go(&mut cx.model[Terminals], key));
    cx.model[Terminals].children.remove_each(|key, _| is_gone(key));
    cx.model[Terminals].typed.remove_each(|key, _| is_gone(key));
    cx.model[Terminals].front_seen.remove_each(|key, _| is_gone(key));
    cx.model[Terminals].front_ask.remove_each(|key, _| is_gone(key));
    cx.model[Terminals].submitted.remove_each(|key, _| is_gone(key));
    cx.model[Terminals].initial_age_ms.remove_each(|key, _| is_gone(key));
    cx.model[Terminals].settled.remove_each(|key, _| is_gone(key));
    cx.model[Terminals].shown.remove_each(|_, shown| is_gone(&shown.child));
    for (key, kind, record) in all {
        if wants(cx.model, *key) {
            if *kind == Kind::Stdio {
                cx.tell(News::StdioRecord { child: *key, record: record.clone() });
            } else {
                child::listed(cx, *key, record);
                size::stands(cx, *key, record.size);
                input_stands(cx, *key, record);
            }
        }
        recorded(cx, *key, *kind, record);
    }
    cx.model[Terminals].sweeps.insert((), ());
    adopt::begins_next(cx);
}
pub fn holder_gone(cx: &mut Cx<'_>) {
    adopt::loses_its_link(cx);
    cx.model[Terminals].holder.remove(&());
    recover::on_gone(cx);
    cx.model[Terminals].stdio.remove_each(|_, _| true);
    cx.model[Terminals].front_seen.remove_each(|_, _| true);
    cx.model[Terminals].front_ask.remove_each(|_, _| true);
    cx.model[Terminals].all().into_iter().for_each(|child| stops_listening(cx, child));
    cx.tell(News::HolderGone);
    adopt::begins_next(cx);
}
pub fn holder_has_room(cx: &mut Cx<'_>) {
    cx.model[Terminals].all().into_iter().for_each(|child| typing::send(cx, child));
    cx.tell(News::HolderHasRoom);
}
pub fn holder_said(cx: &mut Cx<'_>, said: ToCore<'_>) {
    match said {
        ToCore::Child { key, kind, record } => {
            cx.tell(News::Started { child: key, fate: fate(&record) });
            if kind == Kind::Stdio {
                cx.tell(News::StdioRecord { child: key, record: record.clone() });
            } else {
                child::said(cx, key, &record);
                input_stands(cx, key, &record);
            }
            recorded(cx, key, kind, &record);
        }
        ToCore::Output { key, piece } => {
            if cx.model[Terminals].children.get(&key).is_some() {
                child::printed(cx, key, piece);
            } else {
                cx.tell(News::StdioOutput { child: key, offset: piece.offset, bytes: piece.bytes.into() });
                drained(cx, key, piece.offset + piece.bytes.len() as u64, 0);
            }
        }
        ToCore::Errors { key, piece } => {
            cx.tell(News::StdioErrors { child: key, offset: piece.offset, bytes: piece.bytes.into() });
            drained(cx, key, 0, piece.offset + piece.bytes.len() as u64);
        }
        ToCore::Refused { key: Some(key), code: code @ (Code::InputFull | Code::Gap), .. } => {
            if cx.model[Terminals].children.get(&key).is_some() {
                stops_listening(cx, key);
            } else {
                cx.tell(News::Refused { child: key, code });
            }
        }
        ToCore::FrontIs { key, ask, front } => {
            let terminals = &mut cx.model[Terminals];
            if terminals.front_ask.get(&key) == Some(&ask) && (terminals.is_live(key) || terminals.is_coming_back(key)) {
                terminals.front_ask.remove(&key);
                // An immediate sample of the shell itself may precede foreground handoff.
                if front.own && front.same_program && front.line_editing && terminals.front(key).is_some_and(|was| !was.own && was.group > 0) {
                    terminals.submitted.remove(&key);
                }
                terminals.front_seen.insert(key, front);
                cx.tell(News::Front { child: key, ask, front });
            }
        }
        ToCore::InputResult { key, ask, result } => {
            if result == InputResult::Written {
                scrolls_down(cx, key);
            }
            cx.tell(News::InputResult { child: key, ask, result });
        }
        // (also of one that it was asked something else about: whoever waits for its start knows)
        ToCore::Refused { key: Some(key), code, .. } => cx.tell(News::Refused { child: key, code }),
        _ => {}
    }
}
/// Tells the holder how far a `Kind::Stdio` child's stdout has been consumed, releasing holder buffer space.
pub fn confirm_stdio(cx: &mut Cx<'_>, child: ChildKey, offset: u64) {
    if cx.model[Terminals].holder().is_some() {
        cx.tell_holder(Sole(()), &ToHolder::Confirm { key: child, offset }, Effect::Writes).expect("it always fits");
        drained(cx, child, offset, 0);
    }
}
fn stops_listening(cx: &mut Cx<'_>, child: ChildKey) {
    typing::counts(cx, child);
    if let Some(screen) = cx.model[Terminals].screen_mut(child) {
        screen.typing.waits_for_its_word();
    }
}
fn input_stands(cx: &mut Cx<'_>, child: ChildKey, record: &ChildRecord) {
    typing::counts(cx, child);
    if let Some(screen) = cx.model[Terminals].screen_mut(child) {
        screen.typing.stands(record.input, record.process != Process::Running);
        typing::send(cx, child);
        cx.tell(News::Accepted(child));
    }
}
pub fn fate(record: &ChildRecord) -> Fate {
    match record.process {
        Process::Starting => Fate::Starting,
        Process::Failed { step, errno } => Fate::Failed { step, errno },
        Process::Running | Process::Ended { .. } => {
            let program = record.program.expect("one that ran has its process: `ChildRecord::check`");
            let fate = if record.process == Process::Running { Fate::Ran } else { Fate::Ended };
            fate(ProcessId { pid: program.pid.unsigned_abs(), started: program.born })
        }
    }
}
/// If it has ended: how, as far as anybody knows.
fn exit(record: &ChildRecord) -> Option<Option<Exit>> {
    let Process::Ended { code, signal, .. } = record.process else { return None };
    Some(code.map(Exit::Code).or(signal.map(Exit::Signal)))
}
/// If it has ended, and all that it printed is read.
fn recorded(cx: &mut Cx<'_>, child: ChildKey, kind: Kind, record: &ChildRecord) {
    if kind == Kind::Stdio {
        if matches!(record.process, Process::Failed { .. }) {
            cx.model[Terminals].stdio.remove(&child);
            return;
        }
        if cx.model[Terminals].stdio.get(&child).is_none() {
            cx.model[Terminals].stdio.insert(child, Stdio::default());
        }
        if exit(record).is_some() {
            cx.model[Terminals].stdio.change(&child).unwrap().ended = Some(record.clone());
            drained(cx, child, record.output_base, 0);
        }
        return;
    }
    tell_end(cx, child, record);
}
fn tell_end(cx: &mut Cx<'_>, child: ChildKey, record: &ChildRecord) {
    let (Some(exit), Process::Ended { out_end, .. }) = (exit(record), &record.process) else { return };
    if cx.model[Terminals].is_coming_back(child) {
        return;
    }
    // (of one that has no terminal here nobody reads any output)
    if cx.model[Terminals].children.get(&child).is_none() || *out_end <= cx.model[Terminals].read(child) {
        child::says_its_end(cx, child, exit);
        cx.tell(News::Exited { child, exit });
    }
}

fn drained(cx: &mut Cx<'_>, child: ChildKey, output: u64, errors: u64) {
    let Some(stream) = cx.model[Terminals].stdio.change(&child) else { return };
    stream.output = stream.output.max(output);
    stream.errors = stream.errors.max(errors);
    let Some(record) = &stream.ended else { return };
    if let Process::Ended { out_end, .. } = record.process
        && stream.output >= out_end
        && stream.errors >= record.errors_end
    {
        let exit = exit(record).unwrap();
        cx.model[Terminals].stdio.remove(&child);
        cx.tell(News::Exited { child, exit });
    }
}

/// The tab shows this child's terminal from now on, or none any more. `only_here`: nobody sees it or types there but in
/// this machine's own window, as in a setup, which installs programs here and asks for passwords.
pub fn shows(cx: &mut Cx<'_>, tab: TabId, child: Option<ChildKey>, only_here: bool) {
    // (a request can do this, and still be refused. So whoever looks is told in the next turn: `goes_on`)
    match child {
        Some(child) => _ = cx.model[Terminals].shown.insert(tab, Shown { child, only_here }),
        None => _ = cx.model[Terminals].shown.remove(&tab),
    }
}
/// How a client has laid its panes out. It says all of it each time.
pub fn panes(cx: &mut Cx<'_>, link: LinkId, it: Panes) {
    cx.model[Terminals].panes.insert(link, LaidOut::of(it));
    cx.tell(News::Panes(link));
}

// ---- for the child behind a terminal

/// Its terminal is here, and has read its output up to `offset`. `record`: as the holder has it. `starts`: of one that is only
/// starting now, what `size_for` said.
fn begins(cx: &mut Cx<'_>, child: ChildKey, vt: Vt, offset: u64, record: &ChildRecord, starts: Option<StartsWith>) {
    let shown_by = starts.and_then(|it| it.shown_by);
    if shown_by.is_some() {
        size::was_given(&mut cx.model[Terminals], vt.size());
    }
    let who = shown_by.and_then(|link| cx.model.engine.links().find(|(id, _)| **id == link)).and_then(|(_, link)| link.caller.clone());
    let decides = who.map(|who| size::Decides { who, at: None });
    let typing = Typing::new(record.input, record.process != Process::Running);
    cx.model[Terminals].screens.insert(child, Screen { vt, tail: Tail::new(offset), typing, decides, has_keyboard: false, unanswered: 0 });
}
/// What its terminal shows doesn't follow from what was printed before `offset`: whoever looks gets a picture of it. What was typed
/// stays, and how much of it was taken, and who decides over the size.
fn is_anew(cx: &mut Cx<'_>, child: ChildKey, offset: u64) {
    let screen = cx.model[Terminals].screen_mut(child).expect("whoever asks has looked");
    screen.tail = Tail::new(offset);
    screen.typing.is_shown_anew();
    viewers::is_shown_anew(cx, child);
}

/// The holder is asked to start this terminal: only then does anybody here listen to what it says of it. `it`: what `size_for` said,
/// if anybody asked. Whoever shows its pane decides over its size.
pub fn starts_with(cx: &mut Cx<'_>, child: ChildKey, it: Option<StartsWith>) {
    cx.model[Terminals].starts.insert(child, it);
}
/// Nobody wants it any more: it isn't there from now on, and no tab shows it. (Its memory goes in the next turn: `goes_on`.)
pub fn is_let_go(cx: &mut Cx<'_>, child: ChildKey) {
    cx.model[Terminals].stdio.remove(&child);
    cx.model[Terminals].shown.remove_each(|_, shown| shown.child == child);
    cx.model[Terminals].starts.remove(&child);
    adopt::is_let_go(&mut cx.model[Terminals], child);
    cx.model[Terminals].children.remove(&child);
    cx.model[Terminals].typed.remove(&child);
    cx.model[Terminals].front_seen.remove(&child);
    cx.model[Terminals].front_ask.remove(&child);
    cx.model[Terminals].submitted.remove(&child);
    cx.model[Terminals].initial_age_ms.remove(&child);
    cx.model[Terminals].settled.remove(&child);
}
/// What is left to do, a part of it each turn.
pub fn goes_on(cx: &mut Cx<'_>) {
    adopt::places(cx);
    adopt::begins_next(cx);
    let has_time = !checkpoint::goes_on(cx);
    child::goes_on(cx, has_time);
    viewers::goes_on(cx, has_time);
}

/// What runs in a terminal in front of its shell. (Only a test says so yet.)
#[derive(Debug, Clone, PartialEq)]
pub struct Front {
    program: Option<String>,
    stopping: bool,
}

impl Terminals {
    /// A stale machine stream must not receive anything after detach or channel replacement.
    pub fn has_viewer(&self, link: LinkId, channel: Channel) -> bool {
        self.viewers.get(&(link, channel)).is_some()
    }

    /// This terminal, if it is there.
    fn screen(&self, child: ChildKey) -> Option<&Screen> {
        self.children.get(&child).and_then(|_| self.screens.get(&child))
    }
    fn screen_mut(&mut self, child: ChildKey) -> Option<&mut Screen> {
        self.children.get(&child).and_then(|_| self.screens.get_mut(&child))
    }
    fn all(&self) -> Vec<ChildKey> {
        self.children.iter().map(|(child, _)| *child).collect()
    }
    /// The holder that there is a link to.
    pub fn holder(&self) -> Option<Instance> {
        self.holder.get(&()).map(|&(instance, _)| instance)
    }
    /// Revision advertised by the currently attached holder only.
    pub fn holder_revision(&self) -> Option<u32> {
        self.holder.get(&()).map(|&(_, revision)| revision)
    }
    /// Those that have ended, as the holder said it last, and how: also if some of the output never came.
    pub fn ended(&self) -> impl Iterator<Item = (ChildKey, Option<Exit>)> {
        let all = self.children.iter().map(|(key, child)| (key, &child.record)).chain(self.returns.iter().map(|(key, it)| (key, &it.record)));
        all.filter_map(|(key, record)| Some((*key, exit(record)?)))
    }
    /// Number of running terminal processes across active and returning children.
    pub(super) fn running_count(&self) -> u32 {
        let count = self.children.iter().map(|(_, child)| &child.record).chain(self.returns.iter().map(|(_, it)| &it.record)).filter(|record| record.process == Process::Running).count();
        u32::try_from(count).unwrap_or(u32::MAX)
    }
    /// Its program runs, and what it showed isn't here yet. Whoever draws its tab says so.
    pub fn is_coming_back(&self, child: ChildKey) -> bool {
        self.returns.get(&child).is_some() || self.children.get(&child).is_some_and(|it| self.read(child) < it.told())
    }
    /// When `goes_on` has something to do.
    pub fn work_at(&self) -> Option<Moment> {
        let reads = !self.waits.is_empty() || !self.repaints.is_empty() || self.let_go().next().is_some() || self.brings_back();
        if reads { Some(Moment(0)) } else { self.next_work().into_iter().chain(self.next_picture()).min() }
    }
    /// Whether this client has said how large it shows the pane.
    pub fn shows_pane(&self, link: LinkId, pane: PaneId) -> bool {
        self.panes.get(&link).is_some_and(|it| it.sizes.contains_key(&pane))
    }
    /// Whether any connected client has reported a laid-out size for this pane.
    pub fn any_shows_pane(&self, pane: PaneId) -> bool {
        self.panes.iter().any(|(_, it)| it.sizes.contains_key(&pane))
    }
    pub fn submitted(&self, child: ChildKey) -> bool {
        self.submitted.find(&child).is_some()
    }
    /// Foreground process group and termios state last reported by the holder (`ToCore::FrontIs`).
    pub fn front(&self, child: ChildKey) -> Option<HolderFront> {
        self.front_seen.get(&child).copied()
    }
    /// How old this child already was when this core first observed it from the holder.
    pub fn initial_age(&self, child: ChildKey) -> Duration {
        Duration::from_millis(self.initial_age_ms.get(&child).copied().unwrap_or(0))
    }
    /// Whether this terminal has observed OSC 133 or entered alternate screen (startup is one-way).
    pub fn is_settled(&self, child: ChildKey) -> bool {
        self.settled.get(&child).is_some()
    }
    /// Whether this terminal is currently using the alternate screen buffer (DEC modes 1049 or 47).
    pub fn alt_screen(&self, child: ChildKey) -> bool {
        self.screen(child).is_some_and(|s| s.vt.terminal().dec_mode(1049) == Some(true) || s.vt.terminal().dec_mode(47) == Some(true))
    }
    /// What its shell last said of its prompt (OSC 133). `None` if it never said, or has no screen.
    pub fn prompt(&self, child: ChildKey) -> Option<Prompt> {
        self.screen(child)?.vt.marks().prompt()
    }
    /// The folder its program last named (OSC 7), on this machine.
    pub fn folder(&self, child: ChildKey, host: &str) -> Option<deckhand_protocol::text::HostPath> {
        self.screen(child)?.vt.folder(host)
    }
    /// Whether this tab currently shows a terminal.
    pub fn has_tab(&self, tab: TabId) -> bool {
        self.shown.get(&tab).is_some()
    }
    /// Whether this child is still starting in the holder.
    pub fn is_starting(&self, child: ChildKey) -> bool {
        self.starts.get(&child).is_some()
    }
    /// Whether this child's process is currently running in the holder.
    pub fn is_live(&self, child: ChildKey) -> bool {
        self.children.get(&child).is_some_and(|c| c.record.process == Process::Running)
    }
    pub fn running(&self, child: ChildKey) -> Option<&str> {
        self.fronts.get(&child)?.program.as_deref()
    }
    #[cfg(any(test, feature = "testing"))]
    pub fn put(&mut self, child: ChildKey, program: &str) {
        self.fronts.insert(child, Front { program: Some(program.into()), stopping: false });
    }
    #[cfg(any(test, feature = "testing"))]
    pub fn is_stopping(&self, child: ChildKey) -> bool {
        self.fronts.get(&child).is_some_and(|front| front.stopping)
    }
}

/// Ends it. `Exited` follows.
pub fn stop(cx: &mut Cx<'_>, child: ChildKey) {
    if let Some(front) = cx.model[Terminals].fronts.change(&child) {
        front.stopping = true;
    }
}

// ---- for stdio children (pipes)

/// Confirms how far a stdio child's output is stored, freeing the holder's buffer before `offset`.
pub fn stdio_confirm(cx: &mut Cx<'_>, child: ChildKey, offset: u64) -> Result<(), Fault> {
    cx.tell_holder(Sole(()), &ToHolder::Confirm { key: child, offset }, Effect::Writes)
}
/// Sends bytes to a stdio child's stdin starting at `offset`, once the commit that recorded them is on the drive.
pub fn stdio_input(cx: &mut Cx<'_>, child: ChildKey, offset: u64, bytes: &[u8]) -> Result<(), Fault> {
    cx.tell_holder(Sole(()), &ToHolder::Input { key: child, piece: Piece { offset, bytes } }, Effect::Acts)
}
/// Closes a stdio child's stdin after `offset` bytes, once the commit is on the drive.
pub fn stdio_close_input(cx: &mut Cx<'_>, child: ChildKey, offset: u64) -> Result<(), Fault> {
    cx.tell_holder(Sole(()), &ToHolder::CloseInput { key: child, offset }, Effect::Acts)
}

fn next_ask(cx: &mut Cx<'_>) -> u64 {
    let next = cx.model[Terminals].ask_seq.get(&()).copied().unwrap_or(0) + 1;
    cx.model[Terminals].ask_seq.insert((), next);
    next
}

/// Consume the prompt in the same unit as the input. Neither timing nor an own-shell sample proves it is back.
pub fn submitted(cx: &mut Cx<'_>, child: ChildKey) {
    let terminals = &mut cx.model[Terminals];
    let offset = terminals.returns.get(&child).map_or_else(|| terminals.has(child), |it| it.record.told);
    terminals.front_seen.remove(&child);
    terminals.front_ask.remove(&child);
    terminals.submitted.insert(child, offset);
}

/// Asks the holder for this terminal's foreground group and termios state (`ToCore::FrontIs` follows).
pub fn ask_front(cx: &mut Cx<'_>, child: ChildKey) -> Option<u64> {
    if cx.model[Terminals].holder().is_none() || !cx.holder_has_room() {
        return None;
    }
    let ask = next_ask(cx);
    cx.model[Terminals].front_ask.insert(child, ask);
    cx.tell_holder(Sole(()), &ToHolder::Front { key: child, ask }, Effect::Looks).expect("it always fits");
    Some(ask)
}

/// Conditionally writes `text` to an idle shell via the holder (`ToCore::InputResult` follows).
/// Returns `None` if input is still draining or the holder cannot accept a frame right now.
pub fn type_if_idle(cx: &mut Cx<'_>, child: ChildKey, needs: Needs, text: &str) -> Option<u64> {
    stands(cx.model, child).filter(|it| it.is_read && cx.holder_has_room() && !cx.has_happened())?;
    if !cx.model[Terminals].is_live(child) {
        return None;
    }
    let ask = next_ask(cx);
    cx.tell_holder(Sole(()), &ToHolder::InputIfIdle { key: child, ask, needs, text: text.as_bytes() }, Effect::Acts).expect("a piece fits");
    cx.model[Terminals].has_key.insert((), ());
    Some(ask)
}

#[cfg(any(test, feature = "testing"))]
pub fn exited(cx: &mut Cx<'_>, child: ChildKey, exit: Exit) {
    cx.model[Terminals].fronts.remove(&child);
    cx.tell(News::Exited { child, exit: Some(exit) });
}
/// For tests of whoever types.
#[cfg(any(test, feature = "testing"))]
pub mod testing {
    use super::*;

    /// So many bytes were ever typed for it, by all that this core knows.
    pub fn end_of_input(model: &Model, child: ChildKey) -> Option<u64> {
        let of = &model[Terminals];
        Some(of.screen(child)?.typing.end() + of.typed.get(&child).map_or(0, |text| text.len() as u64))
    }
    /// Somebody who looks at it types. (How that comes over a link, `viewers` has its own tests for.)
    pub fn user_types(cx: &mut Cx<'_>, child: ChildKey, bytes: &str) {
        typing::counts(cx, child);
        let typing = &mut cx.model[Terminals].screen_mut(child).expect("somebody looks at it").typing;
        let run = "a user";
        if !typing.knows(run) {
            typing.comes(run.into());
        }
        let (offset, _) = typing.stands_for(run);
        assert_eq!(typing.typed(run, offset, bytes.as_bytes(), true), typing::Typed::Took(bytes.len()));
        let sent_off = typing::is_sent_off(bytes.as_bytes()).then(|| typing.end());
        cx.tell(News::Typed { child, by: Caller::UserHere {}, sent_off });
        typing::send(cx, child);
    }
}
#[cfg(test)]
/// Whoever adds a limit names the test that shows what happens when it is full, each package its own.
/// (`scripts/check-rust-domains.py` wants every one of them named.)
const _: fn(crate::limits::Which) -> fn() = |of| {
    use crate::limits::Which as W;
    match of {
        W::VIEWER_CREDIT => full::only_so_many_bytes_are_on_their_way,
        W::VIEWER_BEHIND_MAX => full::a_picture_takes_the_place_of_too_much_that_waits,
        W::OUTPUT_KEPT_MAX => full::whoever_comes_back_in_time_goes_on_where_it_was,
        W::PICTURE_AGAIN | W::PICTURE_AGAIN_MAX => full::a_picture_that_cant_be_made_is_tried_again,
        W::SCREEN_DUE | W::SCREEN_REST => full::a_terminal_that_prints_much_is_kept_from_time_to_time,
        W::SCREEN_BYTES_MAX => full::what_isnt_a_whole_picture_of_this_terminal_isnt_read,
        W::SCREENS_WAIT => full::at_an_orderly_end_what_is_missing_is_kept_in_two_seconds,
        W::OUTPUT_WAITS_MAX => full::of_what_a_slow_terminal_hasnt_read_the_oldest_goes_and_it_says_so,
        W::PICTURE_FOR_BROWSER_MAX | W::PICTURE_FOR_MACHINE_MAX | W::PICTURE_FOR_WINDOW_MAX => full::a_picture_has_its_limit,
        W::INPUT_WAITS_MAX => full::a_program_that_doesnt_read_gets_no_paste_with_a_hole_in_it,
        W::INPUT_AHEAD_MAX => full::the_holder_is_told_no_more_than_the_program_is_about_to_read,
        W::TYPISTS_MAX => full::of_too_many_typists_the_one_that_has_been_away_for_longest_is_forgotten,
    }
};
#[cfg(test)]
mod full {
    pub(super) use super::{
        checkpoint::tests::{a_terminal_that_prints_much_is_kept_from_time_to_time, at_an_orderly_end_what_is_missing_is_kept_in_two_seconds, what_isnt_a_whole_picture_of_this_terminal_isnt_read},
        child::tests::of_what_a_slow_terminal_hasnt_read_the_oldest_goes_and_it_says_so,
        picture::tests::a_picture_has_its_limit,
        typing::tests::{
            a_program_that_doesnt_read_gets_no_paste_with_a_hole_in_it, of_too_many_typists_the_one_that_has_been_away_for_longest_is_forgotten,
            the_holder_is_told_no_more_than_the_program_is_about_to_read,
        },
        viewers::tests::{
            a_picture_takes_the_place_of_too_much_that_waits, a_picture_that_cant_be_made_is_tried_again, only_so_many_bytes_are_on_their_way, whoever_comes_back_in_time_goes_on_where_it_was,
        },
    };
}
