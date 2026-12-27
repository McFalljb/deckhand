//! The hub's terminal streams. Only the viewer's last drawn place and numbered input survive a cut.
//! The edge keeps the stream handle with its frames, including while waiting for the window to draw them.

use std::{collections::BTreeMap, fmt, sync::Arc, time::Duration};

use deckhand_holder_wire::{Moment, launch::Size};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame, Grid, SnapshotFormat},
    id::{MachineId, TabId, told_by},
    limits::CHUNK_BYTES_MAX,
    message::{ClientMessage, PictureFormat, TerminalAttach, TerminalAttached, TerminalDetach, TerminalGone, TerminalPlace, TerminalTo},
    number::Count,
    view::MachineState,
};

use super::{ConnGen, InputChunk, InputStream, Machines, OutputStream, OutputTake, TERMINAL_CREDIT_MAX};
use crate::{engine::Cx, model::Model};

// The sender's machine picture budget, plus the offset, grid and format. Never decode a native picture.
const FRAME_MAX: u32 = (2 << 20) + 17;
const TERMINALS_MAX: usize = 256;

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
        viewer.live = Some(Attachment { stream, output: at, unread: 0, picture: 0, since: now, pictures: 0 });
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
