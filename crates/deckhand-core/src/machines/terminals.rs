//! The hub's terminal streams. Only the viewer's last drawn place and numbered input survive a cut.
//! The edge keeps the stream handle with its frames, including while waiting for the window to draw them.

use std::{
    collections::{BTreeMap, VecDeque},
    fmt,
    sync::Arc,
    time::Duration,
};

use deckhand_holder_wire::{Moment, launch::Size};
use deckhand_protocol::{
    caller::Caller,
    command::agents::Tone,
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame, Grid, SnapshotFormat},
    id::{MachineId, TabId, told_by},
    limits::CHUNK_BYTES_MAX,
    message::{ClientMessage, CoreMessage, PictureFormat, TerminalAttach, TerminalAttached, TerminalDetach, TerminalGone, TerminalPlace, TerminalTo, Toast},
    number::Count,
    text::Line,
    view::MachineState,
};

use super::{ConnGen, InputChunk, InputStream, Machines, OutputStream, OutputTake, TERMINAL_CREDIT_MAX};
use crate::{
    engine::{Cx, LinkId, above, io::OnChannel},
    model::Model,
    terminal,
};

// The sender's machine picture budget, plus the offset, grid and format. Never decode a native picture.
const FRAME_MAX: u32 = (2 << 20) + 17;
const TERMINALS_MAX: usize = 256;
// DATA has byte credit. Bound uncredited marks and tiny pieces while a local link is full, too.
const WAITING_FRAMES_MAX: usize = 1024;

#[derive(Default, Clone, PartialEq)]
pub(super) struct RemoteTerminals {
    viewers: BTreeMap<TabId, Viewer>,
    serial: Count,
}

// A live link can be printed. What was typed, including while offline, must not be.
impl fmt::Debug for RemoteTerminals {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_set().entries(self.viewers.keys()).finish()
    }
}

#[derive(Default, Clone, PartialEq)]
struct Viewer {
    // Keep the old handle only to identify whom offline typing was meant for. It can't send.
    last: Option<TerminalStream>,
    input: Arc<InputStream>,
    sent: u64,
    drawn: Option<Count>,
    asking: Option<Count>,
    live: Option<Attachment>,
}

#[derive(Debug, Clone, PartialEq)]
struct Attachment {
    stream: TerminalStream,
    output: OutputStream,
    start: Count,
    unread: u32,
    picture: u64,
    since: Moment,
    pictures: u8,
}

/// A channel number alone can be reused. This handle names just one stream, even across a program change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalStream {
    tab: TabId,
    generation: ConnGen,
    serial: Count,
    channel: Channel,
}

#[derive(Debug, Clone, PartialEq)]
pub enum TerminalChange {
    Attached { stream: TerminalStream, grid: Grid, takes: bool, replay: Vec<TerminalInput>, dropped: Option<Refusal> },
    Gone { tab: TabId, why: Refusal },
}

#[derive(Clone, PartialEq)]
pub struct TerminalInput {
    stream: TerminalStream,
    chunk: InputChunk,
}

impl fmt::Debug for TerminalInput {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("TerminalInput").field("stream", &self.stream).field("offset", &self.chunk.offset).finish_non_exhaustive()
    }
}

/// Not interchangeable between streams, nor reusable. Check again when it actually leaves.
#[derive(Debug)]
pub struct TerminalCredit {
    stream: TerminalStream,
    bytes: u32,
}

impl TerminalCredit {
    pub fn frame(self, model: &Model) -> Option<Frame<'static>> {
        self.stream.is_current(model).then_some(Frame::Credit { channel: self.stream.channel, bytes: self.bytes })
    }
}

/// A cumulative receipt within one picture. A replacement picture retires every earlier receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalReceipt {
    stream: TerminalStream,
    picture: u64,
    end: Count,
}

/// `credit` is due immediately for bytes not sent to the viewer. Only the rest waits for `drawn`.
#[derive(Debug)]
pub enum TerminalOutput<'a> {
    Show { frame: Frame<'a>, through: TerminalReceipt, credit: Option<TerminalCredit> },
    Credit(TerminalCredit),
    Resync(TerminalAttach),
    Broken(Refusal),
    Ignored,
}

fn fits(grid: Grid) -> bool {
    Size { columns: grid.cols, rows: grid.rows, width: grid.width, height: grid.height }.fits()
}

fn bad_stream() -> Refusal {
    Refusal::new(ErrorCode::BadMessage, "The other machine sent an invalid terminal stream.")
}

fn replaced() -> Refusal {
    Refusal::new(ErrorCode::Stale, "The program in this terminal changed. Pending input was dropped.")
}

/// Called after the welcome. The peer sees its own tab id and chooses whether it can continue at `have`.
pub fn open_terminal(cx: &mut Cx<'_>, tab: TabId) -> Result<TerminalAttach, Refusal> {
    let machine = tab.machine.ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Choose a terminal on another machine."))?;
    let link = cx.model[Machines]
        .links
        .change(&machine)
        .filter(|link| link.current_gen().is_some() && matches!(link.state, MachineState::Online | MachineState::Stale))
        .ok_or_else(|| Refusal::new(ErrorCode::MachineOffline, "This machine isn't connected."))?;
    let terms = &mut link.terminals;
    if terms.viewers.len() >= TERMINALS_MAX && !terms.viewers.contains_key(&tab) {
        return Err(Refusal::new(ErrorCode::QueueFull, "Too many terminals on this machine are attached."));
    }
    terms.viewers.entry(tab).or_default();
    Ok(terms.ask(tab))
}

/// Closing while offline also forgets the subscription, so it can't come back on the next link.
pub fn close_terminal(cx: &mut Cx<'_>, tab: TabId) -> Option<TerminalDetach> {
    let link = cx.model[Machines].links.change(&tab.machine?)?;
    link.terminals.viewers.remove(&tab)?;
    link.current_gen().filter(|_| link.subscribed_views).map(|_| TerminalDetach { tab: TabId::here(tab.local) })
}

impl RemoteTerminals {
    fn next(&mut self) -> Count {
        self.serial = Count::new(self.serial.get() + 1).expect("one per local attach in this run");
        self.serial
    }

    fn ask(&mut self, tab: TabId) -> TerminalAttach {
        let attach = self.next();
        let viewer = self.viewers.get_mut(&tab).expect("a wanted terminal");
        viewer.live = None;
        viewer.asking = Some(attach);
        let have = viewer.drawn.map(|offset| TerminalPlace {
            offset,
            run: viewer.input.run().expect("a picture has a run").to_owned(),
            refused: Count::new(viewer.input.refused_seen()).expect("from the peer's Count"),
        });
        TerminalAttach { tab: TabId::here(tab.local), attach, formats: vec![PictureFormat::Vt], have }
    }

    pub(super) fn disconnect(&mut self) {
        for viewer in self.viewers.values_mut() {
            viewer.live = None;
            viewer.asking = None;
        }
    }

    pub(super) fn resume(&mut self, send: &mut Vec<ClientMessage>) {
        for tab in self.viewers.keys().copied().collect::<Vec<_>>() {
            send.push(ClientMessage::TerminalAttach(self.ask(tab)));
        }
    }

    fn meant(&self, machine: MachineId, mut tab: TabId, to: TerminalTo) -> Option<TabId> {
        told_by(machine, &mut tab).ok()?;
        let viewer = self.viewers.get(&tab)?;
        match to {
            TerminalTo::Attach(id) if viewer.asking == Some(id) => Some(tab),
            TerminalTo::Channel(channel) if viewer.live.as_ref()?.stream.channel == channel => Some(tab),
            _ => None,
        }
    }

    pub(super) fn gone(&mut self, machine: MachineId, gone: TerminalGone) -> Option<TerminalChange> {
        let tab = self.meant(machine, gone.tab, gone.to)?;
        self.viewers.remove(&tab);
        Some(TerminalChange::Gone { tab, why: Refusal::new(ErrorCode::Gone, "This terminal is no longer available on the other machine.") })
    }

    pub(super) fn attached(&mut self, machine: MachineId, generation: ConnGen, msg: TerminalAttached, now: Moment) -> Option<TerminalChange> {
        let TerminalAttached { tab, to, channel, run, output, input, refused, takes, grid } = msg;
        let tab = self.meant(machine, tab, to)?;
        let viewer = &self.viewers[&tab];
        let previous = &viewer.input;
        let same = previous.run() == Some(&run);
        let valid_counts = if same { (previous.acked_offset()..=viewer.sent).contains(&input.get()) && refused.get() >= previous.refused_seen() } else { input.get() == 0 && refused.get() == 0 };
        if !valid_counts
            || !fits(grid)
            || run.is_empty()
            || run.len() > 64
            || !run.bytes().all(|b| b.is_ascii_graphic())
            || self.viewers.values().any(|v| v.live.as_ref().is_some_and(|a| a.stream.channel == channel))
        {
            self.viewers.remove(&tab);
            return Some(TerminalChange::Gone { tab, why: bad_stream() });
        }
        let pending = previous.unacked_len() > 0;
        let lost = previous.next_offset() > input.get() && (!takes || refused.get() > previous.refused_seen());
        let stream = TerminalStream { tab, generation, channel, serial: self.next() };
        let viewer = self.viewers.get_mut(&tab).expect("it was meant");
        let (changed, chunks) = Arc::make_mut(&mut viewer.input).on_attached(generation, stream.serial.get(), &run, input.get(), refused.get(), takes);
        let dropped = if changed {
            viewer.drawn = None;
            pending.then(replaced)
        } else if lost {
            Some(Refusal::new(ErrorCode::NotNow, "The program didn't take all the input. The rest was dropped."))
        } else {
            None
        };
        let mut at = OutputStream::new(generation, stream.serial.get());
        if viewer.drawn == Some(output) {
            at.on_snapshot(generation, stream.serial.get(), output.get());
        }
        viewer.asking = None;
        viewer.last = Some(stream);
        viewer.sent = viewer.input.next_offset();
        viewer.live = Some(Attachment { stream, start: output, output: at, unread: 0, picture: 0, since: now, pictures: 0 });
        let replay = chunks.into_iter().map(|chunk| TerminalInput { stream, chunk }).collect();
        Some(TerminalChange::Attached { stream, grid, takes, replay, dropped })
    }

    pub(super) fn check(&self, generation: Option<ConnGen>) {
        assert!(self.viewers.len() <= TERMINALS_MAX);
        for (tab, viewer) in &self.viewers {
            assert!((viewer.input.acked_offset()..=viewer.input.next_offset()).contains(&viewer.sent));
            assert!(viewer.asking.is_none() || generation.is_some());
            if let Some(live) = &viewer.live {
                assert_eq!(Some(live.stream.generation), generation);
                assert_eq!(live.stream.tab, *tab);
                assert_eq!(viewer.last, Some(live.stream));
                assert!(viewer.asking.is_none());
                assert!(live.unread <= TERMINAL_CREDIT_MAX && u64::from(live.unread) <= live.output.have_offset());
            }
        }
    }
}

impl TerminalStream {
    pub fn channel(self) -> Channel {
        self.channel
    }
    pub fn tab(self) -> TabId {
        self.tab
    }
    pub fn generation(self) -> ConnGen {
        self.generation
    }

    /// Check again at delivery, not just when an effect was queued.
    pub fn is_current(self, model: &Model) -> bool {
        let Some(link) = self.tab.machine.and_then(|id| model[Machines].links.get(&id)) else { return false };
        link.is_current(self.generation) && link.terminals.viewers.get(&self.tab).and_then(|v| v.live.as_ref()).is_some_and(|live| live.stream == self)
    }

    /// The edge sends these on control, like typing, never behind output that waits for credit.
    pub fn resize(self, model: &Model, grid: Grid) -> Option<Frame<'static>> {
        (fits(grid) && self.is_current(model)).then_some(Frame::Resize { channel: self.channel, grid, offset: 0 })
    }

    pub fn focus(self, model: &Model, gained: bool) -> Option<Frame<'static>> {
        self.is_current(model).then_some(Frame::Focus { channel: self.channel, gained })
    }

    /// A frozen picture can still collect typing. Send it only after the peer confirms the same run.
    pub fn typed(self, cx: &mut Cx<'_>, by_user: bool, bytes: &[u8]) -> Result<Option<TerminalInput>, Refusal> {
        let link = self.tab.machine.and_then(|id| cx.model[Machines].links.change(&id)).ok_or_else(replaced)?;
        let viewer = link.terminals.viewers.get_mut(&self.tab).filter(|v| v.last == Some(self)).ok_or_else(replaced)?;
        if viewer.drawn.is_none() {
            return Err(Refusal::new(ErrorCode::NotNow, "Wait for the first terminal picture before typing."));
        }
        let input = &viewer.input;
        if bytes.len() > CHUNK_BYTES_MAX as usize || input.next_offset() + bytes.len() as u64 > Count::MAX.get() {
            return Err(Refusal::new(ErrorCode::TooLarge, "Too much terminal input."));
        }
        if input.next_offset() - input.acked_offset() + bytes.len() as u64 > u64::from(TERMINAL_CREDIT_MAX) {
            return Err(Refusal::new(ErrorCode::QueueFull, "The other machine hasn't taken the previous input yet."));
        }
        let chunk = Arc::make_mut(&mut viewer.input).push(by_user, bytes.to_vec())?;
        if viewer.live.is_none() {
            return Ok(None);
        }
        viewer.sent = viewer.input.next_offset();
        Ok(Some(TerminalInput { stream: self, chunk }))
    }

    /// One complete frame from this stream, never a buffer shared with another terminal. A malformed stream ends alone.
    pub fn receive<'a>(self, cx: &mut Cx<'_>, wire: &'a [u8]) -> TerminalOutput<'a> {
        if !self.is_current(cx.model) {
            return TerminalOutput::Ignored;
        }
        let now = cx.now().mono;
        let link = cx.model[Machines].links.change(&self.tab.machine.expect("remote tab")).expect("current");
        let terms = &mut link.terminals;
        let viewer = terms.viewers.get_mut(&self.tab).expect("current");
        let Ok(Some((frame, len))) = Frame::split(wire, FRAME_MAX) else {
            viewer.live = None;
            return TerminalOutput::Broken(bad_stream());
        };
        if len == wire.len() {
            let live = viewer.live.as_mut().expect("current");
            match frame {
                Frame::Unknown { .. } => return TerminalOutput::Ignored,
                Frame::Credit { channel, bytes } if channel == self.channel && bytes > 0 && u64::from(bytes) <= viewer.sent - viewer.input.acked_offset() => {
                    Arc::make_mut(&mut viewer.input).on_ack(self.generation, self.serial.get(), u64::from(bytes));
                    return TerminalOutput::Ignored;
                }
                Frame::Snapshot { channel, offset, grid, format: SnapshotFormat::Vt, .. } if channel == self.channel && fits(grid) && Count::new(offset).is_some() => {
                    if now.since(live.since) >= Duration::from_secs(1) {
                        (live.since, live.pictures) = (now, 0);
                    }
                    if live.pictures < 4 {
                        live.pictures += 1;
                        live.picture += 1;
                        live.output.on_snapshot(self.generation, self.serial.get(), offset);
                        let credit = std::mem::take(&mut live.unread);
                        return live.show(frame, credit);
                    }
                }
                Frame::Data { channel, offset, bytes }
                    if channel == self.channel && !bytes.is_empty() && bytes.len() <= (TERMINAL_CREDIT_MAX - live.unread) as usize && offset <= Count::MAX.get() - bytes.len() as u64 =>
                {
                    if !live.output.has_picture() {
                        return TerminalOutput::Resync(terms.ask(self.tab));
                    }
                    let start = live.output.have_offset();
                    let take = live.output.on_data(self.generation, self.serial.get(), offset, bytes);
                    let received = live.output.take_credit(self.generation, self.serial.get());
                    return match take {
                        OutputTake::Bytes(fresh) => {
                            let credit = received - fresh.len() as u32;
                            live.unread += fresh.len() as u32;
                            live.show(Frame::Data { channel, offset: start, bytes: &bytes[credit as usize..] }, credit)
                        }
                        OutputTake::Duplicate => TerminalOutput::Credit(TerminalCredit { stream: self, bytes: received }),
                        OutputTake::Gap { .. } => TerminalOutput::Resync(terms.ask(self.tab)),
                        OutputTake::StaleAttachment => TerminalOutput::Ignored,
                    };
                }
                Frame::Resize { channel, offset, .. } | Frame::Scroll { channel, offset } if channel == self.channel => {
                    if !live.output.has_picture() || offset != live.output.have_offset() {
                        return TerminalOutput::Resync(terms.ask(self.tab));
                    }
                    if !matches!(frame, Frame::Resize { grid, .. } if !fits(grid)) {
                        return live.show(frame, 0);
                    }
                }
                _ => (),
            }
        }
        viewer.live = None;
        TerminalOutput::Broken(bad_stream())
    }
}

impl Attachment {
    fn show<'a>(&self, frame: Frame<'a>, credit: u32) -> TerminalOutput<'a> {
        let end = Count::new(self.output.have_offset()).expect("checked before accepting output");
        let through = TerminalReceipt { stream: self.stream, picture: self.picture, end };
        let credit = (credit > 0).then_some(TerminalCredit { stream: self.stream, bytes: credit });
        TerminalOutput::Show { frame, through, credit }
    }
}

impl TerminalReceipt {
    /// The viewer has read through this frame. Only bytes since the previous receipt are newly available.
    pub fn drawn(self, cx: &mut Cx<'_>) -> Option<TerminalCredit> {
        let stream = self.stream;
        if !stream.is_current(cx.model) {
            return None;
        }
        let link = cx.model[Machines].links.change(&stream.tab.machine.expect("remote tab")).expect("current");
        let viewer = link.terminals.viewers.get_mut(&stream.tab).expect("current");
        let live = viewer.live.as_mut().expect("current");
        let from = live.output.have_offset() - u64::from(live.unread);
        if self.picture != live.picture || self.end.get() < from {
            return None;
        }
        let credit = (self.end.get() - from) as u32;
        live.unread -= credit;
        viewer.drawn = Some(self.end);
        (credit > 0).then_some(TerminalCredit { stream, bytes: credit })
    }

    /// A delivery failed without a replacement picture. Retire the entire window and ask again at
    /// the last confirmed place. A late failure of an already superseded picture has no effect.
    pub fn discarded(self, cx: &mut Cx<'_>) -> Option<TerminalAttach> {
        if !self.stream.is_current(cx.model) {
            return None;
        }
        let tab = self.stream.tab;
        let terms = &mut cx.model[Machines].links.change(&tab.machine?)?.terminals;
        let live = terms.viewers.get(&tab)?.live.as_ref()?;
        (live.picture == self.picture).then(|| terms.ask(tab))
    }
}

impl TerminalInput {
    pub fn frame(&self, model: &Model) -> Option<Frame<'_>> {
        let channel = self.stream.is_current(model).then_some(self.stream.channel)?;
        let InputChunk { offset, by_user, bytes } = &self.chunk;
        Some(if *by_user { Frame::Data { channel, offset: *offset, bytes } } else { Frame::Report { channel, offset: *offset, bytes } })
    }
}

// One machine attachment per tab. Each local link has its own channel, output window and input numbering.
pub(super) const FOR_ENGINE: above::Terminals = above::Terminals { attach, detach, said_on, flows, ..terminal::FOR_ENGINE };

#[derive(Clone, Default, PartialEq)]
pub(super) struct Screens {
    clients: BTreeMap<LinkId, Screen>,
    through: Option<TerminalReceipt>,
    stream: Option<TerminalStream>,
    run: String,
    // Input goes out in one sequence. Keep the original owner even when that client has since left.
    owners: VecDeque<(Channel, u64)>,
    taken: u64,
}

#[derive(Clone, PartialEq)]
struct Screen {
    owner: Channel,
    to: TerminalTo,
    run: String,
    input: Count,
    refused: Count,
    pending: u32,
    credit: u32,
    unread: u32,
    retired: u32,
    waiting: u32,
    picture_waits: bool,
    queue: VecDeque<Arc<[u8]>>,
}

fn attach(cx: &mut Cx<'_>, link: LinkId, it: TerminalAttach) {
    let tab = it.tab;
    let Some(machine) = tab.machine else { return terminal::attach(cx, link, it) };
    leave(cx, link, tab, true);
    let to = TerminalTo::Attach(it.attach);
    let refusal = if !matches!(cx.caller, Caller::UserHere {} | Caller::UserInBrowser { .. }) {
        Refusal::new(ErrorCode::NotAccepting, "A machine cannot attach through another machine.")
    } else if !it.formats.contains(&PictureFormat::Vt) {
        Refusal::new(ErrorCode::Unsupported, "Remote terminals require text pictures.")
    } else if let Err(why) = subscribe(cx, machine, tab) {
        why
    } else {
        let owner = cx.new_channel();
        let screen = Screen {
            owner,
            to,
            run: String::new(),
            input: Count::default(),
            refused: Count::default(),
            pending: 0,
            credit: 0,
            unread: 0,
            retired: 0,
            waiting: 0,
            picture_waits: false,
            queue: VecDeque::new(),
        };
        let state = &mut cx.model[Machines];
        if state.screens.get(&tab).is_none() {
            state.screens.insert(tab, Screens::default());
        }
        state.screens.change(&tab).unwrap().clients.insert(link, screen);
        return;
    };
    cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to, refusal }));
}

fn subscribe(cx: &mut Cx<'_>, machine: MachineId, tab: TabId) -> Result<(), Refusal> {
    let Some(generation) = super::current_gen(cx.model, machine) else { return Err(Refusal::new(ErrorCode::MachineOffline, "This machine isn't connected.")) };
    if let Some(viewer) = cx.model[Machines].links.change(&machine).and_then(|l| l.terminals.viewers.get_mut(&tab)) {
        // Reopening without a picture starts a new run there. Let preceding typing finish first.
        if viewer.input.unacked_len() != 0 || viewer.asking.is_some() && viewer.drawn.is_none() {
            return Ok(());
        }
        // A new viewer has no picture. Never borrow a resume place supplied by another client.
        viewer.drawn = None;
    }
    let ask = open_terminal(cx, tab)?;
    super::queue_send(cx, machine, generation, vec![ClientMessage::TerminalAttach(ask)]);
    Ok(())
}

fn detach(cx: &mut Cx<'_>, link: LinkId, it: TerminalDetach) {
    if it.tab.machine.is_none() {
        return terminal::detach(cx, link, it);
    }
    leave(cx, link, it.tab, true);
}

pub(super) fn went(cx: &mut Cx<'_>, link: LinkId) {
    let tabs: Vec<_> = cx.model[Machines].screens.iter().filter_map(|(tab, s)| s.clients.contains_key(&link).then_some(*tab)).collect();
    for tab in tabs {
        leave(cx, link, tab, false);
    }
}

fn leave(cx: &mut Cx<'_>, link: LinkId, tab: TabId, answer: bool) {
    let Some(old) = cx.model[Machines].screens.change(&tab).and_then(|s| s.clients.remove(&link)) else { return };
    if answer && matches!(old.to, TerminalTo::Attach(_)) {
        let refusal = Refusal::new(ErrorCode::Cancelled, "This terminal isn't requested any more.");
        cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to: old.to, refusal }));
    }
    if cx.model[Machines].screens.get(&tab).unwrap().clients.is_empty() {
        cx.model[Machines].screens.remove(&tab);
        end(cx, tab);
    } else {
        acknowledge(cx, tab);
    }
}

fn end(cx: &mut Cx<'_>, tab: TabId) {
    let machine = tab.machine.unwrap();
    if let Some(it) = close_terminal(cx, tab)
        && let Some(generation) = super::current_gen(cx.model, machine)
    {
        super::queue_send(cx, machine, generation, vec![ClientMessage::TerminalDetach(it)]);
    }
}

pub(super) fn removed(cx: &mut Cx<'_>, machine: MachineId) {
    let tabs: Vec<_> = cx.model[Machines].screens.iter().filter_map(|(tab, _)| (tab.machine == Some(machine)).then_some(*tab)).collect();
    for tab in tabs {
        gone(cx, tab, Refusal::new(ErrorCode::Gone, "This machine is no longer available."));
    }
}

fn gone(cx: &mut Cx<'_>, tab: TabId, refusal: Refusal) {
    if let Some(screens) = cx.model[Machines].screens.remove(&tab) {
        for (link, screen) in screens.clients {
            cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to: screen.to, refusal: refusal.clone() }));
        }
    }
}

pub(super) fn changed(cx: &mut Cx<'_>, change: &TerminalChange) {
    let TerminalChange::Attached { stream, grid, takes, replay, dropped } = change else {
        if let TerminalChange::Gone { tab, why } = change {
            gone(cx, *tab, why.clone());
        }
        return;
    };
    let tab = stream.tab;
    let Some(mut screens) = cx.model[Machines].screens.remove(&tab) else { return };
    let viewer = &cx.model[Machines].links.get(&tab.machine.unwrap()).unwrap().terminals.viewers[&tab];
    let output = viewer.live.as_ref().unwrap().start;
    let run = viewer.input.run().unwrap();
    let new = screens.run != run;
    let continuing = !new && viewer.drawn.is_some();
    if new {
        screens.run = run.to_owned();
        screens.taken = 0;
    } else {
        screens.accept(viewer.input.acked_offset());
    }
    screens.through = None;
    screens.stream = Some(*stream);
    if new || dropped.is_some() {
        screens.owners.clear();
    }
    for (&link, screen) in &mut screens.clients {
        if continuing && matches!(screen.to, TerminalTo::Attach(_)) {
            continue;
        }
        if new || screen.run.is_empty() {
            screen.run = cx.random_secret().reveal()[..16].to_string();
            screen.input = Count::default();
            screen.refused = Count::default();
        } else if dropped.is_some() && screen.pending != 0 {
            screen.refused = screen.refused.plus(1);
        }
        if new || dropped.is_some() {
            if let Some(why) = dropped
                && screen.pending != 0
            {
                warn(cx, link, why);
            }
            screen.pending = 0;
        }
        screen.unread = 0;
        screen.retired = 0;
        screen.waiting = 0;
        screen.picture_waits = false;
        screen.queue.clear();
        screen.credit = 0;
        let channel = cx.new_channel();
        let to = std::mem::replace(&mut screen.to, TerminalTo::Channel(channel));
        cx.send(link, CoreMessage::TerminalAttached(TerminalAttached { tab, to, channel, run: screen.run.clone(), input: screen.input, refused: screen.refused, output, grid: *grid, takes: *takes }));
    }
    cx.model[Machines].screens.insert(tab, screens);
    refresh_if_ready(cx, tab);
    for key in replay {
        if let Some(frame) = key.frame(cx.model) {
            queue(cx, *stream, frame);
        }
    }
}

fn refresh_if_ready(cx: &mut Cx<'_>, tab: TabId) {
    let Some(screens) = cx.model[Machines].screens.get(&tab) else { return };
    if screens.owners.is_empty() && screens.clients.values().any(|s| matches!(s.to, TerminalTo::Attach(_))) {
        let _ = subscribe(cx, tab.machine.unwrap(), tab);
    }
}

fn warn(cx: &mut Cx<'_>, link: LinkId, why: &Refusal) {
    cx.send(link, CoreMessage::Toast(Toast { text: Line::cleaned(why.message()), tone: Tone::Warning }));
}

fn queue(cx: &mut Cx<'_>, stream: TerminalStream, frame: Frame<'_>) {
    let machine = stream.tab.machine.unwrap();
    let mut wire = Vec::new();
    frame.write(&mut wire);
    let pending = &mut cx.model[Machines].pending_effects;
    if pending.get(&machine).is_none() {
        pending.insert(machine, Default::default());
    }
    pending.change(&machine).unwrap().frames.push((stream, wire));
}

fn credit(cx: &mut Cx<'_>, it: TerminalCredit) {
    let stream = it.stream;
    if let Some(frame) = it.frame(cx.model) {
        queue(cx, stream, frame);
    }
}

/// A complete frame on one authenticated attachment. Empty or malformed input ends only that attachment.
pub fn on_terminal_frame(cx: &mut Cx<'_>, stream: TerminalStream, wire: &[u8]) {
    let tab = stream.tab;
    if !stream.is_current(cx.model) {
        return;
    }
    match stream.receive(cx, wire) {
        TerminalOutput::Broken(why) => {
            gone(cx, tab, why);
            end(cx, tab);
        }
        TerminalOutput::Resync(ask) => super::queue_send(cx, tab.machine.unwrap(), stream.generation, vec![ClientMessage::TerminalAttach(ask)]),
        TerminalOutput::Credit(it) => credit(cx, it),
        TerminalOutput::Ignored => {
            let taken = cx.model[Machines].links.get(&tab.machine.unwrap()).unwrap().terminals.viewers[&tab].input.acked_offset();
            if let Some(screens) = cx.model[Machines].screens.change(&tab)
                && taken > screens.taken
            {
                screens.accept(taken);
                flush(cx, tab);
                refresh_if_ready(cx, tab);
            }
        }
        TerminalOutput::Show { frame, through, credit: due } => {
            if let Some(it) = due {
                credit(cx, it);
            }
            let Some(screens) = cx.model[Machines].screens.change(&tab) else { return };
            screens.through = Some(through);
            let mut bytes = Vec::new();
            frame.write(&mut bytes);
            let bytes: Arc<[u8]> = bytes.into();
            let mut full = Vec::new();
            for (&link, screen) in &mut screens.clients {
                if matches!(screen.to, TerminalTo::Attach(_)) {
                    continue;
                }
                if matches!(frame, Frame::Snapshot { .. }) {
                    // Delayed returns for a superseded picture must still be consumed, but never credited twice.
                    screen.picture_waits = true;
                    screen.retired += screen.unread;
                    screen.unread = 0;
                    screen.waiting = 0;
                    screen.queue.clear();
                }
                if screen.queue.len() >= WAITING_FRAMES_MAX {
                    full.push(link);
                    continue;
                }
                if let Frame::Data { bytes, .. } = frame {
                    screen.waiting += bytes.len() as u32;
                }
                screen.queue.push_back(bytes.clone());
            }
            for link in full {
                let to = cx.model[Machines].screens.get(&tab).unwrap().clients[&link].to.clone();
                let refusal = Refusal::new(ErrorCode::QueueFull, "The terminal viewer is too far behind. Reopen it to redraw.");
                cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to, refusal }));
                leave(cx, link, tab, false);
            }
            flush(cx, tab);
            acknowledge(cx, tab);
        }
    }
}

impl Screens {
    pub(super) fn check(&self, model: &Model, tab: TabId) {
        let viewer = &model[Machines].links.get(&tab.machine.unwrap()).unwrap().terminals.viewers[&tab];
        assert!(!self.clients.is_empty());
        assert_eq!(self.taken, viewer.input.acked_offset());
        assert_eq!(self.owners.back().map_or(self.taken, |(_, end)| *end), viewer.input.next_offset());
        assert_eq!(self.owners.len(), viewer.input.unacked_len());
        for screen in self.clients.values() {
            assert!(screen.unread + screen.retired <= TERMINAL_CREDIT_MAX);
            assert!(screen.waiting + screen.unread <= TERMINAL_CREDIT_MAX);
            assert!(screen.queue.len() <= WAITING_FRAMES_MAX);
            assert!(screen.pending <= TERMINAL_CREDIT_MAX);
            assert!(matches!(screen.to, TerminalTo::Attach(_)) || self.stream == viewer.last);
        }
    }

    fn accept(&mut self, taken: u64) {
        while self.taken < taken {
            let &(owner, end) = self.owners.front().expect("every outstanding input byte has an owner");
            let n = (end.min(taken) - self.taken) as u32;
            if let Some(screen) = self.clients.values_mut().find(|it| it.owner == owner) {
                screen.pending -= n;
                screen.input = screen.input.plus(u64::from(n));
                screen.credit += n;
            }
            self.taken += u64::from(n);
            if self.taken == end {
                self.owners.pop_front();
            }
        }
    }
}

fn acknowledge(cx: &mut Cx<'_>, tab: TabId) {
    let Some(screens) = cx.model[Machines].screens.get(&tab) else { return };
    let Some(mut through) = screens.through else { return };
    if screens.clients.values().any(|s| s.picture_waits) {
        return;
    }
    // A returned byte covers all copies of it, never the sum of viewers' windows.
    let owed = screens.clients.values().map(|s| s.unread + s.waiting).max().unwrap_or_default();
    through.end = Count::new(through.end.get() - u64::from(owed)).unwrap();
    if let Some(it) = through.drawn(cx) {
        credit(cx, it);
    }
}

fn flows(cx: &mut Cx<'_>, link: LinkId) {
    terminal::flows(cx, link);
    let tabs: Vec<_> = cx.model[Machines].screens.iter().filter_map(|(tab, s)| s.clients.contains_key(&link).then_some(*tab)).collect();
    for tab in tabs {
        flush(cx, tab);
        acknowledge(cx, tab);
    }
}

fn flush(cx: &mut Cx<'_>, tab: TabId) {
    let Some(mut screens) = cx.model[Machines].screens.remove(&tab) else { return };
    for (&link, screen) in &mut screens.clients {
        let TerminalTo::Channel(channel) = screen.to else { continue };
        if screen.credit > 0 && cx.flows(link) {
            terminal::relay(cx, link, channel, Frame::Credit { channel, bytes: std::mem::take(&mut screen.credit) });
        }
        while let Some(bytes) = screen.queue.front().filter(|_| cx.flows(link)) {
            let (frame, _) = Frame::split(bytes, FRAME_MAX).unwrap().unwrap();
            if let Frame::Data { bytes, .. } = frame {
                let len = bytes.len() as u32;
                if screen.unread + screen.retired + len > TERMINAL_CREDIT_MAX {
                    break;
                }
                screen.waiting -= len;
                screen.unread += len;
            }
            if matches!(frame, Frame::Snapshot { .. }) {
                screen.picture_waits = false;
            }
            terminal::relay(cx, link, channel, frame);
            screen.queue.pop_front();
        }
    }
    cx.model[Machines].screens.insert(tab, screens);
}

fn said_on(cx: &mut Cx<'_>, link: LinkId, channel: Channel, said: OnChannel) {
    let found = cx.model[Machines].screens.iter().find_map(|(tab, s)| (s.clients.get(&link)?.to == TerminalTo::Channel(channel)).then_some((*tab, s.stream?)));
    let Some((tab, stream)) = found else { return terminal::said_on(cx, link, channel, said) };
    match said {
        OnChannel::Took(bytes) => {
            let screen = cx.model[Machines].screens.change(&tab).unwrap().clients.get_mut(&link).unwrap();
            let old = screen.retired.min(bytes);
            screen.retired -= old;
            screen.unread = screen.unread.saturating_sub(bytes - old);
            acknowledge(cx, tab);
            flush(cx, tab);
        }
        OnChannel::Fits(grid) => {
            if let Some(frame) = stream.resize(cx.model, grid) {
                queue(cx, stream, frame);
            }
        }
        OnChannel::Focus(gained) => {
            if let Some(frame) = stream.focus(cx.model, gained) {
                queue(cx, stream, frame);
            }
        }
        OnChannel::Typed { by_user, offset, bytes } => {
            let screen = &cx.model[Machines].screens.get(&tab).unwrap().clients[&link];
            let expected = screen.input.get() + u64::from(screen.pending);
            let Some(skip) = expected.checked_sub(offset) else { return warn(cx, link, &Refusal::new(ErrorCode::BadMessage, "Missing earlier input for this terminal.")) };
            if skip >= bytes.len() as u64 {
                return;
            }
            let bytes = &bytes[skip as usize..];
            let key = match stream.typed(cx, by_user, bytes) {
                Ok(key) => key,
                Err(why) => return warn(cx, link, &why),
            };
            let screens = cx.model[Machines].screens.change(&tab).unwrap();
            let screen = screens.clients.get_mut(&link).unwrap();
            screen.pending += bytes.len() as u32;
            let start = screens.owners.back().map_or(screens.taken, |(_, end)| *end);
            screens.owners.push_back((screen.owner, start + bytes.len() as u64));
            if let Some(frame) = key.as_ref().and_then(|key| key.frame(cx.model)) {
                queue(cx, stream, frame);
            }
        }
    }
}
