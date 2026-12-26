//! Terminals, played: the stand-in has none yet. This one has the core's side of promise 10, as far as a window meets it, and its
//! program writes down what it was typed.

use deckhand_protocol::{
    frame::{Channel, Frame, Grid, SnapshotFormat},
    id::TabId,
};
use deckhand_session::{InTerminal, LinkIs, News};
use proptest::prelude::*;
use serde_json::{Value, json};

use crate::rig::{Listens, Peer, Said, Window};

const GRID: Grid = Grid { cols: 80, rows: 24, width: 0, height: 0 };

/// The core's end of one terminal, over all links.
struct Program {
    run: &'static str,
    /// All that it ever printed.
    prints: Vec<u8>,
    typed: Vec<u8>,
    refused: u32,
    /// The window's window: what it has given back.
    credit: u64,
}
impl Program {
    fn new() -> Self {
        Self { run: "one", prints: b"$ ".to_vec(), typed: vec![], refused: 0, credit: 0 }
    }
    /// Answers `terminal.attach`. What it is sent goes on where it was, or begins with a picture.
    fn attaches(&self, peer: &mut Peer, asked: &Value, channel: Channel) {
        assert_eq!(asked["type"], "terminal.attach");
        let have = asked["have"].is_object().then(|| (asked["have"]["run"] == self.run, asked["have"]["offset"].as_u64().unwrap() as usize));
        peer.says(json!({
            "type": "terminal.attached", "tab": asked["tab"], "to": { "attach": asked["attach"] }, "channel": channel, "run": self.run, "output": self.prints.len(),
            "input": self.typed.len(), "refused": self.refused, "takes": true, "grid": GRID
        }));
        match have {
            Some((true, at)) => self.goes_on(peer, channel, at),
            _ => peer.sends(&Frame::Snapshot { channel, offset: self.prints.len() as u64, grid: GRID, format: SnapshotFormat::Vt, bytes: &self.prints }),
        }
    }
    fn goes_on(&self, peer: &mut Peer, channel: Channel, at: usize) {
        for (n, piece) in self.prints[at..].chunks(1000).enumerate() {
            peer.sends(&Frame::Data { channel, offset: (at + n * 1000) as u64, bytes: piece });
        }
    }
    /// What the window says until it is gone.
    fn reads(&mut self, peer: &mut Peer, channel: Channel) {
        while self.reads_one(peer, channel) {}
    }
    fn reads_one(&mut self, peer: &mut Peer, channel: Channel) -> bool {
        match peer.next() {
            Some(Said::Typed { offset, bytes, .. }) => {
                assert_eq!(offset as usize, self.typed.len(), "each byte once, and in its order");
                self.typed.extend_from_slice(&bytes);
                peer.sends(&Frame::Credit { channel, bytes: bytes.len() as u32 });
            }
            Some(Said::Other(it)) => self.credit += it.strip_prefix(&format!("Credit {{ channel: {channel}, bytes: ")).and_then(|it| it.strip_suffix(" }")?.parse::<u64>().ok()).unwrap_or(0),
            Some(Said::Message(_)) => {}
            None => return false,
        }
        true
    }
}
fn tab() -> TabId {
    TabId::here(1)
}
fn channel(n: u32) -> Channel {
    Channel::new(n).unwrap()
}
fn heard(window: &Window) -> impl Iterator<Item = &InTerminal> {
    window.news.iter().filter_map(|it| if let News::Terminal(_, it) = it { Some(it) } else { None })
}
/// What its screen shows: all bytes since the last picture, with that.
fn shown(window: &Window) -> Vec<u8> {
    let mut shown = vec![];
    for it in heard(window) {
        match it {
            InTerminal::On { is_new: true, .. } => shown.clear(),
            InTerminal::Picture { bytes, .. } => shown = bytes.clone(),
            InTerminal::Bytes(bytes) => shown.extend_from_slice(bytes),
            _ => {}
        }
    }
    shown
}
/// A window that shows the terminal, and its first link.
fn attached(core: &Listens, program: &Program) -> (Window, Peer) {
    let mut window = core.window();
    window.session.attach(tab());
    let peer = links(core, &mut window, program, 1);
    window.until(|it| shown(it) == program.prints);
    (window, peer)
}
/// The next link, on which the terminal is attached.
fn links(core: &Listens, window: &mut Window, program: &Program, on: u32) -> Peer {
    let before = heard(window).filter(|it| matches!(it, InTerminal::On { .. })).count();
    let peer = window.while_it(|| {
        let (mut peer, _) = core.welcomes();
        let asked = peer.hears_a("terminal.attach");
        assert!(program.typed.is_empty() || asked["have"]["run"] == program.run);
        program.attaches(&mut peer, &asked, channel(on));
        peer
    });
    window.until(|it| heard(it).filter(|it| matches!(it, InTerminal::On { .. })).count() > before);
    peer
}

/// A link that is lost at any byte of what is typed: the program gets each byte once, in its order.
#[test]
fn a_link_lost_at_any_byte_of_typed_text_loses_and_repeats_none() {
    let pieces: [(bool, &[u8]); 4] = [(false, b"ls"), (true, b"\x1b[M"), (false, b" -l"), (false, b"\r")];
    let all: Vec<u8> = pieces.iter().flat_map(|it| it.1).copied().collect();
    // (a frame has 17 bytes before those that were typed)
    let bytes = all.len() + pieces.len() * 17;
    let core = Listens::new();
    for cut in 0..=bytes {
        let mut program = Program::new();
        let (mut window, mut peer) = attached(&core, &program);
        for (by_itself, piece) in pieces {
            assert!(window.session.types(&tab(), by_itself, piece));
        }
        // The core reads exactly so many of them, and its word of what it took is lost, or not.
        let mut left = vec![0; cut];
        std::io::Read::read_exact(&mut peer.link, &mut left).unwrap();
        let mut at = 0;
        while let Ok(Some((frame, length))) = Frame::split(&left[at..], 1 << 20) {
            at += length;
            if let Frame::Data { offset, bytes, .. } | Frame::Report { offset, bytes, .. } = frame {
                assert_eq!(offset as usize, program.typed.len());
                program.typed.extend_from_slice(bytes);
                if cut % 2 == 0 {
                    peer.sends(&Frame::Credit { channel: channel(1), bytes: bytes.len() as u32 });
                }
            }
        }
        drop(peer);
        window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
        assert!(!window.session.types(&tab(), false, b"nothing is taken while there is no link"));
        program.prints.extend_from_slice(b"a.txt");
        let mut peer = links(&core, &mut window, &program, 2);
        assert!(window.session.types(&tab(), false, b"next"));
        window.until(|it| shown(it) == program.prints);
        let whole = [&all[..], b"next"].concat();
        while program.typed.len() < whole.len() {
            if let Said::Typed { by_itself, offset, bytes } = peer.next().expect("the rest is sent") {
                assert_eq!(by_itself, bytes.contains(&b'[') || bytes == b"M" || bytes == b"\x1b", "it goes as what it was");
                assert_eq!(offset as usize, program.typed.len(), "cut at {cut}");
                program.typed.extend_from_slice(&bytes);
            }
        }
        assert_eq!(program.typed, whole, "cut at {cut}");
        assert!(!heard(&window).any(|it| matches!(it, InTerminal::NotTyped { .. })), "cut at {cut}");
    }
}

/// Nobody will send it any more, and nobody knows whether the program has it: its owner hears that once.
#[test]
fn what_was_typed_never_goes_away_without_a_word() {
    for how in ["the session ends", "detached without a link", "detached before it is attached again"] {
        let core = Listens::new();
        let mut program = Program::new();
        let (mut window, mut peer) = attached(&core, &program);
        assert!(window.session.types(&tab(), false, b"abcdef"));
        assert!(matches!(peer.next(), Some(Said::Typed { .. })));
        program.typed = b"ab".to_vec();
        peer.sends(&Frame::Credit { channel: channel(1), bytes: 2 });
        if how == "the session ends" {
            peer.refuses_the_link("already_exists");
            window.until(|it| matches!(it.session.link(), LinkIs::Ended(_)));
            window.session.start();
            let (mut peer, _) = window.while_it(|| core.welcomes());
            let asked = window.while_it(|| peer.hears_a("terminal.attach"));
            program.attaches(&mut peer, &asked, channel(2));
            window.until(|it| matches!(heard(it).last(), Some(InTerminal::Picture { .. } | InTerminal::Gone(_))) && heard(it).filter(|it| matches!(it, InTerminal::On { .. })).count() == 2);
            assert!(window.session.types(&tab(), false, b"x"));
            assert!(matches!(peer.next(), Some(Said::Typed { offset: 2, bytes, .. }) if bytes == b"x"), "only what is typed from now on");
        } else {
            drop(peer);
            window.until(|it| matches!(it.session.link(), LinkIs::Lost(_)));
            let _next = (how != "detached without a link").then(|| {
                let next = window.while_it(|| core.welcomes());
                window.is_live();
                next
            });
            window.session.detach(tab());
            window.takes();
        }
        let told: Vec<_> = heard(&window).filter(|it| matches!(it, InTerminal::NotTyped { .. })).collect();
        assert_eq!(told, [&InTerminal::NotTyped { bytes: 4, is_refused: false }], "{how}");
    }
}

/// Another program, a refusal, or one that takes no more: none of it is sent again, and the owner hears how much that was.
#[test]
fn what_another_program_would_get_or_was_refused_is_never_sent_again() {
    let core = Listens::new();
    for (run, refused, takes, is_refused) in [("two", 0, true, false), ("one", 1, true, true), ("one", 0, false, true)] {
        let program = Program::new();
        let (mut window, mut peer) = attached(&core, &program);
        assert!(window.session.types(&tab(), false, b"rm -r"));
        assert!(matches!(peer.next(), Some(Said::Typed { .. })));
        let again = |to: Value| json!({ "type": "terminal.attached", "tab": "tab_1", "to": to, "channel": 2, "run": run, "output": 2, "input": 0, "refused": refused, "takes": takes, "grid": GRID });
        // (what names an older number or another channel is of something that is over)
        peer.says(again(json!({ "attach": 77 })));
        peer.says(again(json!({ "channel": 9 })));
        peer.says(again(json!({ "channel": 1 })));
        window.until(|it| heard(it).any(|it| *it == InTerminal::NotTyped { bytes: 5, is_refused }));
        let picture = |peer: &mut Peer| peer.sends(&Frame::Snapshot { channel: channel(2), offset: 2, grid: GRID, format: SnapshotFormat::Vt, bytes: b"# " });
        picture(&mut peer);
        window.until(|it| shown(it) == b"# ");
        assert_eq!(heard(&window).filter(|it| matches!(it, InTerminal::On { .. })).count(), 2);
        assert_eq!(window.session.types(&tab(), false, b"x"), takes);
        window.session.fits(&tab(), GRID);
        match peer.next() {
            Some(Said::Typed { offset: 0, bytes, .. }) => assert!(takes && bytes == b"x"),
            Some(Said::Other(it)) => assert!(!takes && it.starts_with("Resize")),
            _ => panic!(),
        }
        peer.says(json!({ "type": "terminal.gone", "tab": "tab_1", "to": { "channel": 2 }, "refusal": { "code": "gone", "message": "It is gone." } }));
        window.until(|it| matches!(heard(it).last(), Some(InTerminal::Gone(_))));
        assert!(!window.session.types(&tab(), false, b"y"));
    }
}

/// How large its place is and whether it has the keyboard is said on each link, before what is typed.
#[test]
fn its_place_and_the_keyboard_are_said_on_each_link() {
    let core = Listens::new();
    let program = Program::new();
    let (mut window, mut peer) = attached(&core, &program);
    window.session.fits(&tab(), GRID);
    window.session.focus(&tab(), true);
    assert!(window.session.types(&tab(), false, b"x"));
    let kinds = |peer: &mut Peer| {
        let kind = |said| match said {
            Some(Said::Other(it)) => it.split(' ').next().unwrap().to_owned(),
            Some(Said::Typed { .. }) => "Typed".to_owned(),
            _ => panic!(),
        };
        [0; 3].map(|_| kind(peer.next()))
    };
    assert_eq!(kinds(&mut peer), ["Resize", "Focus", "Typed"]);
    drop(peer);
    let mut peer = links(&core, &mut window, &program, 5);
    assert_eq!(kinds(&mut peer), ["Resize", "Focus", "Typed"]);
}

proptest! {
    #![proptest_config(ProptestConfig { cases: 60, failure_persistence: None, ..ProptestConfig::default() })]
    /// Links lost anywhere while a program prints and the user types.
    #[test]
    fn whatever_is_lost_the_screen_shows_all_and_the_program_got_all(turns in prop::collection::vec((0..3000usize, 1..9usize, any::<bool>()), 1..8)) {
        let core = Listens::new();
        let mut program = Program::new();
        let (mut window, first) = attached(&core, &program);
        let (mut peer, mut typed) = (first, vec![]);
        for (n, (prints, types, half)) in turns.into_iter().enumerate() {
            let on = channel(n as u32 + 1);
            let from = program.prints.len();
            program.prints.extend((0..prints).map(|at| (at % 251) as u8));
            let text = vec![b'a' + (n % 26) as u8; types];
            prop_assert!(window.session.types(&tab(), false, &text));
            typed.extend(text);
            if half {
                // it goes in the middle of what it prints, and nothing that was typed was read
                let some = program.prints[..from + prints / 2].to_vec();
                let whole = std::mem::replace(&mut program.prints, some);
                program.goes_on(&mut peer, on, from);
                program.prints = whole;
                drop(peer);
            } else {
                program.goes_on(&mut peer, on, from);
                peer.link.shutdown(std::net::Shutdown::Write).unwrap();
                program.reads(&mut peer, on);
            }
            peer = links(&core, &mut window, &program, n as u32 + 2);
        }
        window.until(|it| shown(it) == program.prints);
        while program.typed.len() < typed.len() {
            assert!(program.reads_one(&mut peer, Channel::MIN), "the rest is sent");
        }
        prop_assert_eq!(program.typed, typed);
    }
}

/// What was read is given back, also the last few bytes, and what waits isn't.
#[test]
fn only_what_was_taken_is_given_back() {
    let core = Listens::new();
    let mut program = Program::new();
    let (mut window, mut peer) = attached(&core, &program);
    program.prints.extend(vec![b'x'; 200_000]);
    program.goes_on(&mut peer, channel(1), 2);
    window.until(|it| shown(it).len() == program.prints.len());
    while program.credit < 200_000 {
        assert!(program.reads_one(&mut peer, channel(1)), "only {} came back", program.credit);
    }
    assert_eq!(program.credit, 200_000);
}
