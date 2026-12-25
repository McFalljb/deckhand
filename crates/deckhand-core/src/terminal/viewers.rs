//! Who looks at a terminal, and what each of them is sent: first a picture, or nothing if it still has enough, and then the
//! bytes that the program prints, each size in its place among them. The core's emulator and a viewer's get the same, so they
//! show the same.
//!
//! **A viewer belongs to a tab,** and is told of the terminal that this shows, by `terminal.attached`: on which channel, and
//! which `run` it is. If the tab gets another terminal, so does the viewer, on another channel. Each `terminal.attach` has one
//! answer, in their order: this or `terminal.gone`.
//!
//! **What goes out.** Of a viewer's bytes at most `VIEWER_CREDIT` are on their way; it gives them back once it has read them.
//! And a link takes only so much of its terminals (`Cx::flows`): what waits, waits here, where nothing is lost by dropping it.
//! Whoever is too far behind gets a picture instead, once it has given everything back: so one that is slow gets one at a time.
//! Of several terminals on one link the one with the least to say comes first, and a flood lets every echo through.
//!
//! **Pictures are made one a turn** (`goes_on`), since a large one takes some ms. Bytes go at once.

use std::collections::VecDeque;

use deckhand_holder_wire::{ChildKey, Moment, launch::Size};
use deckhand_protocol::{
    caller::Caller,
    command::agents::Tone,
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame, Grid, HEADER_BYTES, SnapshotFormat},
    id::TabId,
    limits::{CHUNK_BYTES_MAX, FRAME_BYTES_MAX},
    message::{CoreMessage, PictureFormat, StreamPlace, TerminalAttach, TerminalAttached, TerminalDetach, TerminalGone, TerminalScroll, Toast},
    number::Count,
    text::Line,
};
use ghostty_sys::encode_focus;

use super::{
    News, Sole, Terminals, picture, size,
    typing::{self, Typed},
};
use crate::{
    engine::{Cx, LinkId, UnitNo, io::OnChannel},
    limits::{OUTPUT_KEPT_MAX, PICTURE_AGAIN, PICTURE_AGAIN_MAX, PICTURE_FOR_BROWSER_MAX, PICTURE_FOR_MACHINE_MAX, PICTURE_FOR_WINDOW_MAX, VIEWER_BEHIND_MAX, VIEWER_CREDIT},
};

/// What a size counts for whoever is behind, beside its bytes: a program can be resized again and again, and print nothing.
const RESIZE_COUNTS: usize = 4 << 10;
/// Of a picture's frame, before the picture itself: its head, its offset, its size and its format.
const BEFORE_PICTURE: usize = HEADER_BYTES + 17;
const _: () = assert!(PICTURE_FOR_WINDOW_MAX + BEFORE_PICTURE - HEADER_BYTES == FRAME_BYTES_MAX as usize);

// ---- the last output

/// How far somebody is: all bytes before `offset`, and the first so many of all sizes that there ever were.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Place {
    pub offset: u64,
    sizes: u64,
}
/// What a terminal printed last, and the sizes that it got, each before the byte at its offset.
#[derive(Debug)]
pub struct Tail {
    bytes: VecDeque<u8>,
    /// Where they begin.
    base: u64,
    sizes: VecDeque<(u64, Grid)>,
    /// How many there were before these, and where the last of them was.
    sizes_gone: u64,
    gone_at: Option<u64>,
}
#[derive(Debug, PartialEq)]
enum Next {
    Bytes(Vec<u8>),
    Size(Grid),
}
impl Tail {
    pub fn new(offset: u64) -> Self {
        Self { bytes: VecDeque::new(), base: offset, sizes: VecDeque::new(), sizes_gone: 0, gone_at: None }
    }
    pub fn printed(&mut self, bytes: &[u8]) {
        self.bytes.extend(bytes);
    }
    pub fn resized(&mut self, grid: Grid) {
        self.sizes.push_back((self.end().offset, grid));
    }
    pub fn end(&self) -> Place {
        Place { offset: self.base + self.bytes.len() as u64, sizes: self.sizes_gone + self.sizes.len() as u64 }
    }
    /// Where somebody goes on who has read all bytes before `offset`. `None`: with a picture. Whether it had read a size just
    /// there, nobody knows. To get it once more is harmless, but not to get one of two once more: what a smaller one cut off is
    /// gone.
    fn at(&self, offset: u64) -> Option<Place> {
        let is_here = (self.base..=self.end().offset).contains(&offset) && self.gone_at.is_none_or(|gone| gone < offset);
        let before = self.sizes.partition_point(|(at, _)| *at < offset);
        let just_there = self.sizes.range(before..).take_while(|(at, _)| *at == offset).count();
        (is_here && just_there <= 1).then_some(Place { offset, sizes: self.sizes_gone + before as u64 })
    }
    /// What somebody lacks, in bytes, and in sizes for as many as each of them counts.
    fn lacks(&self, place: Place) -> usize {
        let end = self.end();
        (end.offset - place.offset) as usize + (end.sizes - place.sizes) as usize * RESIZE_COUNTS
    }
    /// What comes next for somebody there, and where they are then. At most so many bytes.
    fn next(&self, place: Place, most: usize) -> Option<(Next, Place)> {
        let size = self.sizes.get((place.sizes - self.sizes_gone) as usize);
        if let Some((_, grid)) = size.filter(|(at, _)| *at == place.offset) {
            return Some((Next::Size(*grid), Place { sizes: place.sizes + 1, ..place }));
        }
        let until = size.map_or(self.end().offset, |(at, _)| *at);
        let count = ((until - place.offset) as usize).min(most).min(CHUNK_BYTES_MAX as usize);
        let from = (place.offset - self.base) as usize;
        (count > 0).then(|| (Next::Bytes(self.bytes.range(from..from + count).copied().collect()), Place { offset: place.offset + count as u64, ..place }))
    }
    /// Lets go of what nobody needs: those who go on from here need everything from `first` on, and whoever comes back most
    /// often no more than the last of it.
    fn let_go(&mut self, first: Option<Place>) {
        let end = self.end();
        let first = first.unwrap_or(end);
        let from = first.offset.min(end.offset - (OUTPUT_KEPT_MAX as u64).min(end.offset)).max(self.base);
        self.bytes.drain(..(from - self.base) as usize);
        self.base = from;
        let too_many = |it: &Self| it.sizes.len() * RESIZE_COUNTS > VIEWER_BEHIND_MAX;
        while self.sizes_gone < first.sizes
            && let Some((at, _)) = self.sizes.front().copied()
            && (at < from || too_many(self))
        {
            self.sizes.pop_front();
            (self.sizes_gone, self.gone_at) = (self.sizes_gone + 1, Some(at));
        }
        if self.bytes.capacity() > 4 * self.bytes.len().max(OUTPUT_KEPT_MAX) {
            self.bytes.shrink_to(OUTPUT_KEPT_MAX);
        }
    }
    pub fn check(&self) {
        assert!(self.sizes.iter().map(|(at, _)| *at).is_sorted() && self.sizes.iter().all(|(at, _)| (self.base..=self.end().offset).contains(at)));
        assert!(self.gone_at.is_none_or(|gone| gone <= self.end().offset && self.sizes_gone > 0));
        assert!(self.bytes.len() <= VIEWER_BEHIND_MAX + 2 * CHUNK_BYTES_MAX as usize, "{} bytes are kept", self.bytes.len());
    }
}

// ---- who looks

/// One viewer: a link of a client's, and the channel that it has the terminal on.
pub type At = (LinkId, Channel);

#[derive(Debug, Clone, PartialEq)]
pub struct Viewer {
    tab: TabId,
    pub who: Caller,
    format: SnapshotFormat,
    /// What it still had when it came.
    have: Option<StreamPlace>,
    /// The terminal that it was told of. `None`: the tab's is only starting.
    of: Option<Told>,
    /// How large its place for this tab is.
    pub fits: Option<Size>,
    has_keyboard: bool,
}
#[derive(Debug, Clone, PartialEq)]
struct Told {
    child: ChildKey,
    /// What it types is counted under this name: `Typing`.
    run: String,
    /// What it was sent. If it needs a picture, that is of no use any more.
    place: Place,
    /// Bytes that it hasn't given back.
    on_their_way: usize,
    needs: Option<Needs>,
    /// What its picture lacks.
    lacks: picture::Lacks,
    /// It may still have a picture that lacks something, this one or the one before: until it has read what follows this one,
    /// nobody knows that it got it.
    may_lack: bool,
}
/// It needs a picture.
#[derive(Debug, Clone, PartialEq)]
struct Needs {
    since: UnitNo,
    /// It couldn't be made. Then it is tried again, after so long.
    again: Option<(Moment, std::time::Duration)>,
}
impl Viewer {
    /// The terminal that it was told of.
    pub fn child(&self) -> Option<ChildKey> {
        Some(self.of.as_ref()?.child)
    }
}
/// What a tab shows.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Shown {
    pub child: ChildKey,
    /// Only this machine's window may type there, and decide its size.
    pub only_here: bool,
}

impl Terminals {
    /// Everybody may look. (A setup installs programs on this machine and asks for passwords.)
    pub(super) fn may_touch(&self, viewer: &Viewer) -> bool {
        self.shown.get(&viewer.tab).is_some_and(|shown| Some(shown.child) == viewer.child() && (!shown.only_here || matches!(viewer.who, Caller::UserHere {})))
    }
    fn of(&self, child: ChildKey) -> Vec<At> {
        self.viewers.iter().filter(|(_, it)| it.child() == Some(child)).map(|(at, _)| *at).collect()
    }
    fn told(&mut self, at: At) -> &mut Told {
        self.viewers.change(&at).and_then(|it| it.of.as_mut()).expect("whoever asks has looked")
    }
    /// Whether its tab shows another terminal than the one that it was told of, and it can be told now.
    fn is_behind_its_tab(&self, viewer: &Viewer) -> bool {
        self.shown.get(&viewer.tab).is_none_or(|shown| Some(shown.child) != viewer.child() && self.screens.contains_key(&shown.child))
    }
    /// When its next picture can be made.
    fn picture_at(&self, (link, _): At, viewer: &Viewer) -> Option<(Moment, UnitNo)> {
        let told = viewer.of.as_ref().filter(|told| told.on_their_way == 0 && self.screens.contains_key(&told.child))?;
        let needs = told.needs.as_ref().filter(|_| self.full.get(&link).is_none())?;
        Some((needs.again.map_or(Moment(0), |(at, _)| at), needs.since))
    }
    /// When `goes_on` has something to do.
    pub fn work_at(&self) -> Option<Moment> {
        self.viewers.iter().filter_map(|(at, it)| if self.is_behind_its_tab(it) { Some(Moment(0)) } else { self.picture_at(*at, it).map(|(when, _)| when) }).min()
    }
}

/// A client shows a terminal from now on.
pub fn attach(cx: &mut Cx<'_>, link: LinkId, it: TerminalAttach) {
    let TerminalAttach { tab, formats, have } = it;
    leaves_tab(cx, link, tab);
    let who = cx.caller.clone();
    // (the exact one is for a reader that trusts it)
    let format = [(PictureFormat::Ghostty, SnapshotFormat::Ghostty), (PictureFormat::Vt, SnapshotFormat::Vt)]
        .into_iter()
        .find(|(name, _)| formats.contains(name) && (*name == PictureFormat::Vt || matches!(who, Caller::UserHere {})));
    let refusal = if cx.model.terminal.shown.get(&tab).is_none() {
        Refusal::new(ErrorCode::NotFound, format!("There is no terminal in {tab}."))
    } else if let Some((_, format)) = format {
        let at = (link, cx.new_channel());
        cx.model.terminal.viewers.insert(at, Viewer { tab, who, format, have, of: None, fits: None, has_keyboard: false });
        return tell(cx, at);
    } else {
        Refusal::new(ErrorCode::Unsupported, "Another machine or a browser has to be able to draw a terminal from text.")
    };
    cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, refusal }));
}
pub fn detach(cx: &mut Cx<'_>, link: LinkId, it: TerminalDetach) {
    leaves_tab(cx, link, it.tab);
}
fn leaves_tab(cx: &mut Cx<'_>, link: LinkId, tab: TabId) {
    let before = cx.model.terminal.viewers.iter().find(|((its, _), it)| *its == link && it.tab == tab).map(|(at, _)| *at);
    if let Some(at) = before
        && leaves(cx, at).is_some_and(|viewer| viewer.of.is_none())
    {
        // (each `terminal.attach` has one answer, so whoever has asked twice knows which one is for the second)
        let refusal = Refusal::new(ErrorCode::Cancelled, format!("The terminal in {tab} isn't asked for any more."));
        cx.send(link, CoreMessage::TerminalGone(TerminalGone { tab, refusal }));
    }
}
/// Its link is gone.
pub(super) fn went(cx: &mut Cx<'_>, link: LinkId) {
    let its: Vec<_> = cx.model.terminal.viewers.iter().filter(|((of, _), _)| *of == link).map(|(at, _)| *at).collect();
    its.into_iter().for_each(|at| _ = leaves(cx, at));
    cx.model.terminal.panes.remove(&link);
    cx.model.terminal.full.remove(&link);
}
/// It looks no more. What it had typed is remembered: it can come back.
fn leaves(cx: &mut Cx<'_>, at: At) -> Option<Viewer> {
    has_keyboard(cx, at, false);
    let viewer = cx.model.terminal.viewers.remove(&at)?;
    if let Some(told) = &viewer.of {
        if let Some(screen) = cx.model.terminal.screens.get_mut(&told.child) {
            screen.typing.leaves(&told.run, told.may_lack);
        }
        put(cx, at, &Frame::Close { channel: at.1 });
    }
    Some(viewer)
}

/// Tells a viewer what its tab shows, if it doesn't know.
fn tell(cx: &mut Cx<'_>, at: At) {
    let terminals = &cx.model.terminal;
    let Some(viewer) = terminals.viewers.get(&at).filter(|it| terminals.is_behind_its_tab(it)) else { return };
    let tab = viewer.tab;
    let Some(child) = terminals.shown.get(&tab).map(|shown| shown.child) else {
        leaves(cx, at);
        let refusal = Refusal::new(ErrorCode::Gone, format!("The terminal in {tab} is gone."));
        return cx.send(at.0, CoreMessage::TerminalGone(TerminalGone { tab, refusal }));
    };
    let (at, had_keyboard) = if viewer.of.is_some() {
        // (a frame that was for the other terminal is on its way, so this one has a channel of its own)
        let viewer = leaves(cx, at).expect("it is there");
        let at = (at.0, cx.new_channel());
        cx.model.terminal.viewers.insert(at, Viewer { of: None, have: None, has_keyboard: false, ..viewer.clone() });
        (at, viewer.has_keyboard)
    } else {
        (at, false)
    };
    let have = cx.model.terminal.viewers.change(&at).and_then(|it| it.have.take());
    let screen = |cx: &Cx<'_>| cx.model.terminal.screens.get(&child).map(|screen| (screen.tail.end(), have.as_ref().and_then(|have| screen.tail.at(have.offset.get()))));
    let (end, place) = screen(cx).expect("it is behind its tab");
    let screens = &mut cx.model.terminal.screens;
    let mut may_lack = have.as_ref().and_then(|have| screens.get_mut(&child).expect("as above").typing.comes_back(&have.run));
    let was_here = may_lack.is_some();
    let run = if was_here { have.expect("it was here").run } else { cx.random_secret().reveal()[..16].to_string() };
    if was_here {
        // the same client over an older link, which nobody has missed yet
        let older = cx.model.terminal.viewers.iter().find(|(_, it)| it.of.as_ref().is_some_and(|told| told.run == run)).map(|(at, _)| *at);
        if let Some(older) = older {
            leaves(cx, older);
            may_lack = cx.model.terminal.screens.get_mut(&child).expect("as above").typing.comes_back(&run);
        }
    } else {
        cx.model.terminal.screens.get_mut(&child).expect("as above").typing.comes(run.clone());
    }
    // (what it has of another run is of no use: that can be another program. And what its picture lacks can have shown meanwhile)
    let place = place.filter(|_| may_lack == Some(false));
    let needs = place.is_none().then(|| Needs { since: cx.unit(), again: None });
    let told = Told { child, run, place: place.unwrap_or(end), on_their_way: 0, needs, lacks: picture::Lacks::default(), may_lack: may_lack == Some(true) };
    cx.model.terminal.viewers.change(&at).expect("it is there").of = Some(told);
    say_where(cx, at);
    if had_keyboard {
        has_keyboard(cx, at, true);
    }
    size::lays_out(cx, at);
    flush(cx, at);
}
/// From where on it is sent what is printed, and what it types is taken.
fn say_where(cx: &mut Cx<'_>, at: At) {
    let terminals = &cx.model.terminal;
    let viewer = &terminals.viewers.get(&at).expect("it is there");
    let told = viewer.of.as_ref().expect("it was told");
    let screen = &terminals.screens[&told.child];
    let count = |n| Count::new(n).unwrap_or(Count::MAX);
    let (output, input) = (count(told.place.offset), count(screen.typing.taken(&told.run)));
    let attached = TerminalAttached { tab: viewer.tab, channel: at.1, run: told.run.clone(), output, input, grid: size::grid(screen.vt.size()) };
    cx.send(at.0, CoreMessage::TerminalAttached(attached));
}

// ---- what they say

pub fn said_on(cx: &mut Cx<'_>, link: LinkId, channel: Channel, said: OnChannel) {
    let at = (link, channel);
    // (one that is over, or was for a terminal that its tab doesn't show any more)
    let Some(viewer) = cx.model.terminal.viewers.change(&at).filter(|it| it.of.is_some()) else { return };
    match said {
        OnChannel::Took(bytes) => {
            let told = viewer.of.as_mut().expect("just looked");
            if bytes > 0 && told.on_their_way > 0 {
                told.may_lack = told.lacks.any();
            }
            told.on_their_way = told.on_their_way.saturating_sub(bytes as usize);
            flush(cx, at);
        }
        OnChannel::Fits(grid) => {
            viewer.fits = Some(size::of(grid));
            size::lays_out(cx, at);
        }
        OnChannel::Focus(gained) => {
            has_keyboard(cx, at, gained);
            if gained && let Some(viewer) = cx.model.terminal.viewers.get(&at).filter(|it| cx.model.terminal.may_touch(it)) {
                debug_assert!(viewer.has_keyboard);
                size::takes_over(cx, at);
            }
        }
        OnChannel::Typed { offset, bytes } => typed(cx, at, offset, &bytes),
    }
}
/// The program hears of it if it asked (mode 1004): it has the keyboard for as long as anybody has it there who may type.
fn has_keyboard(cx: &mut Cx<'_>, at: At, has: bool) {
    let terminals = &mut cx.model.terminal;
    let Some(viewer) = terminals.viewers.get(&at).filter(|it| it.has_keyboard != has) else { return };
    let child = viewer.child().filter(|_| terminals.may_touch(viewer));
    let any = |it: &Terminals| it.viewers.iter().any(|(_, other)| other.has_keyboard && other.child() == child && it.may_touch(other));
    let had = any(terminals);
    terminals.viewers.change(&at).expect("just there").has_keyboard = has;
    if let Some(child) = child
        && any(terminals) != had
        && let Some(screen) = terminals.screens.get_mut(&child)
        && screen.vt.terminal().dec_mode(1004) == Some(true)
    {
        screen.answers(&encode_focus(has));
        typing::send(cx, child);
    }
}
fn typed(cx: &mut Cx<'_>, at: At, offset: u64, bytes: &[u8]) {
    let terminals = &mut cx.model.terminal;
    let viewer = terminals.viewers.get(&at).expect("whoever asks has looked");
    let (counts, who) = (terminals.may_touch(viewer), viewer.who.clone());
    let Told { child, run, .. } = viewer.of.as_ref().expect("whoever asks has looked");
    let child = *child;
    let Some(screen) = terminals.screens.get_mut(&child) else { return };
    match screen.typing.typed(run, offset, bytes, counts) {
        Typed::Took(0) => {}
        Typed::Took(new) => {
            put(cx, at, &Frame::Credit { channel: at.1, bytes: new as u32 });
            if counts && typing::is_typing(bytes) {
                // (the program hears of the size before the key)
                size::takes_over(cx, at);
                cx.tell(News::Typed { child, by: who });
            }
            typing::send(cx, child);
        }
        Typed::Gap => begins_anew(cx, at),
        Typed::Dropped { again } => {
            begins_anew(cx, at);
            if !again {
                let text = Line::cleaned("The program in this terminal isn't reading. The end of what you typed or pasted didn't get there.");
                cx.send(at.0, CoreMessage::Toast(Toast { text, tone: Tone::Warning }));
            }
        }
    }
}
/// What it has sent and wasn't taken is dropped: on another channel it goes on where the core is.
fn begins_anew(cx: &mut Cx<'_>, at: At) {
    let new = (at.0, cx.new_channel());
    let terminals = &mut cx.model.terminal;
    let mut viewer = terminals.viewers.remove(&at).expect("it is there");
    let told = viewer.of.as_mut().expect("it was told");
    told.on_their_way = 0;
    if let Some(decides) = terminals.screens.get_mut(&told.child).and_then(|screen| screen.decides.as_mut()).filter(|it| it.at == Some(at)) {
        decides.at = Some(new);
    }
    terminals.viewers.insert(new, viewer);
    put(cx, at, &Frame::Close { channel: at.1 });
    say_where(cx, new);
    flush(cx, new);
}

// ---- what they are sent

fn put(cx: &mut Cx<'_>, (link, _): At, frame: &Frame<'_>) {
    let mut bytes = Vec::new();
    frame.write(&mut bytes);
    cx.show(Sole(()), link, bytes);
}
/// Whether something large can go to it now. If not, `flows` comes.
fn has_room(cx: &mut Cx<'_>, link: LinkId) -> bool {
    let is_full = &cx.model.terminal.full;
    if is_full.get(&link).is_some() || !cx.flows(link) {
        if cx.model.terminal.full.get(&link).is_none() {
            cx.model.terminal.full.insert(link, ());
        }
        return false;
    }
    true
}
/// Everybody who looks at it is sent what is new.
pub(super) fn show(cx: &mut Cx<'_>, child: ChildKey) {
    cx.model.terminal.of(child).into_iter().for_each(|at| flush(cx, at));
    let_go(cx, child);
}
fn let_go(cx: &mut Cx<'_>, child: ChildKey) {
    let terminals = &mut cx.model.terminal;
    let its = terminals.viewers.iter().filter_map(|(_, it)| it.of.as_ref()).filter(|told| told.child == child && told.needs.is_none());
    let first = its.map(|told| told.place).min_by_key(|place| (place.offset, place.sizes));
    if let Some(screen) = terminals.screens.get_mut(&child) {
        screen.tail.let_go(first);
    }
}
/// The link has room again. One piece for each in turn, and whoever lacks the least comes first.
pub fn flows(cx: &mut Cx<'_>, link: LinkId) {
    let terminals = &mut cx.model.terminal;
    terminals.full.remove(&link);
    let lacks = |it: &Told| terminals.screens.get(&it.child).map_or(0, |screen| if it.needs.is_some() { 0 } else { screen.tail.lacks(it.place) });
    let mut its: Vec<_> = terminals.viewers.iter().filter(|((of, _), _)| *of == link).filter_map(|(at, it)| Some((lacks(it.of.as_ref()?), *at, it.child()?))).collect();
    its.sort_unstable_by_key(|(lacks, at, _)| (*lacks, *at));
    let mut going = its.clone();
    while !going.is_empty() {
        going.retain(|(_, at, _)| step(cx, *at));
    }
    for (_, at, child) in its {
        looks_behind(cx, at);
        let_go(cx, child);
    }
}
fn flush(cx: &mut Cx<'_>, at: At) {
    while step(cx, at) {}
    looks_behind(cx, at);
}
/// Sends it the next piece. False: there is none, or it can't go now.
fn step(cx: &mut Cx<'_>, at: At) -> bool {
    let missing = |cx: &Cx<'_>, most| {
        let terminals = &cx.model.terminal;
        let told = terminals.viewers.get(&at)?.of.as_ref().filter(|told| told.needs.is_none())?;
        let tail = &terminals.screens.get(&told.child)?.tail;
        let credit = VIEWER_CREDIT.saturating_sub(told.on_their_way).min(most);
        tail.next(told.place, credit).map(|(next, place)| (told.place.offset, next, place))
    };
    if missing(cx, 1).is_none() || !has_room(cx, at.0) {
        return false;
    }
    let (offset, next, place) = missing(cx, usize::MAX).expect("just looked");
    let length = match &next {
        Next::Bytes(bytes) => {
            put(cx, at, &Frame::Data { channel: at.1, offset, bytes });
            bytes.len()
        }
        Next::Size(grid) => {
            put(cx, at, &Frame::Resize { channel: at.1, offset, grid: *grid });
            0
        }
    };
    let told = cx.model.terminal.told(at);
    (told.place, told.on_their_way) = (place, told.on_their_way + length);
    true
}
/// Whether it needs a picture now.
fn looks_behind(cx: &mut Cx<'_>, at: At) {
    let terminals = &cx.model.terminal;
    let Some(told) = terminals.viewers.get(&at).and_then(|it| it.of.as_ref()).filter(|told| told.needs.is_none()) else { return };
    let Some(screen) = terminals.screens.get(&told.child) else { return };
    if told.lacks.shows(&screen.vt) || screen.tail.lacks(told.place) > VIEWER_BEHIND_MAX {
        let since = cx.unit();
        cx.model.terminal.told(at).needs = Some(Needs { since, again: None });
    }
}

/// What is left to do, a part of it each turn: whoever doesn't know what its tab shows is told, and one gets a picture, whoever
/// has waited longest.
pub fn goes_on(cx: &mut Cx<'_>) {
    let terminals = &cx.model.terminal;
    let behind: Vec<_> = terminals.viewers.iter().filter(|(_, it)| terminals.is_behind_its_tab(it)).map(|(at, _)| *at).collect();
    behind.into_iter().for_each(|at| tell(cx, at));
    let (terminals, now) = (&cx.model.terminal, cx.now().mono);
    let waits = terminals.viewers.iter().filter_map(|(at, it)| terminals.picture_at(*at, it).filter(|(when, _)| *when <= now).map(|(_, since)| (since, *at)));
    if let Some((_, at)) = waits.min() {
        draws(cx, at);
    }
}
fn draws(cx: &mut Cx<'_>, at: At) {
    if !has_room(cx, at.0) {
        return;
    }
    let (now, terminals) = (cx.now().mono, &mut cx.model.terminal);
    let viewer = terminals.viewers.get(&at).expect("it was chosen");
    let (child, format) = (viewer.child().expect("it was told"), viewer.format);
    let most = match viewer.who {
        Caller::UserInBrowser { .. } => PICTURE_FOR_BROWSER_MAX,
        Caller::UserElsewhere { .. } => PICTURE_FOR_MACHINE_MAX,
        _ => PICTURE_FOR_WINDOW_MAX,
    };
    let screen = terminals.screens.get_mut(&child).expect("it was chosen");
    let mut frame = vec![0; BEFORE_PICTURE];
    let made = picture::draw(&mut screen.vt, format, &mut frame, most, PICTURE_FOR_WINDOW_MAX);
    let (place, grid, lacks) = (screen.tail.end(), size::grid(screen.vt.size()), picture::Lacks::of(&screen.vt, format));
    let told = terminals.told(at);
    if made.is_err() {
        // in the middle of something too long
        let needs = told.needs.as_mut().expect("it was chosen");
        let pause = needs.again.map_or(PICTURE_AGAIN, |(_, pause)| (2 * pause).min(PICTURE_AGAIN_MAX));
        needs.again = Some((now.after(pause), pause));
        return;
    }
    (told.place, told.needs, told.lacks, told.may_lack) = (place, None, lacks, told.may_lack || lacks.any());
    let (head, _) = Frame::Snapshot { channel: at.1, offset: place.offset, grid, format, bytes: &frame[BEFORE_PICTURE..] }.head();
    frame[..BEFORE_PICTURE].copy_from_slice(&head);
    cx.show(Sole(()), at.0, frame);
}

/// Deckhand itself has typed or pasted into this terminal for somebody. **Whoever does that calls this, too:** every view of it
/// goes down to where it shows, as it does where the user types.
pub fn scrolls_down(cx: &mut Cx<'_>, child: ChildKey) {
    let its: Vec<_> = cx.model.terminal.viewers.iter().filter(|(_, it)| it.child() == Some(child)).map(|((link, _), it)| (*link, it.tab)).collect();
    its.into_iter().for_each(|(link, tab)| cx.send(link, CoreMessage::TerminalScroll(TerminalScroll { tab })));
}

impl Terminals {
    /// What holds between any two turns.
    pub(super) fn check_viewers(&self) {
        for ((link, _), it) in self.viewers.iter() {
            let on_link = self.viewers.iter().filter(|((other, _), other_it)| other == link && other_it.tab == it.tab).count();
            assert_eq!(on_link, 1, "a tab is on a link once");
            let Some(told) = &it.of else { continue };
            let its_run = self.viewers.iter().filter(|(_, other)| other.of.as_ref().is_some_and(|other| other.run == told.run)).count();
            assert_eq!(its_run, 1, "one counts under a name");
            assert!(told.on_their_way <= VIEWER_CREDIT);
            let Some(screen) = self.screens.get(&told.child) else { continue };
            if told.needs.is_none() {
                let (from, end) = (told.place, screen.tail.end());
                assert!(screen.tail.base <= from.offset && from.offset <= end.offset && screen.tail.sizes_gone <= from.sizes && from.sizes <= end.sizes);
                assert!(screen.tail.lacks(from) <= VIEWER_BEHIND_MAX, "it needs a picture");
            }
            let _ = screen.typing.taken(&told.run);
        }
    }
}

#[cfg(test)]
pub(super) mod tests;
