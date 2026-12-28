//! The hub resumes from retained contiguous output. Each viewer draws independently of the machine link.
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
    // The hub can replay these bytes to its own viewers even when they have not drawn them yet.
    retained: Option<Count>,
    redraw: bool,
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

/// Called after the welcome or when a single stream breaks. Keep the subscription and typing;
/// a hub can continue from its retained head even if its viewers are at different places.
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
        // The same run, but no usable picture: MAX is outside the peer's tail (the page's NOWHERE).
        let have = viewer.input.run().map(|run| TerminalPlace {
            offset: if viewer.redraw { Count::MAX } else { viewer.retained.or(viewer.drawn).unwrap_or(Count::MAX) },
            run: run.to_owned(),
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
            viewer.retained = None;
            viewer.redraw = false;
            pending.then(replaced)
        } else if lost {
            Some(Refusal::new(ErrorCode::NotNow, "The program didn't take all the input. The rest was dropped."))
        } else {
            None
        };
        let mut at = OutputStream::new(generation, stream.serial.get());
        if !viewer.redraw && viewer.retained.or(viewer.drawn) == Some(output) {
            at.on_snapshot(generation, stream.serial.get(), output.get());
        } else if viewer.retained.is_some() {
            viewer.redraw = true;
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
        if viewer.drawn.is_none() && viewer.retained.is_none() {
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
    history: History,
    through: Option<TerminalReceipt>,
    stream: Option<TerminalStream>,
    run: String,
    grid: Option<Grid>,
    takes: bool,
    decides: Option<LinkId>,
    // Input goes out in one sequence. Keep the original owner even when that client has since left.
    owners: VecDeque<(Channel, u64)>,
    taken: u64,
}

// One VT picture (FRAME_MAX) plus at most one DATA window and a bounded number of marks/pieces.
// A mark advances next but not offset, so consecutive resizes at one byte are replayed in order.
#[derive(Clone, Default, PartialEq)]
struct History {
    snapshot: Option<Arc<[u8]>>,
    tail: VecDeque<(Arc<[u8]>, u32)>,
    base: u64,
    bytes: u32,
    head: Count,
}

#[derive(Clone, Copy, PartialEq)]
struct Cursor {
    next: u64,
    offset: Count,
}

#[derive(Clone, PartialEq)]
struct Screen {
    owner: Channel,
    to: TerminalTo,
    run: String,
    input: Count,
    refused: Count,
    refusing: bool,
    pending: u32,
    credit: u32,
    sent: Option<Cursor>,
    unread: u32,
    // Late returns for superseded output consume local room but can never credit a new picture.
    retired: u32,
    lagging: bool,
    fits: Option<Grid>,
    focused: bool,
}

impl History {
    fn push(&mut self, frame: Frame<'_>, head: Count) {
        let mut wire = Vec::new();
        frame.write(&mut wire);
        self.head = head;
        if matches!(frame, Frame::Snapshot { .. }) {
            self.snapshot = Some(wire.into());
            self.tail.clear();
            self.base = 0;
            self.bytes = 0;
            return;
        }
        let len = if let Frame::Data { bytes, .. } = frame { bytes.len() as u32 } else { 0 };
        self.bytes += len;
        self.tail.push_back((wire.into(), len));
        while self.bytes > TERMINAL_CREDIT_MAX || self.tail.len() > WAITING_FRAMES_MAX {
            self.snapshot = None;
            self.bytes -= self.tail.pop_front().unwrap().1;
            self.base += 1;
        }
    }

    fn first(&self) -> Count {
        Count::new(self.head.get() - u64::from(self.bytes)).unwrap()
    }
}

impl Screen {
    fn new(cx: &mut Cx<'_>, to: TerminalTo) -> Self {
        Self {
            owner: cx.new_channel(),
            to,
            run: String::new(),
            input: Count::default(),
            refused: Count::default(),
            refusing: false,
            pending: 0,
            credit: 0,
            sent: None,
            unread: 0,
            retired: 0,
            lagging: false,
            fits: None,
            focused: false,
        }
    }

    fn retire(&mut self, lagging: bool) {
        self.retired += std::mem::take(&mut self.unread);
        self.sent = None;
        self.lagging = lagging;
    }

    fn drawn(&self) -> Option<u64> {
        if self.lagging {
            return None;
        }
        Some(self.sent.map_or(0, |place| place.offset.get() - u64::from(self.unread)))
    }

    fn tell(&mut self, cx: &mut Cx<'_>, link: LinkId, tab: TabId, grid: Grid, takes: bool, start: Count) {
        let channel = cx.new_channel();
        let to = std::mem::replace(&mut self.to, TerminalTo::Channel(channel));
        let output = self.sent.map_or(start, |place| place.offset);
        self.credit = 0;
        self.unread = 0;
        self.retired = 0;
        if self.refusing && self.pending == 0 {
            self.refused = self.refused.plus(1);
            self.refusing = false;
        }
        cx.send(link, CoreMessage::TerminalAttached(TerminalAttached { tab, to, channel, run: self.run.clone(), input: self.input, refused: self.refused, output, grid, takes }));
    }

    fn send(&mut self, cx: &mut Cx<'_>, link: LinkId, history: &History) {
        let TerminalTo::Channel(channel) = self.to else { return };
        if self.credit > 0 && !self.refusing && cx.flows(link) {
            terminal::relay(cx, link, channel, Frame::Credit { channel, bytes: std::mem::take(&mut self.credit) });
        }
        if self.sent.is_none()
            && (!self.lagging || self.retired == 0)
            && cx.flows(link)
            && let Some(picture) = &history.snapshot
        {
            terminal::relay(cx, link, channel, Frame::split(picture, FRAME_MAX).unwrap().unwrap().0);
            self.sent = Some(Cursor { next: history.base, offset: history.first() });
            self.lagging = false;
        }
        let Some(place) = self.sent.as_mut() else { return };
        while let Some((wire, len)) = history.tail.get((place.next - history.base) as usize) {
            if self.unread + self.retired + len > TERMINAL_CREDIT_MAX || !cx.flows(link) {
                break;
            }
            let (frame, _) = Frame::split(wire, FRAME_MAX).unwrap().unwrap();
            terminal::relay(cx, link, channel, frame);
            place.next += 1;
            place.offset = place.offset.plus(u64::from(*len));
            self.unread += len;
        }
    }
}

fn attach(cx: &mut Cx<'_>, link: LinkId, it: TerminalAttach) {
    let tab = it.tab;
    let Some(machine) = tab.machine else { return terminal::attach(cx, link, it) };
    let to = TerminalTo::Attach(it.attach);
    let state = &cx.model[Machines];
    let denial = if !matches!(cx.caller, Caller::UserHere {} | Caller::UserInBrowser { .. }) {
        Some(Refusal::new(ErrorCode::NotAccepting, "A machine cannot attach through another machine."))
    } else if !it.formats.contains(&PictureFormat::Vt) {
        Some(Refusal::new(ErrorCode::Unsupported, "Remote terminals require text pictures."))
    } else if !state.links.get(&machine).is_some_and(|l| l.current_gen().is_some() && matches!(l.state, MachineState::Online | MachineState::Stale)) {
        Some(Refusal::new(ErrorCode::MachineOffline, "This machine isn't connected."))
    } else if state.screens.get(&tab).is_none() && state.screens.len() >= TERMINALS_MAX {
        Some(Refusal::new(ErrorCode::QueueFull, "Too many remote terminals are attached."))
    } else {
        None
    };
    if let Some(refusal) = denial {
        leave(cx, link, tab, true);
        cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to, refusal }));
        return;
    }
    let mut screens = if let Some(screens) = cx.model[Machines].screens.remove(&tab) {
        screens
    } else {
        let ask = match open_terminal(cx, tab) {
            Ok(ask) => ask,
            Err(refusal) => return cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to, refusal })),
        };
        super::queue_send(cx, machine, super::current_gen(cx.model, machine).unwrap(), vec![ClientMessage::TerminalAttach(ask)]);
        Screens::default()
    };
    let mut screen = match screens.clients.remove(&link) {
        Some(mut old) if it.have.as_ref().is_some_and(|have| have.run == old.run && !old.run.is_empty()) => {
            old.to = to;
            old.sent = None;
            old.lagging = false;
            old
        }
        old => {
            if let Some(old) = old {
                if matches!(old.to, TerminalTo::Attach(_)) {
                    let refusal = Refusal::new(ErrorCode::Cancelled, "This terminal isn't requested any more.");
                    cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, to: old.to, refusal }));
                }
                screens.lost_focus(cx, link, old.focused);
            }
            Screen::new(cx, to)
        }
    };
    if let Some(grid) = screens.grid {
        if screen.run.is_empty() {
            screen.run = cx.random_secret().reveal()[..16].to_string();
        }
        screen.tell(cx, link, tab, grid, screens.takes, screens.history.first());
    }
    screens.clients.insert(link, screen);
    cx.model[Machines].screens.insert(tab, screens);
    flush(cx, tab);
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
        let mut screens = cx.model[Machines].screens.remove(&tab).unwrap();
        screens.lost_focus(cx, link, old.focused);
        cx.model[Machines].screens.insert(tab, screens);
        flush(cx, tab);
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
    if let Some(link) = cx.model[Machines].links.change(&machine) {
        link.terminals.viewers.clear();
    }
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
    let (stream, grid, takes, replay, dropped) = match change {
        TerminalChange::Gone { tab, why } => return gone(cx, *tab, why.clone()),
        TerminalChange::Attached { stream, grid, takes, replay, dropped } => (*stream, *grid, *takes, replay, dropped),
    };
    let tab = stream.tab;
    let Some(mut screens) = cx.model[Machines].screens.remove(&tab) else { return };
    let viewer = &cx.model[Machines].links.get(&tab.machine.unwrap()).unwrap().terminals.viewers[&tab];
    let start = viewer.live.as_ref().unwrap().start;
    let run = viewer.input.run().unwrap();
    let new = screens.run != run;
    let rebind = screens.stream.is_none_or(|old| old.generation != stream.generation) || screens.takes != takes;
    if new {
        screens.run = run.to_owned();
        screens.taken = 0;
        screens.history = History::default();
    } else {
        screens.accept(viewer.input.acked_offset());
    }
    screens.through = None;
    screens.stream = Some(stream);
    screens.grid = Some(grid);
    screens.takes = takes;
    if new || dropped.is_some() {
        screens.owners.clear();
    }
    for (&link, screen) in &mut screens.clients {
        if new {
            screen.run = cx.random_secret().reveal()[..16].to_string();
            screen.input = Count::default();
            screen.refused = Count::default();
            screen.refusing = false;
            screen.sent = None;
            screen.lagging = false;
        }
        if let Some(why) = dropped
            && screen.pending != 0
        {
            warn(cx, link, why);
            screen.pending = 0;
            screen.refusing = !new;
        }
        // A cache refresh on this machine connection is invisible to existing clients.
        if new || rebind || screen.refusing && screen.pending == 0 {
            screen.tell(cx, link, tab, grid, takes, start);
        }
    }
    screens.restore_keyboard(cx, stream);
    cx.model[Machines].screens.insert(tab, screens);
    for key in replay {
        if let Some(frame) = key.frame(cx.model) {
            queue(cx, stream, frame);
        }
    }
    flush(cx, tab);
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
            }
        }
        TerminalOutput::Show { frame, through, credit: due } => {
            if let Some(it) = due {
                credit(cx, it);
            }
            let state = &mut cx.model[Machines];
            let Some(screens) = state.screens.change(&tab) else { return };
            let viewer = state.links.change(&tab.machine.unwrap()).unwrap().terminals.viewers.get_mut(&tab).unwrap();
            viewer.retained = Some(through.end);
            viewer.redraw = false;
            screens.through = Some(through);
            screens.history.push(frame, through.end);
            if let Frame::Snapshot { grid, .. } | Frame::Resize { grid, .. } = frame {
                screens.grid = Some(grid);
            }
            for screen in screens.clients.values_mut() {
                if matches!(frame, Frame::Snapshot { .. }) {
                    screen.retire(screen.lagging);
                } else if screen.sent.is_some_and(|place| place.next < screens.history.base) {
                    screen.retire(true);
                }
            }
            flush(cx, tab);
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
        assert!(self.history.bytes <= TERMINAL_CREDIT_MAX && self.history.tail.len() <= WAITING_FRAMES_MAX);
        assert!(self.decides.is_none_or(|link| self.clients.contains_key(&link)));
        assert!(viewer.retained.is_none_or(|at| at == self.history.head));
        for screen in self.clients.values() {
            assert!(screen.unread + screen.retired <= TERMINAL_CREDIT_MAX);
            assert!(screen.pending + screen.credit <= TERMINAL_CREDIT_MAX);
            assert!(matches!(screen.to, TerminalTo::Attach(_)) || self.stream == viewer.last);
            if let Some(place) = screen.sent {
                assert!(!screen.lagging && place.offset <= self.history.head && u64::from(screen.unread) <= place.offset.get());
                assert!((self.history.base..=self.history.base + self.history.tail.len() as u64).contains(&place.next));
            }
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
    fn focused(&self) -> bool {
        self.clients.values().any(|s| s.focused)
    }

    fn lost_focus(&mut self, cx: &mut Cx<'_>, link: LinkId, focused: bool) {
        if self.decides == Some(link) {
            self.decides = None;
        }
        if focused
            && !self.focused()
            && let Some(stream) = self.stream
            && let Some(frame) = stream.focus(cx.model, false)
        {
            queue(cx, stream, frame);
        }
    }

    fn restore_keyboard(&self, cx: &mut Cx<'_>, stream: TerminalStream) {
        if let Some(grid) = self.decides.and_then(|link| self.clients[&link].fits)
            && let Some(frame) = stream.resize(cx.model, grid)
        {
            queue(cx, stream, frame);
        }
        if self.focused()
            && let Some(frame) = stream.focus(cx.model, true)
        {
            queue(cx, stream, frame);
        }
    }

    fn acknowledge(&mut self, cx: &mut Cx<'_>, unread: u32) {
        let Some(mut through) = self.through else { return };
        // With no room upstream, a paused viewer cannot hold everybody else at its draw point.
        // Retire its copies, not the live viewer's bytes. Its stale replies must drain before redraw.
        if unread == TERMINAL_CREDIT_MAX
            && let Some(fast) = self.clients.values().filter_map(Screen::drawn).max()
            && fast > through.end.get() - u64::from(unread)
        {
            for screen in self.clients.values_mut() {
                if screen.drawn().is_some_and(|offset| offset < fast) {
                    screen.retire(true);
                }
            }
        }
        let Some(offset) = self.clients.values().filter_map(Screen::drawn).min() else { return };
        through.end = Count::new(offset).unwrap();
        if let Some(it) = through.drawn(cx) {
            credit(cx, it);
        }
    }
}

fn flows(cx: &mut Cx<'_>, link: LinkId) {
    terminal::flows(cx, link);
    let tabs: Vec<_> = cx.model[Machines].screens.iter().filter_map(|(tab, s)| s.clients.contains_key(&link).then_some(*tab)).collect();
    for tab in tabs {
        flush(cx, tab);
    }
}

fn flush(cx: &mut Cx<'_>, tab: TabId) {
    let Some(stream) = cx.model[Machines].screens.get(&tab).and_then(|s| s.stream).filter(|s| s.is_current(cx.model)) else { return };
    let machine = tab.machine.unwrap();
    let mut screens = cx.model[Machines].screens.remove(&tab).unwrap();
    let live = cx.model[Machines].links.get(&machine).unwrap().terminals.viewers[&tab].live.as_ref().unwrap();
    let (ready, unread) = (live.output.has_picture(), live.unread);
    let mut redraw = false;
    for (&link, screen) in &mut screens.clients {
        if screen.refusing && screen.pending == 0 {
            screen.tell(cx, link, tab, screens.grid.unwrap(), screens.takes, screens.history.first());
        }
        if ready {
            screen.send(cx, link, &screens.history);
            redraw |= screen.sent.is_none() && screen.retired == 0 && screens.history.snapshot.is_none() && cx.flows(link);
        }
    }
    screens.acknowledge(cx, unread);
    cx.model[Machines].screens.insert(tab, screens);
    if redraw {
        let terms = &mut cx.model[Machines].links.change(&machine).unwrap().terminals;
        terms.viewers.get_mut(&tab).unwrap().redraw = true;
        let ask = terms.ask(tab);
        super::queue_send(cx, machine, stream.generation, vec![ClientMessage::TerminalAttach(ask)]);
    }
}

fn said_on(cx: &mut Cx<'_>, link: LinkId, channel: Channel, said: OnChannel) {
    let found = cx.model[Machines].screens.iter().find_map(|(tab, s)| (s.clients.get(&link)?.to == TerminalTo::Channel(channel)).then_some((*tab, s.stream?)));
    let Some((tab, stream)) = found else { return terminal::said_on(cx, link, channel, said) };
    let mut screens = cx.model[Machines].screens.remove(&tab).unwrap();
    let focused = screens.focused();
    let screen = screens.clients.get_mut(&link).unwrap();
    let mut key = None;
    let mut decide = false;
    let mut resize = false;
    match said {
        OnChannel::Took(bytes) => {
            if bytes <= screen.retired + screen.unread {
                let old = screen.retired.min(bytes);
                screen.retired -= old;
                screen.unread -= bytes - old;
            }
        }
        OnChannel::Fits(grid) if fits(grid) => {
            screen.fits = Some(grid);
            resize = screens.decides == Some(link);
        }
        OnChannel::Focus(gained) => {
            decide = gained && !screen.focused;
            screen.focused = gained;
        }
        OnChannel::Typed { by_user, offset, bytes } if !screen.refusing => {
            let expected = screen.input.get() + u64::from(screen.pending);
            let result = if offset > expected {
                Err(Refusal::new(ErrorCode::BadMessage, "Missing earlier input for this terminal."))
            } else if expected - offset >= bytes.len() as u64 {
                Ok(None)
            } else if bytes.len() as u64 - (expected - offset) > u64::from(TERMINAL_CREDIT_MAX - screen.pending - screen.credit) {
                Err(Refusal::new(ErrorCode::QueueFull, "Wait until the previous input has been acknowledged."))
            } else if screen.sent.is_none() {
                Err(Refusal::new(ErrorCode::NotNow, "Wait for the first terminal picture before typing."))
            } else {
                let bytes = &bytes[(expected - offset) as usize..];
                stream.typed(cx, by_user, bytes).inspect(|_| {
                    screen.pending += bytes.len() as u32;
                    let start = screens.owners.back().map_or(screens.taken, |(_, end)| *end);
                    screens.owners.push_back((screen.owner, start + bytes.len() as u64));
                    decide = by_user;
                })
            };
            match result {
                Ok(chunk) => key = chunk,
                Err(why) => {
                    screen.refusing = true;
                    warn(cx, link, &why);
                }
            }
        }
        _ => (),
    }
    if decide && screens.decides != Some(link) {
        screens.decides = Some(link);
        resize = true;
    }
    if resize && let Some(frame) = screen.fits.and_then(|grid| stream.resize(cx.model, grid)) {
        queue(cx, stream, frame);
    }
    if focused != screens.focused()
        && let Some(frame) = stream.focus(cx.model, !focused)
    {
        queue(cx, stream, frame);
    }
    if let Some(frame) = key.as_ref().and_then(|key| key.frame(cx.model)) {
        queue(cx, stream, frame);
    }
    cx.model[Machines].screens.insert(tab, screens);
    flush(cx, tab);
}
