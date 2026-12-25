//! Clients that look at a terminal, each with an emulator of its own that knows only what it is sent, and a program that reads
//! what they type. They speak as the protocol has it, over links that can be lost, and the core's part is the whole engine.

use std::collections::BTreeMap;

use deckhand_holder_wire::{
    launch::Role,
    record::{Input, InputState},
};
use deckhand_protocol::{caller::Placement, message::ClientMessage, text::Wall};
use ghostty_sys::Terminal;
use proptest::{
    prelude::*,
    test_runner::{RngAlgorithm, TestRng, TestRunner},
};

use super::*;
use crate::{
    engine::{
        io::Event,
        outbox::Sending,
        testing::{Desk, Someone, a_machine},
    },
    launch, probe,
    terminal::{
        self,
        look::Look,
        marks::Marks,
        vt::{Read, Vt, tests as emulator},
    },
};

mod model;

pub(in crate::terminal) const TAB: u64 = 1;
pub(in crate::terminal) fn tab(n: u64) -> TabId {
    TabId::here(n)
}
pub(in crate::terminal) const SIZE: Size = Size { columns: 40, rows: 10, width: 320, height: 160 };
fn look() -> Look {
    Look::of("deckhand", false)
}

/// The core with a program behind a tab.
pub(in crate::terminal) struct Stage {
    pub(in crate::terminal) desk: Desk,
    children: BTreeMap<u64, ChildKey>,
}
impl Stage {
    pub(in crate::terminal) fn new() -> Self {
        let mut it = Self { desk: Desk::new(), children: BTreeMap::new() };
        it.desk.attaches();
        it.desk.does(|cx| launch::users_environment(cx, BTreeMap::new()));
        it.starts(1, SIZE);
        it.shows(TAB, Some(1), false);
        it
    }
    /// It runs, and has a terminal.
    pub(in crate::terminal) fn starts(&mut self, n: u64, size: Size) {
        self.launches(n, size);
        self.begins(n, size, None);
    }
    /// It runs, and the core has no terminal for it yet.
    pub(in crate::terminal) fn launches(&mut self, n: u64, size: Size) {
        let mut child = None;
        let plan = launch::LaunchPlan { spec: probe::spec(), role: Role::Terminal(size), placement: Placement::Host, speaks: None };
        self.desk.does(|cx| child = Some(probe::launch(cx, &format!("child.{n}"), plan).unwrap()));
        let child = child.unwrap();
        self.children.insert(n, child);
        self.desk.holder(|holder| holder.reads_all());
        self.desk.holder(|holder| vec![holder.starts(child)]);
    }
    pub(in crate::terminal) fn begins(&mut self, n: u64, size: Size, starts: Option<terminal::StartsWith>) {
        let (child, input) = (self.key(n), Input { state: InputState::Open, accepted: 0, written: 0 });
        self.desk.happens(|cx| terminal::begins(cx, child, Vt::new(size, &look()).unwrap(), 0, input, starts));
    }
    pub(in crate::terminal) fn key(&self, n: u64) -> ChildKey {
        self.children[&n]
    }
    pub(in crate::terminal) fn shows(&mut self, on: u64, child: Option<u64>, only_here: bool) {
        let child = child.map(|n| self.key(n));
        self.desk.does(|cx| terminal::shows(cx, tab(on), child, only_here));
        self.goes_on();
    }
    /// Its program prints this, and whoever looks is shown it.
    pub(in crate::terminal) fn prints(&mut self, n: u64, bytes: &[u8]) {
        let child = self.key(n);
        for piece in bytes.chunks(64 << 10) {
            self.desk.happens(|cx| {
                terminal::prints(cx, child, piece, Read::First, Wall::at(1));
                terminal::shows_new(cx, child);
            });
        }
    }
    /// What is due now is done.
    fn goes_on(&mut self) {
        self.desk.later(std::time::Duration::ZERO);
    }
    pub(in crate::terminal) fn screen(&self, n: u64) -> &terminal::Screen {
        &self.desk.model().terminal.screens[&self.key(n)]
    }
    /// The holder reads all that it was told, and the program so much of it.
    pub(in crate::terminal) fn reads_input(&mut self, n: u64, most: usize) {
        self.desk.holder(|holder| holder.reads_all());
        let child = self.key(n);
        self.desk.holder(|holder| holder.reads_input(child, most));
    }
    pub(in crate::terminal) fn got(&self, n: u64) -> Vec<u8> {
        self.desk.there.0.borrow().holder.got(self.key(n)).0.to_vec()
    }
    pub(in crate::terminal) fn sizes(&self, n: u64) -> Vec<Size> {
        self.desk.there.0.borrow().holder.got(self.key(n)).1.to_vec()
    }
}

/// What a client sends, in its order.
#[derive(Debug, Clone)]
enum Up {
    Message(Box<ClientMessage>),
    OnChannel(Channel, OnChannel),
}
/// A client that shows one tab.
pub(in crate::terminal) struct Page {
    pub(in crate::terminal) who: Someone,
    tab: TabId,
    formats: Vec<PictureFormat>,
    /// It has a link.
    is_here: bool,
    /// Sent, and not with the core yet.
    up: VecDeque<Up>,
    /// It shows the tab.
    wants: bool,
    /// So often it has asked for the terminal, and wasn't answered. Only the last answer counts.
    asked: usize,
    channel: Option<Channel>,
    run: Option<String>,
    vt: Option<Vt>,
    /// So much of the output it has read, and so much of that it hasn't given back.
    read: u64,
    owes: u32,
    pub(in crate::terminal) fits: Option<Grid>,
    has_keyboard: bool,
    /// All that it typed for this run, and how much of it the core has taken.
    pub(in crate::terminal) typed: Vec<u8>,
    pub(in crate::terminal) taken: usize,
    /// What came that isn't about the output.
    pub(in crate::terminal) heard: Vec<CoreMessage>,
    /// How often it was sent a picture, and how often it went on without one.
    pictures: usize,
    went_on: usize,
}
impl Page {
    pub(in crate::terminal) fn new(who: Someone, on: u64, formats: &[PictureFormat]) -> Self {
        Self {
            who,
            tab: tab(on),
            formats: formats.to_vec(),
            is_here: true,
            up: VecDeque::new(),
            wants: false,
            asked: 0,
            channel: None,
            run: None,
            vt: None,
            read: 0,
            owes: 0,
            fits: None,
            has_keyboard: false,
            typed: vec![],
            taken: 0,
            heard: vec![],
            pictures: 0,
            went_on: 0,
        }
    }
    pub(in crate::terminal) fn window(stage: &mut Stage, on: u64) -> Self {
        Self::new(stage.desk.window(), on, &[PictureFormat::Vt, PictureFormat::Ghostty])
    }
    pub(in crate::terminal) fn browser(stage: &mut Stage, on: u64) -> Self {
        Self::new(stage.desk.browser(), on, &[PictureFormat::Vt])
    }
    pub(in crate::terminal) fn machine(stage: &mut Stage, on: u64) -> Self {
        Self::new(stage.desk.pairs(a_machine()).unwrap(), on, &[PictureFormat::Vt])
    }

    // ---- what its user does
    pub(in crate::terminal) fn attaches(&mut self) {
        let have = self.run.clone().filter(|_| self.vt.is_some()).map(|run| StreamPlace { run, offset: Count::new(self.read).unwrap() });
        self.up.push_back(Up::Message(Box::new(ClientMessage::TerminalAttach(TerminalAttach { tab: self.tab, formats: self.formats.clone(), have }))));
        (self.wants, self.asked, self.channel) = (true, self.asked + 1, None);
    }
    fn detaches(&mut self) {
        self.up.push_back(Up::Message(Box::new(ClientMessage::TerminalDetach(TerminalDetach { tab: self.tab }))));
        (self.wants, self.channel) = (false, None);
    }
    pub(in crate::terminal) fn says(&mut self, said: OnChannel) {
        if let Some(channel) = self.channel {
            self.up.push_back(Up::OnChannel(channel, said));
        }
    }
    pub(in crate::terminal) fn types(&mut self, text: &[u8]) {
        let offset = self.typed.len() as u64;
        self.typed.extend_from_slice(text);
        for (n, piece) in text.chunks(CHUNK_BYTES_MAX as usize).enumerate() {
            self.says(OnChannel::Typed { offset: offset + n as u64 * u64::from(CHUNK_BYTES_MAX), bytes: piece.into() });
        }
    }
    pub(in crate::terminal) fn gets_keyboard(&mut self, has: bool) {
        self.has_keyboard = has;
        self.says(OnChannel::Focus(has));
    }
    pub(in crate::terminal) fn has_room_for(&mut self, cols: u16, rows: u16) {
        let grid = Grid { cols, rows, width: cols * 9, height: rows * 18 };
        self.fits = Some(grid);
        self.says(OnChannel::Fits(grid));
    }
    /// It gives back all that it has read.
    fn gives_back(&mut self) {
        if self.owes > 0 {
            let owes = std::mem::take(&mut self.owes);
            self.says(OnChannel::Took(owes));
        }
    }
    /// The page is loaded anew, and has nothing of before.
    pub(in crate::terminal) fn forgets(&mut self) {
        (self.run, self.vt, self.read, self.owes, self.taken) = (None, None, 0, 0, 0);
        self.typed.clear();
    }

    // ---- its link
    /// So much of what it sent arrives.
    fn arrives(&mut self, stage: &mut Stage, most: usize) {
        for said in self.up.drain(..most.min(self.up.len())) {
            let link = self.who.link;
            match said {
                Up::Message(message) => stage.desk.says(&self.who, &message),
                Up::OnChannel(channel, said) => stage.desk.turn(Event::OnChannel { link, channel, said }),
            }
        }
    }
    /// It reads the next thing that was sent to it. Whether there was anything.
    fn reads_one(&mut self, stage: &mut Stage) -> bool {
        let Some(next) = stage.desk.takes(self.who.link) else { return false };
        match next {
            Sending::Message(message) => {
                let Ok(deckhand_protocol::message::FromCore::Message(message)) = deckhand_protocol::message::read_core(&message) else { panic!("it isn't one") };
                match message {
                    CoreMessage::TerminalAttached(it) => self.is_told(it),
                    CoreMessage::TerminalGone(it) => {
                        if self.is_meant().is_some() {
                            (self.wants, self.channel) = (false, None);
                            self.heard.push(CoreMessage::TerminalGone(it));
                        }
                    }
                    CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_) => {}
                    other => self.heard.push(other),
                }
            }
            Sending::Frame(bytes) => {
                let (frame, length) = Frame::split(&bytes, FRAME_BYTES_MAX).unwrap().unwrap();
                assert_eq!(length, bytes.len(), "one frame at a time");
                self.is_shown(frame);
            }
            Sending::Stream(..) => panic!("nobody asked for that"),
        }
        true
    }
    /// Whether an answer counts, and whether it had asked for it.
    fn is_meant(&mut self) -> Option<bool> {
        let had_asked = self.asked > 0;
        self.asked = self.asked.saturating_sub(1);
        (self.wants && self.asked == 0).then_some(had_asked)
    }
    fn is_told(&mut self, it: TerminalAttached) {
        assert_eq!(it.tab, self.tab);
        if let Some(asked) = self.is_meant() {
            self.channel = Some(it.channel);
            self.owes = 0;
            let input = it.input.get() as usize;
            if self.run.as_deref() == Some(&*it.run) {
                assert!(self.taken <= input && input <= self.typed.len(), "nothing that it was told is taken back");
                self.went_on += usize::from(it.output.get() == self.read);
                self.taken = input;
                if asked {
                    // what the core doesn't have yet
                    let again = self.typed.split_off(input);
                    self.types(&again);
                } else {
                    self.typed.truncate(input);
                }
            } else {
                assert_eq!(input, 0, "it has typed nothing for this one");
                self.forgets();
                self.run = Some(it.run);
            }
            if let Some(grid) = self.fits {
                self.says(OnChannel::Fits(grid));
            }
            if self.has_keyboard {
                self.says(OnChannel::Focus(true));
            }
        }
    }
    fn is_shown(&mut self, frame: Frame<'_>) {
        // (of one that is over)
        let is_its = |channel| self.channel == Some(channel);
        match frame {
            Frame::Snapshot { channel, offset, grid, format, bytes } if is_its(channel) => {
                (self.vt, self.read) = (Some(drawn(grid, format, bytes)), offset);
                self.pictures += 1;
            }
            Frame::Data { channel, offset, bytes } if is_its(channel) => {
                assert_eq!(offset, self.read, "no byte is missing, and none comes twice");
                let heard = self.vt.as_mut().expect("first it gets a picture").feed(bytes, Read::Again, Wall::at(1));
                assert!(heard.answers.is_empty());
                self.read += bytes.len() as u64;
                self.owes += bytes.len() as u32;
            }
            Frame::Resize { channel, offset, grid } if is_its(channel) => {
                assert_eq!(offset, self.read, "a size comes before the byte that is at its offset");
                let _ = self.vt.as_mut().expect("first it gets a picture").resize(size::of(grid), Read::Again).unwrap();
            }
            Frame::Credit { channel, bytes } if is_its(channel) => {
                self.taken += bytes as usize;
                assert!(self.taken <= self.typed.len(), "more than it typed");
            }
            Frame::Close { channel } if is_its(channel) => self.channel = None,
            Frame::Snapshot { .. } | Frame::Data { .. } | Frame::Resize { .. } | Frame::Credit { .. } | Frame::Close { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    /// Its link is lost, with all that was on it, both ways.
    pub(in crate::terminal) fn loses_its_link(&mut self, stage: &mut Stage) {
        if std::mem::replace(&mut self.is_here, false) {
            self.up.clear();
            stage.desk.turn(Event::Closed { link: self.who.link, by_them: true });
            (self.wants, self.asked, self.channel) = (false, 0, None);
        }
    }
    pub(in crate::terminal) fn comes_back(&mut self, stage: &mut Stage) {
        if !std::mem::replace(&mut self.is_here, true) {
            stage.desk.comes_back(&mut self.who);
        }
    }

    /// Everything arrives, both ways, and what is due is done, until nothing is left.
    pub(in crate::terminal) fn settles(&mut self, stage: &mut Stage) {
        settle(stage, &mut [self]);
    }
}
/// The same for several, and the program reads all that is typed.
pub(in crate::terminal) fn settle(stage: &mut Stage, pages: &mut [&mut Page]) {
    for _ in 0..10_000 {
        stage.goes_on();
        let mut is_quiet = true;
        for page in pages.iter_mut().filter(|page| page.is_here) {
            is_quiet &= page.up.is_empty();
            page.arrives(stage, usize::MAX);
            while page.reads_one(stage) {
                is_quiet = false;
            }
            page.gives_back();
        }
        if is_quiet && pages.iter().all(|page| page.up.is_empty()) {
            return;
        }
    }
    panic!("it never ends");
}
fn drawn(grid: Grid, format: SnapshotFormat, bytes: &[u8]) -> Vt {
    let size = size::of(grid);
    if format == SnapshotFormat::Ghostty {
        return Vt::of(bytes.to_vec(), size, Marks::default(), &look()).unwrap();
    }
    let mut vt = Vt::new(size, &look()).unwrap();
    for piece in bytes.chunks(64 << 10) {
        assert!(vt.feed(piece, Read::Again, Wall::at(1)).answers.is_empty());
    }
    vt
}
/// How two show the same. One that was drawn from text can lack rows above, and the screen behind the one that is shown.
#[track_caller]
fn assert_same(core: &Vt, page: &Page, what: &str) {
    let its = page.vt.as_ref().unwrap_or_else(|| panic!("{what}: it was shown nothing"));
    let same = |all: fn(&Terminal, usize) -> String, rows: usize| emulator::assert_lines(&all(core.terminal(), rows), &all(its.terminal(), rows), what);
    if page.formats.contains(&PictureFormat::Ghostty) {
        same(emulator::newest, core.terminal().total_rows().min(its.terminal().total_rows()).min(300));
    } else {
        same(emulator::shown, core.terminal().rows().into());
    }
}

// ---- what goes out

#[test]
fn a_viewer_is_told_of_its_terminal_and_gets_a_picture_and_then_what_follows() {
    let mut stage = Stage::new();
    stage.prints(1, b"before\r\n\x1b[3");
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB), Page::machine(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    stage.prints(1, b"1mred\r\n");
    settle(&mut stage, &mut pages.each_mut());
    for (who, page) in pages.iter().enumerate() {
        assert_same(&stage.screen(1).vt, page, &format!("viewer {who}"));
        assert_eq!(page.pictures, 1);
    }
    // It asks once more, on the same link: the older channel is over, and it goes on where it was.
    let before = pages[0].channel;
    pages[0].attaches();
    stage.prints(1, b"after");
    settle(&mut stage, &mut pages.each_mut());
    assert_same(&stage.screen(1).vt, &pages[0], "on a new channel");
    assert!(pages[0].channel != before && (pages[0].pictures, pages[0].went_on) == (1, 1));
}
#[test]
fn whoever_asks_for_what_there_isnt_is_told_so() {
    let mut stage = Stage::new();
    let who = stage.desk.browser();
    let mut exact = Page::new(who, TAB, &[PictureFormat::Ghostty]);
    let mut nowhere = Page::browser(&mut stage, 7);
    for (page, code) in [(&mut exact, ErrorCode::Unsupported), (&mut nowhere, ErrorCode::NotFound)] {
        page.attaches();
        page.settles(&mut stage);
        let [CoreMessage::TerminalGone(it)] = &page.heard[..] else { panic!("{:?}", page.heard) };
        assert_eq!((it.tab, it.refusal.code()), (page.tab, code));
    }
    // Only this machine's window reads the exact format, and it can ask for the other.
    exact.formats = vec![PictureFormat::Ghostty, PictureFormat::Vt];
    let who = stage.desk.window();
    let mut text = Page::new(who, TAB, &[PictureFormat::Vt]);
    for page in [&mut exact, &mut text] {
        page.attaches();
        page.arrives(&mut stage, usize::MAX);
        let mut format = None;
        while let Some(next) = stage.desk.takes(page.who.link) {
            if let Sending::Frame(bytes) = next
                && let Some((Frame::Snapshot { format: its, .. }, _)) = Frame::split(&bytes, FRAME_BYTES_MAX).unwrap()
            {
                format = Some(its);
            }
            stage.goes_on();
        }
        assert_eq!(format, Some(SnapshotFormat::Vt));
    }
}
#[test]
pub(crate) fn only_so_many_bytes_are_on_their_way() {
    let mut stage = Stage::new();
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    let began = page.read;
    stage.prints(1, &b"0123456789abcde\n".repeat(64 << 10));
    let reads_all = |stage: &mut Stage, page: &mut Page| while page.reads_one(stage) {};
    reads_all(&mut stage, &mut page);
    assert_eq!((page.read - began, page.owes as usize), (VIEWER_CREDIT as u64, VIEWER_CREDIT), "a picture costs nothing");
    page.says(OnChannel::Took(1000));
    page.arrives(&mut stage, 1);
    reads_all(&mut stage, &mut page);
    assert_eq!(page.read - began, VIEWER_CREDIT as u64 + 1000);
    // Whoever gives back more than it got has no more than that.
    page.owes = 0;
    page.says(OnChannel::Took(u32::MAX));
    page.arrives(&mut stage, 1);
    reads_all(&mut stage, &mut page);
    assert_eq!(page.read - began, 2 * VIEWER_CREDIT as u64 + 1000);
    page.settles(&mut stage);
    assert_same(&stage.screen(1).vt, &page, "at the end");
    assert_eq!(page.pictures, 1);
}
#[test]
pub(crate) fn a_picture_takes_the_place_of_too_much_that_waits() {
    for one_more in [false, true] {
        let mut stage = Stage::new();
        let mut page = Page::window(&mut stage, TAB);
        page.attaches();
        page.settles(&mut stage);
        for size in [VIEWER_CREDIT, VIEWER_BEHIND_MAX] {
            stage.prints(1, &b"0123456789abcde\n".repeat(size / 16));
            while page.reads_one(&mut stage) {}
        }
        if one_more {
            stage.prints(1, b"!");
        }
        while page.reads_one(&mut stage) {}
        stage.goes_on();
        assert!(!page.reads_one(&mut stage), "it is slow, and gets nothing until it has given back what it got");
        page.settles(&mut stage);
        assert_same(&stage.screen(1).vt, &page, "at the end");
        assert_eq!(page.pictures, 1 + usize::from(one_more));
    }
    // Sizes alone, and no output.
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    stage.prints(1, &[b'x'; VIEWER_CREDIT]);
    stage.prints(1, b"y");
    pages[1].gets_keyboard(true);
    for n in 0..3000 {
        pages[1].has_room_for(20 + n % 2, 10);
        pages[1].arrives(&mut stage, 2);
    }
    let sizes = stage.screen(1).tail.sizes.len();
    assert!(sizes * RESIZE_COUNTS <= VIEWER_BEHIND_MAX, "{sizes} sizes wait");
    settle(&mut stage, &mut pages.each_mut());
    assert_same(&stage.screen(1).vt, &pages[0], "after many sizes");
    assert_eq!(pages[0].pictures, 2);
}
#[test]
pub(crate) fn whoever_comes_back_in_time_goes_on_where_it_was() {
    for (missed, goes_on) in [(OUTPUT_KEPT_MAX, true), (OUTPUT_KEPT_MAX + 1, false)] {
        let mut stage = Stage::new();
        let mut page = Page::window(&mut stage, TAB);
        page.attaches();
        page.settles(&mut stage);
        stage.prints(1, b"seen");
        page.settles(&mut stage);
        page.loses_its_link(&mut stage);
        stage.prints(1, &vec![b'x'; missed]);
        page.comes_back(&mut stage);
        page.attaches();
        page.settles(&mut stage);
        assert_same(&stage.screen(1).vt, &page, "back");
        assert_eq!((page.pictures, page.went_on), if goes_on { (1, 1) } else { (2, 0) }, "{missed} bytes were missed");
    }
}
/// Nobody knows which of the sizes at its offset it has read. One more time the same is harmless, and two aren't: the cursor can
/// be in another row then.
#[test]
fn whoever_comes_back_where_two_sizes_came_gets_a_picture() {
    for (sizes, goes_on) in [(&[(27, 4)][..], true), (&[(27, 4), (40, 5)], false)] {
        let mut stage = Stage::new();
        let [mut sizing, mut other] = [Page::browser(&mut stage, TAB), Page::window(&mut stage, TAB)];
        sizing.attaches();
        other.attaches();
        settle(&mut stage, &mut [&mut sizing, &mut other]);
        sizing.gets_keyboard(true);
        stage.prints(1, "lines that are longer than the screen is wide\r\n".repeat(9).as_bytes());
        for (cols, rows) in sizes {
            sizing.has_room_for(*cols, *rows);
            settle(&mut stage, &mut [&mut sizing, &mut other]);
        }
        other.loses_its_link(&mut stage);
        other.comes_back(&mut stage);
        other.attaches();
        settle(&mut stage, &mut [&mut sizing, &mut other]);
        assert_same(&stage.screen(1).vt, &other, "back");
        assert_eq!(other.pictures, if goes_on { 1 } else { 2 }, "after {sizes:?}");
    }
}
/// What its picture lacks shows while it is away, or in the one that takes its place and never arrives.
#[test]
fn whoever_comes_back_with_a_picture_that_lacks_something_gets_another() {
    let torn = format!("{}\x1b[2;5r\x1b[5;1H\n\x1b[r\x1b[9;1H", "a line that is longer than the screen is wide, and goes on\r\n".repeat(9));
    enum Does {
        Has(u16),
        LeavesItsScreen,
    }
    use Does::{Has, LeavesItsScreen};
    let does = |stage: &mut Stage, here: &mut Page, all: &[Does]| {
        for it in all {
            match it {
                Has(cols) => here.has_room_for(*cols, 10),
                LeavesItsScreen => stage.prints(1, b"\x1b[?1049l"),
            }
            here.settles(stage);
        }
    };
    for (what, text, before, while_away, pictures) in [
        ("narrow", &*torn, &[][..], &[Has(21)][..], 2),
        ("narrow for a while", &torn, &[], &[Has(21), Has(40)], 2),
        ("narrow, and it wasn't told", &torn, &[Has(21)], &[], 2),
        ("the screen behind", "behind\x1b[?1049h\x1b[Hbefore", &[], &[LeavesItsScreen], 2),
        ("the screen behind, and it wasn't told", "behind\x1b[?1049h\x1b[Hbefore", &[LeavesItsScreen], &[], 2),
        ("nothing", "a line\r\n", &[], &[Has(21)], 1),
    ] {
        let mut stage = Stage::new();
        let [mut here, mut far] = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
        stage.prints(1, text.as_bytes());
        settle(&mut stage, &mut [&mut here, &mut far]);
        here.attaches();
        far.attaches();
        settle(&mut stage, &mut [&mut here, &mut far]);
        here.gets_keyboard(true);
        stage.prints(1, b"seen");
        settle(&mut stage, &mut [&mut here, &mut far]);
        does(&mut stage, &mut here, before);
        stage.goes_on();
        far.loses_its_link(&mut stage);
        does(&mut stage, &mut here, while_away);
        far.comes_back(&mut stage);
        far.attaches();
        settle(&mut stage, &mut [&mut here, &mut far]);
        assert_same(&stage.screen(1).vt, &far, what);
        assert_eq!(far.pictures, pictures, "{what}");
    }
}
#[test]
pub(crate) fn a_picture_that_cant_be_made_is_tried_again() {
    let mut stage = Stage::new();
    let mut page = Page::window(&mut stage, TAB);
    // A sequence that is too long for a picture in its middle, and its end.
    stage.prints(1, b"\x1b_G");
    stage.prints(1, &vec![b'A'; terminal::vt::CONTINUATION_MAX + 1]);
    page.attaches();
    page.arrives(&mut stage, 1);
    stage.goes_on();
    let mut pauses = vec![];
    for _ in 0..9 {
        let now = stage.desk.there.0.borrow().now;
        let at = stage.desk.model().terminal.work_at().expect("it is tried again").0.div_ceil(1_000_000);
        pauses.push(at - now);
        stage.desk.later(std::time::Duration::from_millis(at - now));
    }
    let doubled: Vec<u64> = (0..9).map(|n| (PICTURE_AGAIN.as_millis() as u64 * (1 << n)).min(PICTURE_AGAIN_MAX.as_millis() as u64)).collect();
    assert_eq!(pauses, doubled);
    page.reads_one(&mut stage);
    assert!(page.channel.is_some() && page.pictures == 0);
    stage.prints(1, b"\x1b\\there");
    stage.desk.later(PICTURE_AGAIN_MAX);
    page.settles(&mut stage);
    assert_same(&stage.screen(1).vt, &page, "once it is over");
}
#[test]
fn a_flood_lets_an_echo_through() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.shows(2, Some(2), false);
    let mut flood = Page::window(&mut stage, TAB);
    let mut echo = Page { who: flood.who.clone(), ..Page::new(stage.desk.browser(), 2, &[PictureFormat::Vt]) };
    // (both are on one link, so what comes is told apart by its channel)
    let link = flood.who.link;
    let reads = |stage: &mut Stage, flood: &mut Page, echo: &mut Page| -> Option<usize> {
        match stage.desk.takes(link)? {
            Sending::Frame(bytes) => {
                let (frame, _) = Frame::split(&bytes, FRAME_BYTES_MAX).unwrap().unwrap();
                flood.is_shown(frame);
                echo.is_shown(frame);
                Some(bytes.len())
            }
            Sending::Message(message) => {
                if let Ok(deckhand_protocol::message::FromCore::Message(CoreMessage::TerminalAttached(it))) = deckhand_protocol::message::read_core(&message) {
                    if it.tab == flood.tab { flood.is_told(it) } else { echo.is_told(it) }
                }
                Some(0)
            }
            Sending::Stream(..) => unreachable!(),
        }
    };
    flood.attaches();
    echo.attaches();
    for _ in 0..4 {
        flood.arrives(&mut stage, usize::MAX);
        echo.arrives(&mut stage, usize::MAX);
        stage.goes_on();
        while reads(&mut stage, &mut flood, &mut echo).is_some() {}
    }
    let mut worst = 0;
    for n in 0..20u8 {
        stage.prints(1, &b"0123456789abcde\n".repeat(64 << 10));
        let before = echo.read;
        stage.prints(2, &[b'a' + n]);
        let mut first = 0;
        while echo.read == before {
            first += reads(&mut stage, &mut flood, &mut echo).expect("the echo comes");
            flood.gives_back();
            flood.arrives(&mut stage, usize::MAX);
        }
        worst = worst.max(first);
    }
    let most = crate::limits::OUTBOX_FRAMES_BYTES_MAX + 2 * (CHUNK_BYTES_MAX as usize + HEADER_BYTES + 8);
    assert!(worst > 0 && worst <= most, "{worst} bytes came before an echo");
}

// ---- a tab and its terminal

#[test]
fn a_tab_takes_its_viewers_along_to_another_terminal() {
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    pages[0].gets_keyboard(true);
    pages[0].types(b"one");
    settle(&mut stage, &mut pages.each_mut());
    let (run, channel) = (pages[0].run.clone(), pages[0].channel.unwrap());

    // The next one asks for the keyboard's reports before anybody looks at it.
    stage.starts(2, Size { columns: 50, ..SIZE });
    stage.prints(2, b"\x1b[?1004hthe second");
    stage.shows(TAB, Some(2), false);
    // What was typed for the first one isn't for the second.
    pages[0].up.push_back(Up::OnChannel(channel, OnChannel::Typed { offset: 3, bytes: b"late"[..].into() }));
    settle(&mut stage, &mut pages.each_mut());
    pages.iter().for_each(|page| assert_same(&stage.screen(2).vt, page, "the second"));
    pages[0].types(b"two");
    settle(&mut stage, &mut pages.each_mut());
    stage.reads_input(1, usize::MAX);
    assert_eq!((stage.got(1), stage.got(2)), (b"one".to_vec(), b"\x1b[Itwo".to_vec()));
    assert_ne!(pages[0].run, run);

    // One that isn't there yet: they wait for it. And then the tab has none.
    stage.launches(3, SIZE);
    stage.shows(TAB, Some(3), false);
    settle(&mut stage, &mut pages.each_mut());
    assert!(pages[0].heard.is_empty());
    stage.begins(3, SIZE, None);
    stage.prints(3, b"the third");
    settle(&mut stage, &mut pages.each_mut());
    pages.iter().for_each(|page| assert_same(&stage.screen(3).vt, page, "the third"));
    // It is over, and its tab still there for a while.
    let third = stage.key(3);
    stage.desk.happens(|cx| terminal::ends(cx, third));
    pages[0].types(b"to nobody");
    settle(&mut stage, &mut pages.each_mut());
    stage.shows(TAB, None, false);
    settle(&mut stage, &mut pages.each_mut());
    for page in &pages {
        assert!(matches!(&page.heard[..], [CoreMessage::TerminalGone(it)] if it.refusal.code() == ErrorCode::Gone), "{:?}", page.heard);
    }
    assert!(stage.desk.model().terminal.viewers.iter().next().is_none());
}
#[test]
fn a_setup_is_for_everybodys_eyes_and_for_nobodys_hands_but_here() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.prints(2, b"\x1b[?1004hPassword: ");
    stage.shows(2, Some(2), true);
    let mut far = [Page::browser(&mut stage, 2), Page::machine(&mut stage, 2)];
    for page in &mut far {
        page.attaches();
        page.settles(&mut stage);
        page.gets_keyboard(true);
        page.has_room_for(20, 5);
        page.types(b"far");
        page.settles(&mut stage);
        assert_eq!(page.taken, 3, "it is taken, and thrown away");
        assert_same(&stage.screen(2).vt, page, "it is shown");
    }
    stage.reads_input(2, usize::MAX);
    assert_eq!((stage.got(2), stage.sizes(2)), (vec![], vec![]));
    let mut here = Page::window(&mut stage, 2);
    here.attaches();
    here.settles(&mut stage);
    here.gets_keyboard(true);
    here.has_room_for(30, 8);
    here.types(b"near");
    here.settles(&mut stage);
    // The same browser types in another tab.
    let mut other = Page::new(far[0].who.clone(), TAB, &[PictureFormat::Vt]);
    other.attaches();
    other.arrives(&mut stage, 1);
    while other.run.is_none() {
        assert!(other.reads_one(&mut stage));
    }
    other.types(b"elsewhere");
    other.arrives(&mut stage, 1);
    stage.reads_input(2, usize::MAX);
    assert_eq!((stage.got(1), stage.got(2)), (b"elsewhere".to_vec(), b"\x1b[Inear".to_vec()));
    assert_eq!(stage.sizes(2).iter().map(|size| size.columns).collect::<Vec<_>>(), [30]);
}
/// The program hears that it has the keyboard, and that nobody has it there any more, and nothing between.
#[test]
fn a_program_that_asked_hears_of_the_keyboard() {
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    let mut focus = |stage: &mut Stage, who: usize, has: bool| {
        pages[who].gets_keyboard(has);
        pages[who].settles(stage);
        stage.reads_input(1, usize::MAX);
        String::from_utf8(stage.got(1)).unwrap()
    };
    focus(&mut stage, 0, true);
    assert_eq!(focus(&mut stage, 0, false), "", "it didn't ask");
    stage.prints(1, b"\x1b[?1004h");
    assert_eq!(focus(&mut stage, 0, true), "\x1b[I");
    assert_eq!(focus(&mut stage, 1, true), "\x1b[I");
    assert_eq!(focus(&mut stage, 0, false), "\x1b[I", "the other one still has it");
    pages[1].loses_its_link(&mut stage);
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"\x1b[I\x1b[O");
}

// ---- Deckhand types itself

/// Whoever types for the user in E4 and W4-A, in short: into the program's input, and then it says so.
fn types_for_somebody(cx: &mut Cx<'_>, child: ChildKey, text: &[u8]) {
    assert!(cx.model.terminal.screens.get_mut(&child).unwrap().typing.puts(text));
    typing::send(cx, child);
    terminal::scrolls_down(cx, child);
}
#[test]
fn a_terminal_goes_down_when_deckhand_types_there_and_not_when_a_viewer_does() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.shows(2, Some(2), false);
    let mut its = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB), Page::machine(&mut stage, TAB)];
    let mut other = Page::browser(&mut stage, 2);
    let mut gone = Page::browser(&mut stage, TAB);
    let [a, b, c] = &mut its;
    let mut all = [a, b, c, &mut other, &mut gone];
    all.iter_mut().for_each(|page| page.attaches());
    settle(&mut stage, &mut all);
    gone.detaches();
    its[0].types(b"by a viewer ");
    let [a, b, c] = &mut its;
    settle(&mut stage, &mut [a, b, c, &mut other, &mut gone]);
    assert!(its.iter().all(|page| page.heard.is_empty()), "a viewer that types goes down by itself, and the others stay: {:?}", its.map(|page| page.heard));

    let child = stage.key(1);
    stage.desk.happens(|cx| types_for_somebody(cx, child, b"by Deckhand"));
    let [a, b, c] = &mut its;
    settle(&mut stage, &mut [a, b, c, &mut other, &mut gone]);
    for page in &its {
        assert_eq!(page.heard, [CoreMessage::TerminalScroll(TerminalScroll { tab: tab(TAB) })]);
    }
    assert!(other.heard.is_empty() && gone.heard.is_empty(), "it is for whoever looks at that tab");
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"by a viewer by Deckhand");
}
