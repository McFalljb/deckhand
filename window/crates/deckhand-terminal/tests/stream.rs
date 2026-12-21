//! The window's copy of a terminal against the core's: a core is played here with its real rules
//! (src/core/term_stream.odin), and after any mix of output, resizes, snapshots and slow windows both
//! terminals are the same.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

use deckhand_terminal::snapshot::{self, GHOSTSNP, SnapshotMeta, VT};
use deckhand_terminal::stream::CREDIT;
use deckhand_terminal::{Look, Outgoing, StreamState, TermPalette, TermStream};
use deckhand_wire::{Frame, Kind};
use ghostty_sys::{Point, PointSpace, Terminal};
use serde_json::{Value, json};

const DATA_MAX: usize = 64 * 1024;
const BEHIND_MAX: usize = 4 * 1024 * 1024;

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

fn palette() -> TermPalette {
    TermPalette::of(Look::Graphite, false)
}

fn core_terminal(cols: u16, rows: u16) -> Terminal {
    let mut t = Terminal::new(cols, rows).unwrap();
    snapshot::limits(&mut t);
    t.set_dec_mode(2027, true);
    let p = palette();
    t.set_default_colors(p.fg, p.bg, p.cursor, &p.colors());
    t
}

/// The core's side of one stream.
struct Core {
    t: Terminal,
    offset: u64,
    channel: u32,
    pending: VecDeque<u8>,
    /// DATA bytes sent on this channel, and those the window gave credit for
    sent: u64,
    credited: u64,
    /// stream offset of the first pending byte
    from: u64,
    /// resizes not sent yet, with their offsets
    resizes: VecDeque<(u64, u16, u16)>,
    wire: VecDeque<(u32, Kind, Vec<u8>)>,
    snapshots: usize,
    most_in_flight: u64,
    input: Vec<u8>,
    delivered: u64,
}

impl Core {
    fn new(cols: u16, rows: u16) -> Self {
        Self {
            t: core_terminal(cols, rows),
            offset: 0,
            channel: 0,
            pending: VecDeque::new(),
            sent: 0,
            credited: 0,
            from: 0,
            resizes: VecDeque::new(),
            wire: VecDeque::new(),
            snapshots: 0,
            most_in_flight: 0,
            input: Vec::new(),
            delivered: 0,
        }
    }

    fn snapshot(&mut self) {
        let meta = SnapshotMeta { format: GHOSTSNP.into(), offset: self.offset, cols: self.t.cols().into(), rows: self.t.rows().into(), ..Default::default() };
        self.wire.push_back((self.channel, Kind::Snapshot, snapshot::pack(&meta, &self.t.snapshot().unwrap())));
        self.snapshots += 1;
        self.pending.clear();
        self.resizes.clear();
        self.from = self.offset;
    }

    fn output(&mut self, bytes: &[u8]) {
        self.t.write(bytes);
        self.offset += bytes.len() as u64;
        if self.channel != 0 {
            self.pending.extend(bytes);
            if self.pending.len() > BEHIND_MAX {
                self.snapshot();
            }
            self.flush();
        }
    }

    fn resize(&mut self, cols: u16, rows: u16) {
        self.t.resize(cols, rows, 8, 16).unwrap();
        self.resizes.push_back((self.offset, cols, rows));
        self.flush();
    }

    fn flush(&mut self) {
        while self.channel != 0 {
            if let Some((offset, cols, rows)) = self.resizes.front().copied().filter(|r| r.0 == self.from) {
                let m = json!({"offset": offset, "cols": cols, "rows": rows, "xpixel": u32::from(cols) * 8, "ypixel": u32::from(rows) * 16});
                self.wire.push_back((self.channel, Kind::Resize, m.to_string().into_bytes()));
                self.resizes.pop_front();
                continue;
            }
            let room = CREDIT as u64 - (self.sent - self.credited);
            let until = self.resizes.front().map_or(u64::MAX, |r| r.0 - self.from);
            let n = (self.pending.len() as u64).min(room).min(until).min(DATA_MAX as u64) as usize;
            if n == 0 {
                break;
            }
            self.wire.push_back((self.channel, Kind::Data, self.pending.drain(..n).collect()));
            self.from += n as u64;
            self.sent += n as u64;
            self.most_in_flight = self.most_in_flight.max(self.sent - self.credited);
        }
    }

    /// Something the window sent. Some: a JSON answer.
    fn receive(&mut self, o: Outgoing) -> Option<String> {
        if o.channel != 0 {
            if o.channel != self.channel {
                return None; // a stream that ended
            }
            match o.kind {
                Kind::Credit => self.credited += u64::from(u32::from_le_bytes(o.payload.try_into().unwrap())),
                Kind::Data => self.input.extend(o.payload),
                _ => {}
            }
            assert!(self.credited <= self.sent, "credit for bytes that were never sent");
            self.flush();
            return None;
        }
        let m: Value = serde_json::from_slice(&o.payload).unwrap();
        match m["type"].as_str().unwrap() {
            "term.attach" => {
                static CHANNELS: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(1);
                self.channel = CHANNELS.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                (self.sent, self.credited) = (0, 0);
                self.snapshot();
                Some(json!({"type": "term.attached", "id": m["id"], "tab_id": m["tab_id"], "channel": self.channel, "offset": self.offset}).to_string())
            }
            "term.detach" => {
                self.channel = 0;
                self.pending.clear();
                self.resizes.clear();
                None
            }
            _ => None,
        }
    }

    /// One frame over the wire to the window.
    fn deliver(&mut self, w: &mut TermStream) -> bool {
        let Some((channel, kind, payload)) = self.wire.pop_front() else { return false };
        if w.on_frame(&Frame { channel, kind: kind as u8, payload: &payload }) && kind == Kind::Data {
            self.delivered += payload.len() as u64;
        }
        w.check();
        assert!(w.unread() <= CREDIT, "the window holds {} bytes", w.unread());
        true
    }
}

/// Carries what the window sends to the core, and its answers back.
fn exchange(w: &mut TermStream, core: &mut Core) {
    for o in w.take_outgoing() {
        if let Some(answer) = core.receive(o) {
            assert!(w.on_json(&answer));
        }
        w.check();
    }
}

/// Runs both sides until nothing moves. Panics if that takes forever.
fn settle(w: &mut TermStream, core: &mut Core) {
    for _ in 0..100_000 {
        w.tick(Instant::now());
        exchange(w, core);
        let moved = core.deliver(w);
        w.pump(Duration::ZERO);
        w.check();
        exchange(w, core);
        if !moved && core.wire.is_empty() && core.pending.is_empty() && !w.has_work() {
            return;
        }
    }
    panic!("deadlock: {} pending, {} unread", core.pending.len(), w.unread());
}

fn attached(core: &mut Core) -> TermStream {
    let mut w = TermStream::new(7, palette());
    w.attach();
    settle(&mut w, core);
    assert_eq!((w.state(), w.offset()), (StreamState::Live, core.offset));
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
/// the rest in random pieces with resizes at their offsets: the window's copy is the core's terminal.
#[test]
fn a_copy_attached_anywhere_stays_equal() {
    let mut inside = 0;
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
                        core.deliver(w);
                        w.pump(Duration::ZERO);
                        exchange(w, &mut core);
                    }
                }
            }
            let mut w = w.unwrap_or_else(|| attached(&mut core));
            settle(&mut w, &mut core);
            assert_eq!((w.state(), w.offset(), core.snapshots), (StreamState::Live, core.offset, 1), "{name} seed {seed}");
            assert_same(&mut core.t, w.terminal_mut().unwrap(), &format!("{name} seed {seed}"));
        }
    }
    assert!(inside > 3, "only {inside} snapshots were taken inside a sequence");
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
        let (mut t, meta) = snapshot::restore(&blob).unwrap_or_else(|e| panic!("{name}: {e}"));
        while t.restore_history().unwrap() {}
        assert_eq!((meta.format.as_str(), meta.inexact), (GHOSTSNP, false));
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
        core.snapshot();
        core.wire.pop_front().unwrap().2
    };
    let meta = |cols: i64, format: &str| SnapshotMeta { format: format.into(), cols, rows: 5, ..Default::default() };
    let body = &good[4 + u32::from_le_bytes(*good.first_chunk().unwrap()) as usize..];
    let bad: Vec<Vec<u8>> = vec![
        vec![],
        good[..good.len() / 2].to_vec(),
        snapshot::pack(&meta(21, GHOSTSNP), body), // not the size it says
        snapshot::pack(&meta(5000, VT), b"x"),
        snapshot::pack(&meta(20, "ghostsnp/9"), body),
        [&[4, 0, 0, 0][..], b"[20]"].concat(),
        [&u32::MAX.to_le_bytes()[..], b"{}"].concat(),
    ];
    for (i, blob) in bad.iter().enumerate() {
        let mut core = Core::new(20, 5);
        core.output(b"text");
        let mut w = TermStream::new(7, palette());
        w.attach();
        exchange(&mut w, &mut core);
        core.wire.front_mut().unwrap().2 = blob.clone();
        core.output(b" more");
        settle(&mut w, &mut core);
        assert_eq!(w.state(), StreamState::Stale, "blob {i}");
        assert!(w.terminal().is_none());
        // not again at once: the core encodes each one anew
        let due = w.tick(Instant::now()).expect("waits");
        assert_eq!(core.snapshots, 1);
        assert_eq!(w.tick(due), None);
        settle(&mut w, &mut core);
        assert_eq!((w.state(), core.snapshots), (StreamState::Live, 2));
        assert_same(&mut core.t, w.terminal_mut().unwrap(), "after a bad snapshot");
    }
    // the replay another machine's core sends
    let (t, _) = snapshot::restore(&snapshot::pack(&meta(20, VT), b"\x1b[1mhi")).unwrap();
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

/// 12 MiB at once to a window that keeps up only as its frames allow: what is in flight never passes
/// the credit, resizes land at their byte, every byte arrives, and the copy ends equal.
#[test]
fn a_burst_is_paced_by_credit() {
    let mut core = Core::new(120, 40);
    let mut w = attached(&mut core);
    let bytes = flood(12 << 20);
    let mut rng = Rng(99);
    let (mut most_unread, mut resizes) = (0, 0);
    for (i, part) in bytes.chunks(200_000).enumerate() {
        core.output(part);
        if i % 9 == 4 {
            core.resize(60 + (i as u16 * 7) % 100, 20 + i as u16 % 30);
            resizes += 1;
        }
        // the window draws a few frames, not enough to catch up
        for _ in 0..rng.below(4) {
            while rng.below(5) != 0 && core.deliver(&mut w) {}
            most_unread = most_unread.max(w.unread());
            w.pump(Duration::from_micros(200));
            w.check();
            exchange(&mut w, &mut core);
        }
        // a real core would give up on us here; ours waits, to prove that every byte arrives
        let mut tries = 0;
        while core.pending.len() > BEHIND_MAX - 200_000 {
            tries += 1;
            assert!(tries < 10_000, "deadlock: {} pending, {} unread", core.pending.len(), w.unread());
            core.deliver(&mut w);
            w.pump(Duration::ZERO);
            exchange(&mut w, &mut core);
        }
    }
    settle(&mut w, &mut core);
    assert_eq!(core.snapshots, 1, "nothing was skipped by a snapshot");
    assert_eq!((core.delivered, w.offset()), (bytes.len() as u64, bytes.len() as u64));
    assert_eq!(core.credited, core.sent, "all credit came back");
    assert!(core.most_in_flight == CREDIT as u64 && most_unread > CREDIT / 2, "the credit was used: {} {most_unread}", core.most_in_flight);
    assert!(resizes >= 5);
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "burst");
}

/// A window that stops reading stops the core at the credit; past 4 MiB behind it gets a snapshot,
/// which stands for everything it missed.
#[test]
fn a_window_that_stalls_gets_a_snapshot() {
    let mut core = Core::new(100, 30);
    let mut w = attached(&mut core);
    let bytes = flood(9 << 20);
    for part in bytes.chunks(100_000) {
        core.output(part);
        while core.deliver(&mut w) {} // arrives, but nothing is drawn: no pump
        exchange(&mut w, &mut core);
    }
    assert!(core.snapshots > 1);
    assert_eq!(core.most_in_flight, CREDIT as u64);
    settle(&mut w, &mut core);
    assert!(core.delivered < bytes.len() as u64 / 2, "the snapshot saved most of it");
    assert_eq!((w.offset(), core.credited), (core.offset, core.sent));
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "after a stall");
}

/// A sender that ignores the credit can't fill the window's memory.
#[test]
fn more_than_the_credit_is_taken_at_once() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    let channel = core.channel;
    let bytes = flood(2 << 20);
    for part in bytes.chunks(DATA_MAX) {
        assert!(w.on_frame(&Frame { channel, kind: Kind::Data as u8, payload: part }));
        w.check();
        assert!(w.unread() <= CREDIT);
    }
    w.pump(Duration::MAX);
    assert_eq!(w.offset(), bytes.len() as u64);
}

#[test]
fn close_shows_the_last_output() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    let channel = core.channel;
    core.output(&flood(100_000));
    core.output(b"last words");
    while core.deliver(&mut w) {}
    assert!(w.on_frame(&Frame { channel, kind: Kind::Close as u8, payload: &[] }));
    w.check();
    assert_eq!((w.state(), w.channel(), w.unread()), (StreamState::Closed, 0, 0));
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "closed");
    // nothing goes to a terminal that is gone
    w.take_outgoing();
    w.input(b"x");
    w.focus(true);
    assert_eq!(w.take_outgoing(), []);
    assert!(!w.on_frame(&Frame { channel, kind: Kind::Data as u8, payload: b"late" }));
}

/// A resize that is not where the copy is means bytes were lost: the copy starts over.
#[test]
fn a_resize_at_another_offset_attaches_again() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    let channel = core.channel;
    let resize = json!({"offset": 5, "cols": 70, "rows": 20, "xpixel": 560, "ypixel": 320}).to_string();
    w.on_frame(&Frame { channel, kind: Kind::Resize as u8, payload: resize.as_bytes() });
    w.pump(Duration::MAX);
    assert_eq!((w.state(), w.terminal().unwrap().cols()), (StreamState::Stale, 80));
    core.output(b"after");
    settle(&mut w, &mut core);
    assert_eq!((w.state(), core.snapshots), (StreamState::Live, 2));
    assert_ne!(w.channel(), channel);
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "attached again");
}

/// A resize while the snapshot's scrollback is still being restored: all of it wraps to the new width.
#[test]
fn a_resize_waits_for_the_scrollback() {
    let mut core = Core::new(100, 30);
    core.output(&flood(180_000));
    let mut w = TermStream::new(7, palette());
    w.attach();
    exchange(&mut w, &mut core);
    core.resize(41, 20);
    core.output(b"after");
    while core.deliver(&mut w) {}
    w.pump(Duration::ZERO); // the snapshot
    assert!(w.terminal().unwrap().restoring());
    w.pump(Duration::ZERO); // the resize
    assert_eq!((w.terminal().unwrap().cols(), w.terminal().unwrap().restoring()), (41, false));
    settle(&mut w, &mut core);
    assert_same(&mut core.t, w.terminal_mut().unwrap(), "resized while restoring");
}

#[test]
fn what_the_window_sends() {
    let mut core = Core::new(80, 24);
    let mut w = attached(&mut core);
    let channel = w.channel();
    w.request_size(100, 30, (8.0, 17.0));
    w.request_size(100, 30, (8.0, 17.0));
    let sent = w.take_outgoing();
    assert_eq!(sent.len(), 1, "asked for once");
    let m: Value = serde_json::from_slice(&sent[0].payload).unwrap();
    assert_eq!((&m["type"], &m["tab_id"], &m["cols"], &m["rows"], &m["cell_w"], &m["cell_h"]), (&json!("term.resize"), &json!(7), &json!(100), &json!(30), &json!(8.0), &json!(17.0)));
    w.focus(true);
    w.input(&vec![b'x'; 150_000]);
    let sent = w.take_outgoing();
    assert_eq!(
        sent.iter().map(|o| (o.channel, o.kind, o.payload.len())).collect::<Vec<_>>(),
        [(channel, Kind::Focus, 1), (channel, Kind::Data, 65536), (channel, Kind::Data, 65536), (channel, Kind::Data, 150_000 - 131_072)]
    );
    // the core scrolls the copy down when it types for the user
    core.output(&flood(20_000));
    settle(&mut w, &mut core);
    w.terminal_mut().unwrap().scroll_to_top();
    assert!(w.on_json(&json!({"type": "term.scroll", "channel": channel}).to_string()));
    assert!(w.terminal().unwrap().scrollbar().at_bottom());
    assert!(!w.on_json(&json!({"type": "term.scroll", "channel": channel + 1}).to_string()));
    // the connection goes: input for it is dropped, and a new one attaches afresh
    w.input(b"lost");
    w.disconnected();
    assert_eq!(w.take_outgoing(), []);
    assert_eq!(w.state(), StreamState::Detached);
    w.attach();
    settle(&mut w, &mut core);
    assert_eq!(w.state(), StreamState::Live);
    assert_eq!(core.input, b"");
    // refused: the core has no such terminal
    let mut w = TermStream::new(8, palette());
    w.attach();
    assert!(!w.on_json(r#"{"type":"term.attached","tab_id":9,"channel":3}"#));
    assert!(w.on_json(r#"{"type":"term.attached","tab_id":8,"error":"no_terminal"}"#));
    assert_eq!(w.state(), StreamState::Closed);
}
