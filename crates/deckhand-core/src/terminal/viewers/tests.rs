//! Clients that look at a terminal, each with an emulator of its own that knows only what it is sent, and a program that reads
//! what they type. They speak as the protocol has it, over links that can be lost, and the core's part is the whole engine.

use std::collections::{BTreeMap, VecDeque};

use deckhand_holder_wire::launch::Role;
use deckhand_protocol::{
    caller::Placement,
    error::ErrorCode,
    frame::{Grid, HEADER_BYTES, SnapshotFormat},
    limits::{CHUNK_BYTES_MAX, FRAME_BYTES_MAX},
    message::{ClientMessage, FromCore, PictureFormat, read_core},
    text::Wall,
};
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
    launch,
    limits::{OUTPUT_KEPT_MAX, PICTURE_AGAIN, PICTURE_AGAIN_MAX},
    probe,
    terminal::{
        self,
        look::Look,
        marks::Marks,
        tail::MARK_COUNTS,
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
        let child = self.key(n);
        let record = self.desk.there.0.borrow_mut().holder.record(child);
        self.desk.happens(|cx| terminal::begins(cx, child, Vt::new(size, &look()).unwrap(), 0, &record, starts));
    }
    /// Its screen is made anew, as after a crash, from as much of the output.
    fn makes_anew(&mut self, n: u64) {
        let child = self.key(n);
        let (record, screen) = (self.desk.there.0.borrow_mut().holder.record(child), self.screen(n));
        let (size, offset) = (screen.vt.size(), screen.tail.end().offset);
        self.desk.happens(|cx| terminal::begins(cx, child, Vt::new(size, &look()).unwrap(), offset, &record, None));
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
    /// The number that it asked with last.
    asked: u64,
    pub(in crate::terminal) channel: Option<Channel>,
    run: Option<String>,
    pub(in crate::terminal) vt: Option<Vt>,
    /// So much of the output it has read, and so much of that it hasn't given back.
    read: u64,
    owes: u32,
    pub(in crate::terminal) fits: Option<Grid>,
    has_keyboard: bool,
    /// All that it typed for this run, and which of it the terminal said by itself.
    pub(in crate::terminal) typed: Vec<u8>,
    by_user: Vec<bool>,
    /// How much of it the core has taken, how often it has refused something, and whether it takes anything.
    pub(in crate::terminal) taken: usize,
    refused: u64,
    pub(in crate::terminal) takes: bool,
    /// Of what it typed: what was refused, and what it had no word of when it forgot its terminal.
    is_refused: Vec<u8>,
    unknown: Vec<u8>,
    /// What came that isn't about the output.
    pub(in crate::terminal) heard: Vec<CoreMessage>,
    /// How often it was sent a picture, and how often it went on without one.
    pub(in crate::terminal) pictures: usize,
    went_on: usize,
    /// How much it had read each time that it was told to go down.
    scrolls: Vec<u64>,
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
            by_user: vec![],
            taken: 0,
            refused: 0,
            takes: false,
            is_refused: vec![],
            unknown: vec![],
            heard: vec![],
            pictures: 0,
            went_on: 0,
            scrolls: vec![],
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
        let count = |n| Count::new(n).unwrap();
        let have = self.run.clone().filter(|_| self.vt.is_some()).map(|run| TerminalPlace { run, offset: count(self.read), refused: count(self.refused) });
        (self.wants, self.asked, self.channel) = (true, self.asked + 1, None);
        self.up.push_back(Up::Message(Box::new(ClientMessage::TerminalAttach(TerminalAttach { tab: self.tab, attach: count(self.asked), formats: self.formats.clone(), have }))));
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
        self.puts(text, true);
    }
    /// Its terminal says it by itself: the mouse moved.
    pub(in crate::terminal) fn reports(&mut self, text: &[u8]) {
        self.puts(text, false);
    }
    fn puts(&mut self, text: &[u8], by_user: bool) {
        let from = self.typed.len();
        self.typed.extend_from_slice(text);
        self.by_user.resize(self.typed.len(), by_user);
        self.sends_from(from);
    }
    /// All that it typed from there on, each as what it was.
    fn sends_from(&mut self, mut from: usize) {
        while from < self.typed.len() {
            let by_user = self.by_user[from];
            let count = self.by_user[from..].iter().take(CHUNK_BYTES_MAX as usize).take_while(|it| **it == by_user).count();
            self.says(OnChannel::Typed { by_user, offset: from as u64, bytes: self.typed[from..from + count].into() });
            from += count;
        }
    }
    fn drops_from(&mut self, from: usize) -> Vec<u8> {
        self.by_user.truncate(from);
        self.typed.split_off(from)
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
    /// The page is loaded anew, or shows another terminal, and has nothing of before.
    pub(in crate::terminal) fn forgets(&mut self) {
        let unknown = self.drops_from(self.taken);
        self.unknown.extend(unknown);
        (self.run, self.vt, self.read, self.owes, self.taken, self.refused) = (None, None, 0, 0, 0, 0);
        self.drops_from(0);
    }

    // ---- its link
    /// So much of what it sent arrives.
    pub(in crate::terminal) fn arrives(&mut self, stage: &mut Stage, most: usize) {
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
        reads_one(stage, self.who.link, &mut [self]).is_some()
    }
    fn is_told_of(&mut self, message: CoreMessage) {
        match message {
            CoreMessage::TerminalAttached(it) => self.is_told(it),
            CoreMessage::TerminalGone(it) if !self.is_meant(&it.to) => {}
            CoreMessage::TerminalGone(it) => {
                (self.wants, self.channel) = (false, None);
                self.heard.push(CoreMessage::TerminalGone(it));
            }
            CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_) => {}
            other => self.heard.push(other),
        }
    }
    fn is_meant(&self, to: &TerminalTo) -> bool {
        self.wants
            && match to {
                TerminalTo::Attach(attach) => attach.get() == self.asked,
                TerminalTo::Channel(channel) => Some(*channel) == self.channel,
            }
    }
    fn is_told(&mut self, it: TerminalAttached) {
        assert_eq!(it.tab, self.tab);
        if self.is_meant(&it.to) {
            self.channel = Some(it.channel);
            (self.owes, self.takes) = (0, it.takes);
            let input = it.input.get() as usize;
            if self.run.as_deref() == Some(&*it.run) {
                assert!(self.taken <= input && input <= self.typed.len(), "nothing that it was told is taken back");
                self.went_on += usize::from(it.output.get() == self.read);
                self.taken = input;
                if it.refused.get() > self.refused || !it.takes {
                    let gone = self.drops_from(input);
                    self.is_refused.extend(gone);
                } else {
                    // the core has never heard of it
                    self.sends_from(input);
                }
            } else {
                assert_eq!((input, it.refused.get()), (0, 0), "it has typed nothing for this one");
                self.forgets();
                self.run = Some(it.run);
            }
            self.refused = it.refused.get();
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
            Frame::Scroll { channel, offset } if is_its(channel) => {
                assert_eq!(offset, self.read, "it has its place, too");
                self.scrolls.push(offset);
            }
            Frame::Snapshot { .. } | Frame::Data { .. } | Frame::Resize { .. } | Frame::Scroll { .. } | Frame::Credit { .. } => {}
            other => panic!("{other:?}"),
        }
    }
    /// Its link is lost, with all that was on it, both ways.
    pub(in crate::terminal) fn loses_its_link(&mut self, stage: &mut Stage) {
        if std::mem::replace(&mut self.is_here, false) {
            self.up.clear();
            // (one of its pages says it for all)
            if stage.desk.there.0.borrow().links.contains_key(&self.who.link) {
                stage.desk.turn(Event::Closed { link: self.who.link, by_them: true });
            }
            (self.wants, self.channel) = (false, None);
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
/// The next thing on a link, for whichever of these pages of its client it is. How many bytes of a terminal it was.
fn reads_one(stage: &mut Stage, link: LinkId, pages: &mut [&mut Page]) -> Option<usize> {
    match stage.desk.takes(link)? {
        Sending::Message(message) => {
            let Ok(FromCore::Message(message)) = read_core(&message) else { panic!("it isn't one") };
            let of = match &message {
                CoreMessage::TerminalAttached(it) => Some(it.tab),
                CoreMessage::TerminalGone(it) => Some(it.tab),
                _ => None,
            };
            let mut its = pages.iter_mut().filter(|page| page.who.link == link && of.is_none_or(|tab| tab == page.tab));
            its.next().expect("it is for one of them").is_told_of(message);
            Some(0)
        }
        Sending::Frame(bytes) => {
            let (frame, length) = Frame::split(&bytes, FRAME_BYTES_MAX).unwrap().unwrap();
            assert_eq!(length, bytes.len(), "one frame at a time");
            // (its channel says whose it is)
            pages.iter_mut().filter(|page| page.who.link == link).for_each(|page| page.is_shown(frame));
            Some(length)
        }
        Sending::Stream(..) => panic!("nobody asked for that"),
    }
}
/// The same for several, and the program reads all that is typed.
pub(in crate::terminal) fn settle(stage: &mut Stage, pages: &mut [&mut Page]) {
    for _ in 0..1000 {
        stage.goes_on();
        let mut is_quiet = true;
        for at in 0..pages.len() {
            if !pages[at].is_here {
                continue;
            }
            is_quiet &= pages[at].up.is_empty();
            pages[at].arrives(stage, usize::MAX);
            while reads_one(stage, pages[at].who.link, pages).is_some() {
                is_quiet = false;
            }
            pages.iter_mut().for_each(|page| page.gives_back());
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
pub(in crate::terminal) fn assert_same(core: &Vt, page: &Page, what: &str) {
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
    let sizes = stage.screen(1).tail.marks();
    assert!(sizes * MARK_COUNTS <= VIEWER_BEHIND_MAX, "{sizes} sizes wait");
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
/// Its new link takes the place of the old one, which nobody has missed yet. So its name is free, and it goes on under it.
#[test]
fn a_client_on_a_second_link_goes_on_where_it_was() {
    let mut stage = Stage::new();
    let mut page = Page::browser(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    let (old, run) = (page.who.link, page.run.clone());
    stage.desk.comes_back(&mut page.who);
    page.attaches();
    page.types(b"k");
    page.settles(&mut stage);
    assert_eq!((page.who.link == old, page.run == run, page.pictures, page.went_on), (false, true, 1, 1));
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
    let mut echo = Page::new(flood.who.clone(), 2, &[PictureFormat::Vt]);
    // (both are on one link, so what comes is told apart by its channel)
    let reads = |stage: &mut Stage, flood: &mut Page, echo: &mut Page| reads_one(stage, flood.who.link, &mut [flood, echo]);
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
        while reads(&mut stage, &mut flood, &mut echo).is_some() {
            flood.gives_back();
            flood.arrives(&mut stage, usize::MAX);
        }
    }
    let most = crate::limits::OUTBOX_FRAMES_BYTES_MAX + 2 * (CHUNK_BYTES_MAX as usize + HEADER_BYTES + 8);
    assert!(worst > 0 && worst <= most, "{worst} bytes came before an echo");
}

/// Whoever reads nothing and types on, or gives its terminal another size again and again, is owed the last word on each, and
/// not a thousand frames.
#[test]
fn a_link_that_is_full_is_sent_nothing_and_then_all_at_once() {
    let mut stage = Stage::new();
    stage.shows(TAB, Some(1), true);
    let mut page = Page::browser(&mut stage, TAB);
    let mut here = Page::window(&mut stage, TAB);
    let limit = crate::limits::OUTBOX_FRAMES_BYTES_MAX;
    for typist in [&mut page, &mut here] {
        typist.attaches();
        typist.settles(&mut stage);
        for _ in 0..2 {
            stage.prints(1, &vec![b'\r'; limit / 2 - HEADER_BYTES - 8]);
        }
        let link = typist.who.link;
        assert!(!stage.desk.there.0.borrow().links[&link].flows(0));
        typist.gets_keyboard(true);
        for n in 0..100 {
            typist.types(b"x");
            typist.has_room_for(20 + n % 2, 10);
            typist.arrives(&mut stage, 3);
        }
        let (mut bytes, mut credits) = (0, 0);
        {
            let mut world = stage.desk.there.0.borrow_mut();
            assert!(!world.dropped.contains(&link));
            let outbox = world.links.get_mut(&link).unwrap();
            while let crate::engine::outbox::Next::Send(what) = outbox.take() {
                let Sending::Frame(frame) = what else { continue };
                bytes += frame.len();
                typist.is_shown(Frame::split(&frame, FRAME_BYTES_MAX).unwrap().unwrap().0);
            }
        }
        assert_eq!(bytes, limit, "that was there before");
        stage.desk.turn(Event::Flows { link });
        while let Some(next) = stage.desk.takes(link) {
            let Sending::Frame(frame) = next else { continue };
            let frame = Frame::split(&frame, FRAME_BYTES_MAX).unwrap().unwrap().0;
            credits += usize::from(matches!(frame, Frame::Credit { .. }));
            typist.is_shown(frame);
        }
        typist.settles(&mut stage);
        assert_same(&stage.screen(1).vt, typist, "at the end");
        assert_eq!((typist.taken, credits), if typist.takes { (100, 1) } else { (0, 0) });
    }
}
#[test]
fn a_flood_lets_a_new_terminal_get_its_first_picture() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.shows(2, Some(2), false);
    let mut flood = Page::window(&mut stage, TAB);
    flood.attaches();
    flood.settles(&mut stage);
    let mut other = Page::new(flood.who.clone(), 2, &[PictureFormat::Vt]);
    let piece = vec![b'\r'; CHUNK_BYTES_MAX as usize];
    (0..4).for_each(|_| stage.prints(1, &piece));
    other.attaches();
    other.arrives(&mut stage, 1);
    stage.goes_on();
    let mut before = 0;
    while other.pictures == 0 {
        let bytes = reads_one(&mut stage, flood.who.link, &mut [&mut flood, &mut other]).expect("the flood is still going");
        if bytes > 0 {
            flood.gives_back();
            flood.arrives(&mut stage, usize::MAX);
            stage.prints(1, &piece);
            before += 1;
        }
        stage.goes_on();
        assert!(before <= 4, "the flood never leaves room for it");
    }
    assert_same(&stage.screen(2).vt, &other, "the second terminal");
}

/// The room on their link is kept for a picture, and the one who needs it leaves before it is made.
#[test]
fn whoever_leaves_holds_nobody_up() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.shows(2, Some(2), false);
    let mut stays = Page::window(&mut stage, TAB);
    stays.attaches();
    stays.settles(&mut stage);
    let mut leaves = Page::new(stays.who.clone(), 2, &[PictureFormat::Vt]);
    leaves.attaches();
    leaves.arrives(&mut stage, 1);
    stage.prints(1, b"waits for its turn");
    assert!(!reads_one(&mut stage, stays.who.link, &mut [&mut stays, &mut leaves]).is_some_and(|bytes| bytes > 0), "it is the other's turn");
    leaves.detaches();
    leaves.arrives(&mut stage, 1);
    while reads_one(&mut stage, stays.who.link, &mut [&mut stays, &mut leaves]).is_some() {}
    assert_eq!((stays.read, leaves.pictures), (18, 0));
}

// ---- pictures

/// However often somebody asks, and whoever does.
#[test]
fn asking_again_does_not_retry_an_unchanged_failed_picture_at_once() {
    let mut stage = Stage::new();
    stage.prints(1, b"\x1b_G");
    stage.prints(1, &vec![b'A'; terminal::vt::CONTINUATION_MAX + 1]);
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.arrives(&mut stage, 1);
    stage.goes_on();
    let at = |stage: &Stage| stage.desk.model().terminal.work_at().unwrap();
    let retry = at(&stage);
    assert!(retry.0 > stage.desk.there.0.borrow().now * 1_000_000);
    page.attaches();
    page.arrives(&mut stage, 1);
    assert!(at(&stage) >= retry, "the same picture was already tried");
}
/// A picture is made as soon as there can be one, and by the core's clock it takes so many ms. How long it took by ours.
fn makes_one(stage: &mut Stage, takes: u64) -> std::time::Duration {
    let (there, mut took) = (stage.desk.there.clone(), std::time::Duration::ZERO);
    if let Some(at) = stage.desk.model().terminal.work_at() {
        let now = &mut there.0.borrow_mut().now;
        *now = at.0.div_ceil(1_000_000).max(*now);
    }
    stage.desk.happens(|cx| {
        there.0.borrow_mut().ticks = takes;
        let began = std::time::Instant::now();
        goes_on(cx);
        took = began.elapsed();
        there.0.borrow_mut().ticks = 0;
    });
    took
}
/// After one that took so long there is none for as long again, whoever wants it. What is printed goes on meanwhile.
#[test]
fn pictures_take_half_of_the_time_at_most() {
    const TAKES: u64 = 40;
    let mut stage = Stage::new();
    let mut pages: Vec<_> = (1..=4)
        .map(|n| {
            if n > 1 {
                stage.starts(n, SIZE);
                stage.shows(n, Some(n), false);
            }
            Page::browser(&mut stage, n)
        })
        .collect();
    for page in &mut pages {
        page.attaches();
        page.arrives(&mut stage, 1);
    }
    let now = |stage: &Stage| stage.desk.there.0.borrow().now;
    let mut last = 0;
    for n in 0..pages.len() {
        let at = stage.desk.model().terminal.work_at().expect("somebody waits").0.div_ceil(1_000_000);
        if n > 0 {
            assert!(at >= last + TAKES, "it rests from {last} until {at}");
            stage.prints(1, b"meanwhile ");
            while pages[0].reads_one(&mut stage) {}
            assert_eq!(pages[0].read, 10 * n as u64);
        }
        makes_one(&mut stage, TAKES);
        last = now(&stage);
        for page in &mut pages {
            while page.reads_one(&mut stage) {}
        }
        assert_eq!(pages.iter().map(|page| page.pictures).sum::<usize>(), n + 1, "one a turn");
    }
    assert!(pages.iter().all(|page| page.pictures == 1));
}
/// `cargo test --release -p deckhand-core --lib -- --ignored --nocapture what_thirty_tabs_cost`
#[test]
#[ignore = "it measures"]
fn what_thirty_tabs_cost() {
    const TABS: u64 = 30;
    let size = Size { columns: 200, rows: 50, width: 1800, height: 900 };
    let text: String = (0..5000).map(|n| format!("\x1b[1mtest\x1b[0m a_crate::{}::whatever_there_is_{n} ... \x1b[32mok\x1b[0m\r\n", "module::".repeat(n % 9))).collect();
    type Opens = fn(&mut Stage, u64) -> Page;
    let opens: [(&str, Opens); 3] = [("this machine's window", Page::window), ("a browser", Page::browser), ("another machine", Page::machine)];
    for (who, opens) in opens {
        let mut stage = Stage::new();
        let first = opens(&mut stage, 1);
        let mut pages: Vec<_> = (1..=TABS)
            .map(|n| {
                stage.starts(100 + n, size);
                stage.prints(100 + n, text.as_bytes());
                stage.shows(n, Some(100 + n), false);
                Page::new(first.who.clone(), n, &first.formats)
            })
            .collect();
        for page in &mut pages {
            page.attaches();
            page.arrives(&mut stage, 1);
        }
        let mut times = vec![];
        while pages.iter().any(|page| page.pictures == 0) {
            times.push(makes_one(&mut stage, 1));
            while reads_one(&mut stage, first.who.link, &mut pages.iter_mut().collect::<Vec<_>>()).is_some() {}
        }
        // (after each the core has as long for everything else)
        let all = 2 * times.iter().sum::<std::time::Duration>();
        println!("{who}: {TABS} tabs in {all:?}, the slowest picture {:?}", times.iter().max().unwrap());
    }
}
/// Two that are fed the same: both let the oldest rows go a page of memory at a time, and never many more than the other.
fn keeps_the_same_scrollback(thousands: usize, most: usize) {
    let mut stage = Stage::new();
    let mut page = Page::window(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    let child = stage.key(1);
    stage.desk.happens(|cx| cx.model.terminal.screens.get_mut(&child).unwrap().vt.keeps(most));
    page.vt.as_mut().unwrap().keeps(most);
    for block in 0..thousands {
        let lines: String = (block * 1000..(block + 1) * 1000).map(|n| format!("\x1b[3{}m{n:06}\x1b[0m some text\r\n", n % 8)).collect();
        stage.prints(1, lines.as_bytes());
        page.settles(&mut stage);
    }
    let core = stage.screen(1).vt.terminal();
    let copy = page.vt.as_ref().unwrap().terminal();
    assert_eq!(page.pictures, 1);
    assert!(core.scrollback_rows() < thousands * 1000, "the oldest went");
    assert!(core.scrollback_rows().abs_diff(copy.scrollback_rows()) <= 1000);
    emulator::assert_lines(&emulator::newest(core, 2000), &emulator::newest(copy, 2000), "past the scrollback limit");
}
#[test]
fn a_live_window_keeps_the_same_scrollback_to_within_a_page() {
    keeps_the_same_scrollback(40, terminal::vt::SCROLLBACK_MAX / 10);
}
#[test]
#[ignore = "with all of the memory that there is for it: a minute in a debug build"]
fn a_live_window_keeps_the_same_scrollback_of_400_000_lines() {
    keeps_the_same_scrollback(400, terminal::vt::SCROLLBACK_MAX);
}

// ---- a tab and its terminal

/// What nobody asked for names the channel that it ends, so it isn't taken for the answer to what was asked meanwhile.
#[test]
fn an_old_gone_is_not_the_answer_to_a_new_attach() {
    for detaches in [false, true] {
        let mut stage = Stage::new();
        let mut page = Page::browser(&mut stage, TAB);
        page.attaches();
        page.settles(&mut stage);
        stage.starts(2, SIZE);
        stage.prints(2, b"the new terminal");
        stage.shows(TAB, None, false);
        stage.shows(TAB, Some(2), false);
        // The old one is on the link, but the page hasn't read it yet.
        if detaches {
            page.detaches();
        }
        page.attaches();
        page.settles(&mut stage);
        assert!(page.wants && page.channel.is_some() && page.heard.is_empty());
        assert_same(&stage.screen(2).vt, &page, "the new terminal");
    }
}
/// As after a crash, when a core makes the screen anew from what is left: whoever looks keeps on typing where they were.
#[test]
fn a_rebuilt_screen_of_the_same_child_replaces_the_old_picture() {
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    pages[0].has_room_for(40, 10);
    pages[0].types(b"before ");
    settle(&mut stage, &mut pages.each_mut());
    stage.prints(1, b"old");
    settle(&mut stage, &mut pages.each_mut());
    pages[2].loses_its_link(&mut stage);
    pages[0].types(b"and ");
    let decides = stage.screen(1).decides.clone();
    // (it has read as much of the output as the one before, so nobody can tell them apart by that)
    stage.makes_anew(1);
    stage.prints(1, b"rebuilt");
    pages[2].comes_back(&mut stage);
    pages[2].attaches();
    settle(&mut stage, &mut pages.each_mut());
    for page in &pages {
        assert_same(&stage.screen(1).vt, page, "rebuilt");
        assert_eq!((page.pictures, page.scrolls.len()), (2, 0));
    }
    // One gets the next picture sent, and loses its link before it has that. What it still has is of no use.
    stage.makes_anew(1);
    stage.goes_on();
    pages[1].loses_its_link(&mut stage);
    pages[1].comes_back(&mut stage);
    pages[1].attaches();
    settle(&mut stage, &mut pages.each_mut());
    assert_same(&stage.screen(1).vt, &pages[1], "rebuilt once more");
    pages[0].types(b"after");
    settle(&mut stage, &mut pages.each_mut());
    stage.reads_input(1, usize::MAX);
    assert_eq!((stage.got(1), pages[0].taken), (b"before and after".to_vec(), 16));
    assert_eq!(stage.screen(1).decides, decides);
}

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
    pages[0].up.push_back(Up::OnChannel(channel, OnChannel::Typed { by_user: true, offset: 3, bytes: b"late"[..].into() }));
    settle(&mut stage, &mut pages.each_mut());
    pages.iter().for_each(|page| assert_same(&stage.screen(2).vt, page, "the second"));
    pages[0].types(b"two");
    settle(&mut stage, &mut pages.each_mut());
    stage.reads_input(1, usize::MAX);
    assert_eq!((stage.got(1), stage.got(2)), (b"one".to_vec(), b"\x1b[Itwo".to_vec()));
    assert_ne!(pages[0].run, run);

    // For a moment it shows none, just as the mouse moves. That is no hole in what is typed after it, and nobody has the keyboard
    // there meanwhile.
    let second = stage.key(2);
    stage.desk.does(|cx| terminal::shows(cx, tab(TAB), None, false));
    pages[0].reports(b"\x1b[<65;3;4M");
    pages[0].arrives(&mut stage, 1);
    stage.desk.does(|cx| terminal::shows(cx, tab(TAB), Some(second), false));
    settle(&mut stage, &mut pages.each_mut());
    pages[0].types(b"three");
    settle(&mut stage, &mut pages.each_mut());
    stage.reads_input(2, usize::MAX);
    assert_eq!((stage.got(2), pages[0].heard.len()), (b"\x1b[Itwo\x1b[O\x1b[Ithree".to_vec(), 0));

    // One that isn't there yet: they wait for it. And then the tab has none.
    stage.launches(3, SIZE);
    stage.shows(TAB, Some(3), false);
    settle(&mut stage, &mut pages.each_mut());
    assert!(pages[0].heard.is_empty());
    stage.begins(3, SIZE, None);
    stage.prints(3, b"the third");
    settle(&mut stage, &mut pages.each_mut());
    pages.iter().for_each(|page| assert_same(&stage.screen(3).vt, page, "the third"));
    stage.shows(TAB, None, false);
    settle(&mut stage, &mut pages.each_mut());
    for page in &pages {
        assert!(matches!(&page.heard[..], [CoreMessage::TerminalGone(it)] if it.refusal.code() == ErrorCode::Gone), "{:?}", page.heard);
    }
    assert!(stage.desk.model().terminal.viewers.iter().next().is_none());
}
/// That is the last thing that is said of a child, whether or not its tab knows it already.
#[test]
fn nobody_looks_at_what_isnt_there_any_more() {
    let mut stage = Stage::new();
    let mut pages = [Page::window(&mut stage, TAB), Page::browser(&mut stage, TAB)];
    pages.iter_mut().for_each(Page::attaches);
    settle(&mut stage, &mut pages.each_mut());
    let child = stage.key(1);
    stage.desk.happens(|cx| terminal::ends(cx, child));
    let mut late = Page::browser(&mut stage, TAB);
    late.attaches();
    pages[0].types(b"to nobody");
    settle(&mut stage, &mut pages.each_mut());
    late.settles(&mut stage);
    for (page, code) in [(&pages[0], ErrorCode::Gone), (&pages[1], ErrorCode::Gone), (&late, ErrorCode::NotFound)] {
        assert!(matches!(&page.heard[..], [CoreMessage::TerminalGone(it)] if it.refusal.code() == code), "{:?}", page.heard);
    }
    assert!(stage.desk.model().terminal.viewers.iter().next().is_none() && stage.got(1).is_empty());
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
        assert!(!page.takes && page.taken == 0, "it knows that it only looks");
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

/// The one that it left hears it: it can still be shown elsewhere.
#[test]
fn a_focused_tab_leaves_the_old_child_without_the_keyboard() {
    let mut stage = Stage::new();
    stage.shows(2, Some(1), false);
    stage.starts(2, SIZE);
    stage.prints(1, b"\x1b[?1004h");
    let mut page = Page::window(&mut stage, TAB);
    let mut other = Page::browser(&mut stage, 2);
    page.attaches();
    other.attaches();
    settle(&mut stage, &mut [&mut page, &mut other]);
    page.gets_keyboard(true);
    settle(&mut stage, &mut [&mut page, &mut other]);
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"\x1b[I");
    stage.shows(TAB, Some(2), false);
    settle(&mut stage, &mut [&mut page, &mut other]);
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"\x1b[I\x1b[O");
    assert_same(&stage.screen(1).vt, &other, "still showing the old child");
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
    assert!(its.iter().all(|page| page.scrolls.is_empty()), "a viewer that types goes down by itself, and the others stay");

    // It has its place among the bytes: behind what was printed before.
    let child = stage.key(1);
    stage.desk.happens(|cx| {
        terminal::prints(cx, child, b"before", Read::First, Wall::at(1));
        types_for_somebody(cx, child, b"by Deckhand");
        terminal::prints(cx, child, b"after", Read::First, Wall::at(1));
        terminal::shows_new(cx, child);
    });
    let [a, b, c] = &mut its;
    settle(&mut stage, &mut [a, b, c, &mut other, &mut gone]);
    assert!(its.iter().all(|page| page.scrolls == [6] && page.read == 11));
    assert!(other.scrolls.is_empty() && gone.scrolls.is_empty(), "it is for whoever looks at that terminal");
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"by a viewer by Deckhand");
}

#[test]
fn attaching_with_an_active_run_does_not_crash_or_steal_it() {
    let mut stage = Stage::new();
    let mut pages: Vec<_> = (0..=crate::limits::TYPISTS_MAX).map(|_| Page::browser(&mut stage, TAB)).collect();
    for page in &mut pages {
        page.attaches();
        page.settles(&mut stage);
    }
    let run = pages[0].run.clone().unwrap();
    let mut other = Page::browser(&mut stage, TAB);
    other.run = Some(run.clone());
    other.vt = Some(Vt::new(SIZE, &look()).unwrap());
    other.attaches();
    other.settles(&mut stage);
    assert_ne!(other.run.as_deref(), Some(run.as_str()));
    assert_same(&stage.screen(1).vt, &other, "the newcomer");
    pages[0].types(b"still mine");
    pages[0].settles(&mut stage);
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"still mine");
}

#[test]
fn a_channel_switch_in_goes_on_does_not_overtake_frames_of_the_old_channel() {
    let mut stage = Stage::new();
    stage.starts(2, SIZE);
    stage.shows(2, Some(2), true);
    let mut first = Page::browser(&mut stage, TAB);
    let mut second = Page::new(first.who.clone(), 2, &[PictureFormat::Vt]);
    first.attaches();
    first.settles(&mut stage);
    second.attaches();
    second.settles(&mut stage);
    stage.makes_anew(1);
    stage.prints(2, b"lost!");
    let child2 = stage.key(2);
    stage.desk.does(|cx| terminal::shows(cx, tab(TAB), None, false));
    stage.desk.does(|cx| terminal::shows(cx, tab(2), Some(child2), false));
    stage.goes_on();
    stage.prints(2, b"after");
    settle(&mut stage, &mut [&mut first, &mut second]);
    assert_same(&stage.screen(2).vt, &second, "second kept every byte");
}

#[test]
fn restricting_a_tab_to_here_takes_focus_and_typing_from_a_browser() {
    let mut stage = Stage::new();
    stage.prints(1, b"\x1b[?1004h");
    let mut page = Page::browser(&mut stage, TAB);
    page.attaches();
    page.settles(&mut stage);
    page.gets_keyboard(true);
    page.settles(&mut stage);
    stage.reads_input(1, usize::MAX);
    assert_eq!(stage.got(1), b"\x1b[I");
    stage.shows(TAB, Some(1), true);
    page.settles(&mut stage);
    stage.reads_input(1, usize::MAX);
    assert!(!page.takes);
    assert_eq!(stage.got(1), b"\x1b[I\x1b[O");
}
