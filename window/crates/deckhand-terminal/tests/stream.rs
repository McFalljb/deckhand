//! The window's copy of a terminal against the core's: after any mix of output, sizes, pictures, lost links and slow windows both
//! terminals are the same. (What the core sends when, and how the session goes on with it, is theirs to prove.)

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use deckhand_protocol::error::{ErrorCode, Refusal};
use deckhand_protocol::frame::{Grid, SnapshotFormat};
use deckhand_protocol::id::TabId;
use deckhand_session::InTerminal;
use deckhand_terminal::snapshot;
use deckhand_terminal::stream::CREDIT;
use deckhand_terminal::{Outgoing, StreamState, TermPalette, TermStream};
use ghostty_sys::{Point, PointSpace, Terminal};

const DATA_MAX: usize = 64 * 1024;

/// A small deterministic generator (xorshift).
struct Rng(u64);

impl Rng {
    fn below(&mut self, n: usize) -> usize {
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        (self.0 % n as u64) as usize
    }
}

/// Rows compared, from the end. How far back the scrollback goes once it is full depends on how its
/// pages were allocated: past this many rows two equal terminals may differ in their oldest ones.
const ROWS: usize = 2000;

/// Everything visible or remembered: every cell with its text, style and link, and the state that
/// decides what the next byte does.
fn dump(t: &Terminal) -> Vec<String> {
    let mut out = vec![
        format!("{}x{} total {} pixels {:?} screen {:?}", t.cols(), t.rows(), t.total_rows().min(ROWS), t.pixel_size(), t.active_screen()),
        format!("cursor {:?} pending {} visible {} pen {:?}", t.cursor(), t.cursor_pending_wrap(), t.cursor_visible(), t.pen()),
        format!("title {:?} pwd {:?} kitty {} mouse {}", t.title(), t.pwd(), t.kitty_keyboard_flags(), t.mouse_tracking()),
        format!("colors {:?} {:?} {:?} {:?}", t.foreground(), t.background(), t.cursor_color(), t.palette()),
        format!("dec {:?}", (0..=2100).filter(|n| t.dec_mode(*n) == Some(true)).collect::<Vec<_>>()),
        format!("ansi {:?}", (0..=40).filter(|n| t.ansi_mode(*n) == Some(true)).collect::<Vec<_>>()),
        format!("unfinished {:?}", t.continuation()),
    ];
    let total = t.total_rows() as u32;
    for y in total.saturating_sub(ROWS as u32)..total {
        let mut row = format!("{} from the end: ", total - y);
        for x in 0..t.cols() {
            let Some(c) = t.cell(PointSpace::Screen, Point::new(x, y)) else { break };
            if x == 0 {
                row.push_str(&format!("wraps {} continues {} prompt {}|", c.row_wraps(), c.row_continues(), c.row_prompt()));
            }
            c.push_grapheme(&mut row);
            row.push_str(&format!("·{:?}{:?}{}{}{:?}", c.wide(), c.style(), c.hyperlink(), c.protected(), c.semantic()));
        }
        out.push(row);
    }
    out
}

/// Equal now, and after bytes that show what the dump can't: tab stops, saved cursors, margins,
/// charsets, the other screen.
fn assert_same(a: &mut Terminal, b: &mut Terminal, what: &str) {
    let probes = ["", "\x1b\\\r\n\tT\tT\x1b[2;2H\x0eq\x0fq\x1b8*", "\x1b[H\x1bM\x1b[99;1H\n\n\x1b[?1049lmain\x1b[?1049h\x1b[?1049l", "\x1b[bx\x1b[?69l\x1b[r\x1b[99;99Hend"];
    for probe in probes {
        a.write(probe.as_bytes());
        b.write(probe.as_bytes());
        let (da, db) = (dump(a), dump(b));
        for (i, (x, y)) in da.iter().zip(&db).enumerate() {
            assert_eq!(x, y, "{what}: line {i} after probe {probe:?}");
        }
        assert_eq!(da.len(), db.len(), "{what}");
    }
}

/// The default one, made once: it is read from the themes' JSON.
fn palette() -> TermPalette {
    static ONCE: std::sync::LazyLock<TermPalette> = std::sync::LazyLock::new(TermPalette::default);
    ONCE.clone()
}

fn core_terminal(cols: u16, rows: u16) -> Terminal {
    let mut t = Terminal::new(cols, rows).unwrap();
    snapshot::limits(&mut t);
    t.set_dec_mode(2027, true);
    let p = palette();
    t.set_default_colors(p.fg, p.bg, p.cursor, &p.colors());
    t
}

fn grid(cols: u16, rows: u16) -> Grid {
    Grid { cols, rows, width: cols * 8, height: rows * 16 }
}

/// The core's terminal, and what the session says of it.
struct Core {
    t: Terminal,
    attached: bool,
    /// not heard yet
    said: VecDeque<InTerminal>,
    snapshots: usize,
    typed: Vec<u8>,
}

impl Core {
    fn new(cols: u16, rows: u16) -> Self {
        Self { t: core_terminal(cols, rows), attached: false, said: VecDeque::new(), snapshots: 0, typed: Vec::new() }
    }

    fn picture(&mut self) -> InTerminal {
        self.snapshots += 1;
        InTerminal::Picture { grid: grid(self.t.cols(), self.t.rows()), format: SnapshotFormat::Ghostty, bytes: self.t.snapshot().unwrap() }
    }

    fn output(&mut self, bytes: &[u8]) {
        self.t.write(bytes);
        if self.attached {
            self.said.extend(bytes.chunks(DATA_MAX).map(|part| InTerminal::Bytes(part.into())));
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.t.resize(cols, rows, 8, 16).unwrap();
        if self.attached {
            self.said.push_back(InTerminal::Size(grid(cols, rows)));
        }
    }

    fn on(&self, is_new: bool) -> InTerminal {
        InTerminal::On { is_new, takes: true, grid: grid(self.t.cols(), self.t.rows()) }
    }

    fn is_told(&mut self, w: &mut TermStream) {
        for out in w.take_outgoing() {
            match out {
                Outgoing::Attach => {
                    assert!(!self.attached, "it was given back before");
                    self.attached = true;
                    self.said = [self.on(true)].into();
                    let picture = self.picture();
                    self.said.push_back(picture);
                }
                Outgoing::Detach => {
                    assert!(self.attached, "given back once");
                    self.attached = false;
                    self.said.clear();
                }
                Outgoing::Types { bytes, .. } => self.typed.extend(bytes),
                Outgoing::Focus(_) | Outgoing::Fits(_) => {}
            }
            w.check();
        }
    }

    /// The next thing the session says.
    fn tells(&mut self, w: &mut TermStream) -> bool {
        let Some(what) = self.said.pop_front() else { return false };
        w.hears(what, Instant::now());
        w.check();
        assert!(w.unread() <= CREDIT, "the window holds {} bytes", w.unread());
        true
    }
}

/// Runs both sides until nothing moves.
fn settle(w: &mut TermStream, core: &mut Core) {
    loop {
        w.tick(Instant::now());
        core.is_told(w);
        let moved = core.tells(w);
        w.pump(Duration::ZERO, Instant::now());
        w.check();
        if !moved && core.said.is_empty() && !w.has_work() {
            return;
        }
    }
}

fn stream() -> TermStream {
    TermStream::new(TabId::here(7), palette())
}

fn attached(core: &mut Core) -> TermStream {
    let mut w = stream();
    w.attach();
    settle(&mut w, core);
    assert_eq!(w.state(), StreamState::Live);
    w
}

// ---- 1. equivalence ----

enum Event {
    Out(Vec<u8>),
    Resize(u16, u16),
}

fn out(s: impl Into<Vec<u8>>) -> Event {
    Event::Out(s.into())
}

fn root() -> std::path::PathBuf {
    std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../tests/vt-corpus")
}

/// The programs of src/snapshot_test.odin's corpus.
fn corpus() -> Vec<(&'static str, u16, u16, Vec<Event>)> {
    let ls = std::fs::read(root().join("ls.bin")).unwrap();
    let mut vim = String::from("\x1b]0;vim main.odin\x07\x1b[?1049h\x1b[?1h\x1b=\x1b[?2004h\x1b[?1002h\x1b[?1006h\x1b[?25l\x1b[H\x1b[2J\x1b[1;18r");
    for y in 1..=18 {
        vim += &format!("\x1b[{y};1H\x1b[38;5;244m{y:03} \x1b[0m\x1b[38;2;200;120;{}mproc\x1b[0m \x1b[1;3mname_{y}\x1b[0m", y * 8);
    }
    vim += "\x1b[19;1H\x1b[7m main.odin [+]\x1b[K\x1b[0m\x1b[20;1H-- INSERT --\x1b[18;1H\n\n\x1b[38;5;196mscrolled\x1b[0m\x1b[1;1H\x1bMtop\x1b[2S\x1b[1T\x1b[?6h\x1b[5;10Horigin\x1b[?6l\x1b[4 q\x1b[?25h\x1b[10;20H\x1b7";
    let mut rng = Rng(7);
    let mut htop = String::from("\x1b[?1049h\x1b[?1000h");
    let sgr = ["1;4", "2;9", "4:3", "58;2;255;0;0", "53;5", "7;8", "0", "22;24;27;28"];
    for _ in 0..3 {
        for y in 1..=24 {
            htop += &format!("\x1b[{y};1H");
            let mut x = 0;
            while x < 70 {
                match rng.below(4) {
                    0 => htop += &format!("\x1b[38;5;{}m", rng.below(256)),
                    1 => htop += &format!("\x1b[48;2;{};{};{}m", rng.below(256), rng.below(256), rng.below(256)),
                    _ => htop += &format!("\x1b[{}m", sgr[rng.below(sgr.len())]),
                }
                let n = 1 + rng.below(10);
                htop.extend((0..n).map(|_| (b'a' + rng.below(26) as u8) as char));
                x += n;
            }
            htop += "\x1b[K";
        }
    }
    let mut unicode = String::new();
    let mut links = String::new();
    for i in 0..20 {
        unicode += &format!("日本語 中文 한국어 👨\u{200d}👩\u{200d}👧 🇯🇵 👍🏽 ❤\u{fe0f} e\u{301} \x1b[3{}m{i}\x1b[0m\r\n", i % 8);
        links += &format!("see \x1b]8;id=l{i};https://example.com/{i}\x1b\\link\x1b]8;;\x1b\\ \x1b]8;;file:///tmp/f{i}\x07\x1b[4mfile\x1b[24m\x1b]8;;\x07\r\n");
    }
    unicode += "\x1b[5;40H漢字\x1b[8;39H😀😀";
    links += "\x1b]8;;https://open.example/\x1b\\open";
    let long: String = (0..80).map(|i| format!("\x1b[3{}mline {i} \x1b[0m{}\r\n", i % 8, "wrapping text ".repeat(1 + i % 6))).collect();
    let misc = "shell\r\n\x1b]7;file://host/tmp/proj\x1b\\\x1b]4;1;rgb:12/34/56\x1b\\\x1b]10;rgb:ee/dd/cc\x1b\\\x1b]11;rgb:11/22/33\x1b\\\x1b]12;rgb:ff/00/ff\x1b\\\
        \x1b[3g\x1b[1;5H\x1bH\x1b[1;13H\x1bH\x1b[H\tA\tB\r\n\x1b(0lqqk\x1b(B\r\n\x1b)0\x0elqk\x0f SO/SI\r\n\
        \x1b[1\"qprotected\x1b[0\"q not\r\n\x1b[?69h\x1b[5;60s\x1b[5;20r\x1b[?7l\x1b[6;55Hno autowrap past the margin\x1b[?7h\
        \x1b[?45h\x1b[?1004h\x1b[?2031h\x1b[>1u\x1b[>4;2m\x1b[20h\x1b[?5h\x1b[?12h\
        \x1b]133;A\x1b\\$ \x1b]133;B\x1b\\ls\x1b]133;C\x1b\\\
        \x1b[1;3;38;5;208m\x1b[10;8H\x1b7\x1b[15;30H\x1b[0;48;5;22m\x1b[24;80HX";
    vec![
        ("ls", 120, 40, vec![out(ls), out("$ ")]),
        ("vim-alt", 80, 20, vec![out("$ history\r\n$ vim main.odin\r\n"), out(vim), out("\x1b[12;5Htyping\x1b[4hINS\x1b[4l")]),
        ("htop-sgr", 80, 24, vec![out(htop)]),
        ("unicode", 40, 12, vec![out(unicode)]),
        ("osc8", 60, 12, vec![out(links)]),
        (
            "partial-esc",
            60,
            10,
            vec![
                out("hello \x1b[1mbold\x1b[0m\r\n"),
                out("\x1b[38;2;10"),
                out(";20;30mtrue\x1b[0m "),
                out(&b"\xe6\x97"[..]),
                out(&b"\xa5 \x1b]2;partial ti"[..]),
                out("tle\x1b\\\x1bP"),
                out("+q544e\x1b\\dcs\r\n\x1b"),
                out("[31mred\x1b[0m"),
            ],
        ),
        (
            "resize",
            60,
            16,
            vec![
                out(long),
                Event::Resize(90, 20),
                out(format!("grown {}\r\n", "x".repeat(120))),
                Event::Resize(40, 12),
                out("shrunk \x1b[1;1Htop"),
                out("\x1b[?1049h alt \x1b[5;5Hin alt"),
                Event::Resize(50, 14),
                out("more"),
            ],
        ),
        ("misc-state", 80, 24, vec![out(misc)]),
    ]
}

/// Attached at a random byte of a random event, in the middle of an escape as likely as not, then fed
/// the rest in random pieces with sizes among them, over links that are lost: the window's copy is the core's terminal.
#[test]
fn a_copy_attached_anywhere_stays_equal() {
    let (mut inside, mut lost) = (0, 0);
    for (name, cols, rows, events) in corpus() {
        for seed in 1..=8u64 {
            let mut rng = Rng(seed.wrapping_mul(0x9e37_79b9_7f4a_7c15));
            let mut core = Core::new(cols, rows);
            let mut w = None;
            let at = rng.below(events.len());
            for (i, event) in events.iter().enumerate() {
                let bytes = match event {
                    Event::Resize(cols, rows) => {
                        core.resize(*cols, *rows);
                        continue;
                    }
                    Event::Out(bytes) => bytes,
                };
                let cut = if i == at { rng.below(bytes.len() + 1) } else { bytes.len() + 1 };
                let mut done = 0;
                while done < bytes.len() || (done == cut && w.is_none()) {
                    if done == cut && w.is_none() {
                        inside += usize::from(!core.t.at_ground());
                        w = Some(attached(&mut core));
                        continue;
                    }
                    let most = [3, 64, 4096][rng.below(3)];
                    let n = (1 + rng.below(most)).min(bytes.len() - done).min(if done < cut { cut - done } else { usize::MAX });
                    core.output(&bytes[done..done + n]);
                    done += n;
                    if let Some(w) = &mut w
                        && rng.below(3) == 0
                    {
                        core.tells(w);
                        w.pump(Duration::ZERO, Instant::now());
                        core.is_told(w);
                    }
                    if let Some(w) = &mut w
                        && rng.below(16) == 0
                    {
                        // (what it was told before is here, and the rest comes on the next one)
                        w.link_lost();
                        w.check();
                        assert!(!w.takes_input());
                        w.hears(core.on(false), Instant::now());
                        assert_eq!(w.state(), StreamState::Live, "nothing is asked for anew");
                        lost += 1;
                    }
                }
            }
            let mut w = w.unwrap_or_else(|| attached(&mut core));
            settle(&mut w, &mut core);
            assert_eq!((w.state(), core.snapshots), (StreamState::Live, 1), "{name} seed {seed}");
            assert_same(&mut core.t, w.terminal_mut().unwrap(), &format!("{name} seed {seed}"));
        }
    }
    assert!(inside > 3 && lost > 10, "only {inside} snapshots were taken inside a sequence, and {lost} links lost");
}

/// Snapshots an older library wrote decode to what the same programs show here.
#[test]
fn fixtures_match_a_live_terminal() {
    let mut checked = 0;
    for (name, cols, rows, events) in corpus() {
        let Ok(blob) = std::fs::read(root().join(format!("ghostsnp-1/{name}.snap"))) else { continue };
        let mut live = Terminal::new(cols, rows).unwrap();
        snapshot::limits(&mut live);
        live.set_dec_mode(2027, true);
        for event in &events {
            match event {
                Event::Out(bytes) => live.write(bytes),
                Event::Resize(cols, rows) => live.resize(*cols, *rows, 8, 16).unwrap(),
            }
        }
        // (what these files begin with: how long what they say of themselves is, and that)
        let (n, rest) = blob.split_first_chunk::<4>().unwrap();
        let body = rest[u32::from_le_bytes(*n) as usize..].to_vec();
        let mut t = snapshot::restore(grid(live.cols(), live.rows()), SnapshotFormat::Ghostty, body).unwrap_or_else(|e| panic!("{name}: {e}"));
        while t.restore_history().unwrap() {}
        assert_same(&mut live, &mut t, name);
        checked += 1;
    }
    assert_eq!(checked, 5);
}

#[test]
fn bad_snapshots_are_asked_for_again() {
    let good = {
        let mut core = Core::new(20, 5);
        core.output(b"text");
        core.t.snapshot().unwrap()
    };
    let bad = [(20, vec![]), (20, good[..good.len() / 2].to_vec()), (21, good)]; // (the last: not the size it says)
    for (i, (cols, bytes)) in bad.into_iter().enumerate() {
        for link_goes in [false, true] {
            let mut core = Core::new(20, 5);
            core.output(b"text");
            let mut w = stream();
            w.attach();
            core.is_told(&mut w);
            core.said[1] = InTerminal::Picture { grid: grid(cols, 5), format: SnapshotFormat::Ghostty, bytes: bytes.clone() };
            core.output(b" more");
            settle(&mut w, &mut core);
            assert_eq!(w.state(), StreamState::Stale, "picture {i}");
            assert!(w.terminal().is_none());
            if link_goes {
                // the session thinks it goes on from there
                w.link_lost();
                w.hears(core.on(false), Instant::now());
                w.check();
                assert_eq!(w.state(), StreamState::Stale);
            }
            // not again at once: the core encodes each one anew
            let due = w.tick(Instant::now()).expect("waits");
            assert_eq!(core.snapshots, 1);
            assert_eq!(w.tick(due), None);
            settle(&mut w, &mut core);
            assert_eq!((w.state(), core.snapshots), (StreamState::Live, 2));
            assert_same(&mut core.t, w.terminal_mut().unwrap(), "after a bad snapshot");
        }
    }
    // what another machine's core sends
    let t = snapshot::restore(grid(20, 5), SnapshotFormat::Vt, b"\x1b[1mhi".to_vec()).unwrap();
    assert!(t.plain_text().unwrap().starts_with(b"hi"));
}

// ---- 2. bursts and flow control ----

fn flood(bytes: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(bytes + 200);
    let mut i = 0u32;
    while out.len() < bytes {
        out.extend_from_slice(format!("\x1b[38;2;{};{};{}m{i:08}\x1b[0m \x1b[1;4{}m日本 building\x1b[0m target/debug/deps/thing-{i:x}.o 👍🏽\r\n", i % 256, i / 7 % 256, i / 3 % 256, i % 8).as_bytes());
        i += 1;
    }
    out
}

/// 6 MiB at once to a window that keeps up only as its frames allow: what it holds never passes the credit, every byte arrives,
/// sizes come at their byte, and the copy ends equal.
#[test]
fn a_burst_is_paced_by_credit() {
    let mut core = Core::new(120, 40);
    let mut w = attached(&mut core);
    let mut rng = Rng(99);
    let mut most_unread = 0;
    for (i, part) in flood(6 << 20).chunks(200_000).enumerate() {
        core.output(part);
        if i % 9 == 4 {
            core.resize(60 + (i as u16 * 7) % 100, 20 + i as u16 % 30);
        }
        // the window draws a few frames, not enough to catch up
        for _ in 0..rng.below(4) {
            while rng.below(5) != 0 && core.tells(&mut w) {}
            most_unread = most_unread.max(w.unread());
            w.pump(Duration::from_micros(200), Instant::now());
            w.check();
        }
    }
    settle(&mut w, &mut core);
    assert_eq!(core.snapshots, 1, "nothing was skipped");
    assert!(most_unread > CREDIT / 2, "it had to wait: {most_unread}");
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "burst");
}

/// A picture stands for everything before it, also for what a window that stalled never read.
#[test]
fn a_window_that_stalls_gets_a_snapshot() {
    let mut core = Core::new(100, 30);
    let mut w = attached(&mut core);
    core.output(&flood(200_000));
    core.resize(90, 20);
    while core.tells(&mut w) {} // it comes, but nothing is drawn: no pump
    assert!(w.unread() >= 200_000);
    core.said.clear();
    core.output(&flood(3 << 20));
    core.said.clear(); // (too much: the core sends none of it)
    let picture = core.picture();
    core.said.push_back(picture);
    core.tells(&mut w);
    assert_eq!(w.unread(), 0);
    core.output(b"after");
    let shown = w.generation();
    settle(&mut w, &mut core);
    assert_eq!(w.state(), StreamState::Live);
    assert!(w.generation() > shown);
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "after a stall");
}

/// However much comes before anything is drawn, the window's memory doesn't fill.
#[test]
fn more_than_the_credit_is_taken_at_once() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    core.output(&flood(2 << 20));
    while core.tells(&mut w) {} // (it looks at what waits)
    settle(&mut w, &mut core);
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "at once");
}

#[test]
fn close_shows_the_last_output() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    core.output(&flood(100_000));
    core.output(b"last words");
    core.said.push_back(InTerminal::Gone(Refusal::new(ErrorCode::Gone, "Its program is over.")));
    while core.tells(&mut w) {}
    assert_eq!((w.state(), w.gone().map(Refusal::message), w.unread()), (StreamState::Closed, Some("Its program is over."), 0));
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "closed");
    // nothing goes to a terminal that is gone, and nothing late comes from it
    w.input(false, b"x".to_vec());
    w.focus(true);
    w.fits(grid(90, 20));
    w.detach();
    assert_eq!(w.take_outgoing(), []);
    w.hears(core.on(false), Instant::now());
    w.hears(InTerminal::Bytes(b"late".to_vec()), Instant::now());
    w.check();
    assert!(w.state() == StreamState::Closed && !w.has_work());
    // something runs there again
    core.attached = false;
    w.attach();
    settle(&mut w, &mut core);
    assert_eq!((w.state(), w.gone()), (StreamState::Live, None));
}

/// A resize while the snapshot's scrollback is still being restored: all of it wraps to the new width.
#[test]
fn a_resize_waits_for_the_scrollback() {
    let mut core = Core::new(100, 30);
    core.output(&flood(180_000));
    let mut w = stream();
    w.attach();
    core.is_told(&mut w);
    core.resize(41, 20);
    core.output(b"after");
    while core.tells(&mut w) {}
    w.pump(Duration::ZERO, Instant::now()); // the snapshot
    assert!(w.terminal().unwrap().restoring());
    w.pump(Duration::ZERO, Instant::now()); // the resize
    assert_eq!((w.terminal().unwrap().cols(), w.terminal().unwrap().restoring()), (41, false));
    settle(&mut w, &mut core);
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "resized while restoring");
}

#[test]
fn what_the_window_sends() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    for _ in 0..2 {
        w.fits(grid(100, 30));
        w.focus(true);
    }
    w.input(false, b"ls".to_vec());
    w.input(true, b"\x1b[<35;1;1M".to_vec());
    w.input(false, vec![]);
    let typed = |by_itself, bytes: &[u8]| Outgoing::Types { by_itself, bytes: bytes.into() };
    let sent = w.take_outgoing();
    assert_eq!(sent, [Outgoing::Fits(grid(100, 30)), Outgoing::Focus(true), typed(false, b"ls"), typed(true, b"\x1b[<35;1;1M")], "once each");
    // whoever scrolled back goes down where the core typed something, and not before what came until then
    core.output(&flood(20_000));
    settle(&mut w, &mut core);
    w.terminal_mut().unwrap().scroll_to_top();
    core.output(b"until then");
    core.said.push_back(InTerminal::GoDown);
    while core.tells(&mut w) {}
    assert!(!w.terminal().unwrap().scrollbar().at_bottom());
    assert!(w.pump(Duration::MAX, Instant::now()).went_down);
    assert!(w.terminal().unwrap().scrollbar().at_bottom());
    // the link goes: input is dropped, and the session still knows the rest
    w.link_lost();
    w.input(false, b"lost".to_vec());
    w.focus(true);
    w.fits(grid(100, 30));
    assert_eq!((w.take_outgoing(), w.state()), (vec![], StreamState::Attaching));
    // the next link's core takes nothing there
    w.hears(InTerminal::On { is_new: false, takes: false, grid: grid(80, 24) }, Instant::now());
    w.input(false, b"refused".to_vec());
    assert_eq!((w.take_outgoing(), w.state()), (vec![], StreamState::Live));
    // whoever attaches anew is somebody the session has not heard of
    w.detach();
    w.attach();
    w.focus(true);
    w.fits(grid(100, 30));
    assert_eq!(w.take_outgoing(), [Outgoing::Detach, Outgoing::Attach, Outgoing::Focus(true), Outgoing::Fits(grid(100, 30))]);
}

/// Input is encoded for the modes the copy has: until the picture of what runs there now those are of the
/// terminal before, so there is none.
#[test]
fn input_waits_for_the_snapshot_of_its_channel() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    w.input(false, b"a".to_vec());
    // another program, with and without asking for it
    for asks in [true, false] {
        if asks {
            w.detach();
            assert!(!w.takes_input());
            w.attach();
        } else {
            w.link_lost();
            core.said = [core.on(true)].into();
            let picture = core.picture();
            core.said.push_back(picture);
        }
        core.is_told(&mut w);
        core.tells(&mut w);
        assert!(w.terminal().is_some() && !w.takes_input());
        w.input(false, b"b".to_vec());
        settle(&mut w, &mut core);
        assert!(w.takes_input());
        w.input(false, b"c".to_vec());
    }
    core.is_told(&mut w);
    assert_eq!(core.typed, b"acc");
}

/// A bad snapshot is asked for again a second later on the caller's clock, whatever the machine's says.
#[test]
fn the_clock_is_the_callers() {
    for now in [Instant::now() + Duration::from_secs(3600), Instant::now()] {
        let mut w = stream();
        w.attach();
        w.hears(Core::new(80, 24).on(true), now);
        w.hears(InTerminal::Picture { grid: grid(80, 24), format: SnapshotFormat::Ghostty, bytes: b"bad".to_vec() }, now);
        w.pump(Duration::ZERO, now);
        let due = now + Duration::from_secs(1);
        assert_eq!((w.state(), w.tick(now)), (StreamState::Stale, Some(due)));
        assert_eq!((w.tick(due), w.state()), (None, StreamState::Attaching));
    }
}
