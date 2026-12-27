//! The links by themselves, over real sockets and pipes, with a test in the core's place. Whoever is let in, and with a real
//! core, is in `tests/it/hello.rs`.

use std::{
    fs::File,
    io::{Read, Write},
};

use deckhand_core::{
    engine::io::OnChannel,
    limits::{INBOX_BYTES_MAX, INBOX_MESSAGES_MAX, OUTBOX_VIEW_BYTES_MAX},
};
use deckhand_os::{fd, sock};
use deckhand_protocol::{
    frame::Frame,
    limits::{FRAME_BYTES_MAX, HELLO_BYTES_MAX},
    stream::{Incoming, Streamed},
};
use proptest::prelude::*;

use super::*;

/// Why the core ends a link here.
const LAST: &[u8] = b"why";
const NOBODY: Peer = Peer::Program { line: vec![], ours: None };

#[derive(Debug, Clone, PartialEq)]
enum Heard {
    Message(Vec<u8>),
    /// All of a stream.
    Stream(Vec<u8>),
}

/// The other end of a link. Neither of its two waits.
struct Client {
    link: LinkId,
    has_frames: bool,
    write: Option<File>,
    read: Option<File>,
    /// What the system hasn't taken yet.
    to_write: Vec<u8>,
    bytes: Vec<u8>,
    /// No line ends before this. (Much comes in small pieces on macOS: gone through again with each, 3 MiB took two seconds.)
    looked: usize,
    streams: BTreeMap<Channel, Vec<u8>>,
    heard: Vec<Heard>,
    /// The link has ended.
    is_over: bool,
}

impl Client {
    fn say(&mut self, message: &[u8]) {
        if self.has_frames {
            Frame::Message(message).write(&mut self.to_write);
        } else {
            self.to_write.extend_from_slice(message);
            self.to_write.push(b'\n');
        }
        self.write(usize::MAX);
    }
    /// Writes so much of what waits, if it goes. How much that was.
    fn write(&mut self, most: usize) -> usize {
        let Some(write) = &mut self.write else { return 0 };
        let count = most.min(self.to_write.len());
        let done = write.write(&self.to_write[..count]).unwrap_or(0);
        self.to_write.drain(..done);
        done
    }
    /// Reads all that is there, but no more than this.
    fn hear(&mut self, most: usize) {
        let mut into = vec![0; most.min(1 << 20)];
        let mut left = most;
        while left > 0
            && let Some(read) = &mut self.read
        {
            let count = left.min(into.len());
            match read.read(&mut into[..count]) {
                Ok(0) => {
                    self.is_over = true;
                    break;
                }
                Ok(count) => {
                    self.bytes.extend_from_slice(&into[..count]);
                    left -= count;
                }
                Err(e) if e.kind() == ErrorKind::WouldBlock => break,
                Err(e) => panic!("{e}"),
            }
        }
        loop {
            let count = if self.has_frames {
                let Some((frame, count)) = Frame::split(&self.bytes, FRAME_BYTES_MAX).unwrap() else { break };
                match frame {
                    Frame::Message(message) => self.heard.push(Heard::Message(message.into())),
                    Frame::Data { channel, offset, bytes } => {
                        let stream = self.streams.entry(channel).or_default();
                        assert_eq!(offset as usize, stream.len());
                        stream.extend_from_slice(bytes);
                    }
                    Frame::Close { channel } => self.heard.push(Heard::Stream(self.streams.remove(&channel).expect("it had begun"))),
                    other => panic!("{other:?}"),
                }
                count
            } else {
                let Some(more) = self.bytes[self.looked..].iter().position(|byte| *byte == b'\n') else {
                    self.looked = self.bytes.len();
                    break;
                };
                let end = std::mem::take(&mut self.looked) + more;
                self.heard.push(Heard::Message(self.bytes[..end].into()));
                end + 1
            };
            self.bytes.drain(..count);
        }
    }
    fn hang_up(&mut self) {
        (self.write, self.read) = (None, None);
    }
    /// It still listens.
    fn say_no_more(&mut self) {
        if let Some(write) = self.write.take() {
            let _ = rustix::net::shutdown(&write, rustix::net::Shutdown::Write); // (a pipe is closed now)
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Over {
    Socket,
    Pipes,
}

/// The two ends of a link.
fn ends(over: Over) -> (ByteStream, File, File) {
    match over {
        Over::Socket => {
            let (here, there) = sock::pair().unwrap();
            // (as little as macOS keeps for one. Linux would keep 200 KB)
            rustix::net::sockopt::set_socket_send_buffer_size(&here, 8 << 10).unwrap();
            (ByteStream::socket(here).unwrap(), there.try_clone().unwrap().into(), there.into())
        }
        Over::Pipes => {
            let ((read, to), (from, write)) = (fd::pipe().unwrap(), fd::pipe().unwrap());
            (ByteStream::pipes(read, write).unwrap(), to.into(), from.into())
        }
    }
}

/// The links, and what a core would have heard of them.
struct Desk {
    links: Links,
    opened: u64,
    heard: Vec<(LinkId, What)>,
    /// How many events came in the last round.
    round: usize,
}
#[derive(Debug, Clone, PartialEq)]
enum What {
    Opened,
    Said(Vec<u8>),
    Closed { by_them: bool },
    Room,
    OnChannel(OnChannel),
    Flows,
}

/// How long each link of these tests has for its last words.
const SHORT_LAST_WORDS: Duration = Duration::from_millis(300);

impl Desk {
    fn new() -> Self {
        // SAFETY: a system call without conditions. Whatever breaks here, this program ends: no test has one desk for so long.
        unsafe { libc::alarm(80) };
        let links = Links::new().unwrap();
        links.set_last_words(SHORT_LAST_WORDS);
        Self { links, opened: 0, heard: vec![], round: 0 }
    }
    fn open(&mut self, over: Over, has_frames: bool) -> Client {
        let (stream, write, read) = ends(over);
        assert!(self.links.door().open(stream, NOBODY));
        self.opened += 1;
        Client { link: LinkId(self.opened), has_frames, write: Some(write), read: Some(read), to_write: vec![], bytes: vec![], looked: 0, streams: BTreeMap::new(), heard: vec![], is_over: false }
    }
    fn round(&mut self) {
        self.waits(Duration::ZERO);
    }
    fn waits(&mut self, most: Duration) {
        self.links.wait(Some(most), None).unwrap();
        self.links.hear(false);
        self.round = 0;
        while let Some(event) = self.links.next() {
            self.round += 1;
            self.heard.push(match event {
                Event::Opened { link, .. } => (link, What::Opened),
                Event::Said { link, bytes } => (link, What::Said(bytes)),
                Event::Closed { link, by_them } => (link, What::Closed { by_them }),
                Event::OnChannel { link, said, .. } => (link, What::OnChannel(said)),
                Event::Room { link } => (link, What::Room),
                Event::Flows { link } => (link, What::Flows),
                Event::Done { .. } | Event::Holder(_) | Event::OnDisk(_) | Event::Deadline => unreachable!("not of a link"),
            });
        }
        self.links.check();
    }
    fn of(&self, link: LinkId) -> Vec<What> {
        self.heard.iter().filter(|(of, _)| *of == link).map(|(_, what)| what.clone()).collect()
    }
    /// What it said, until its end.
    fn said(&self, link: LinkId) -> Vec<Vec<u8>> {
        self.of(link).into_iter().filter_map(|what| if let What::Said(bytes) = what { Some(bytes) } else { None }).collect()
    }
    /// Until it is so. Everybody reads what there is meanwhile.
    fn until(&mut self, what: &str, clients: &mut [&mut Client], is_so: impl Fn(&Self, &[&mut Client]) -> bool) {
        let begin = Instant::now();
        while !is_so(self, clients) {
            assert!(begin.elapsed() < Duration::from_secs(40), "never: {what}. {:?}", self.heard.last());
            self.waits(Duration::from_millis(1));
            clients.iter_mut().for_each(|client| {
                client.write(usize::MAX);
                client.hear(usize::MAX);
            });
        }
    }
}

// ---- any history

#[derive(Debug, Clone)]
enum Act {
    /// So many bytes long, and so much of it goes now.
    Say(usize, usize, usize),
    Write(usize, usize),
    Hear(usize, usize),
    SayNoMore(usize),
    HangUp(usize),
    /// Nobody could read on after this.
    Break(usize),
    Send(usize, usize),
    Call(usize, usize),
    Stream(usize, usize),
    Drop(usize),
    Round,
}

fn act() -> impl Strategy<Value = Act> {
    let who = 0..4usize;
    let long = || prop_oneof![8 => 1..60usize, 2 => 1000..HELLO_BYTES_MAX as usize, 1 => 100_000..700_000usize];
    prop_oneof![
        6 => (who.clone(), long(), long()).prop_map(|(who, long, now)| Act::Say(who, long, now)),
        3 => (who.clone(), long()).prop_map(|(who, most)| Act::Write(who, most)),
        3 => (who.clone(), long()).prop_map(|(who, most)| Act::Hear(who, most)),
        1 => who.clone().prop_map(Act::SayNoMore),
        1 => who.clone().prop_map(Act::HangUp),
        1 => who.clone().prop_map(Act::Break),
        4 => (who.clone(), long()).prop_map(|(who, long)| Act::Send(who, long)),
        1 => (who.clone(), long()).prop_map(|(who, long)| Act::Call(who, long)),
        // (longer than what goes in one round and what the system keeps, so that much happens in the middle of one)
        2 => (who.clone(), prop_oneof![long(), 500_000..900_000usize]).prop_map(|(who, long)| Act::Stream(who, long)),
        1 => who.prop_map(Act::Drop),
        8 => Just(Act::Round),
    ]
}

/// What the core says to a link.
#[derive(Debug, Clone, Copy, PartialEq)]
enum How {
    /// It may go between two pieces of a stream, so before the end of one that was sent before it. Nothing else overtakes anything.
    Message,
    Call,
    Stream,
    Last,
}

/// What a link was told and has said, as it should be.
#[derive(Default)]
struct Model {
    /// The messages, and where each ends in all that is written.
    said: Vec<(Vec<u8>, usize)>,
    /// All bytes that were to be written, and those that were.
    bytes: usize,
    written: usize,
    /// Where what can't be read begins, and by when that can be seen.
    broke: Option<usize>,
    breaks_at: usize,
    hung_up: bool,
    was_dropped: bool,
    /// In the order in which it was sent.
    told: Vec<(How, Heard)>,
}

fn text(long: usize, n: usize) -> Vec<u8> {
    let mut text = format!("{n}:").into_bytes();
    text.resize(long.max(text.len()), b'a' + (n % 26) as u8);
    text
}

/// What anybody says to anybody, in whatever pieces it comes, and whoever ends it when: each hears all of it, in its order, up
/// to the end, and hears of the end once.
fn any_history(kinds: [(Over, bool); 4], acts: &[Act]) {
    let mut desk = Desk::new();
    let mut clients: Vec<_> = kinds.map(|(over, has_frames)| desk.open(over, has_frames)).into();
    let mut models: Vec<Model> = (0..4).map(|_| Model::default()).collect();
    desk.round();
    let mut n = 0;
    let mut bus = desk.links.clone();
    let write = |client: &mut Client, model: &mut Model, most: usize| model.written += client.write(most);
    for act in acts {
        n += 1;
        match *act {
            Act::Say(who, long, now) if clients[who].write.is_some() && models[who].broke.is_none() => {
                let (client, model) = (&mut clients[who], &mut models[who]);
                let message = text(if model.said.is_empty() { long.min(HELLO_BYTES_MAX as usize - 1) } else { long }, n);
                let before = client.to_write.len();
                if client.has_frames {
                    Frame::Message(&message).write(&mut client.to_write)
                } else {
                    client.to_write.extend([&message[..], b"\n"].concat())
                }
                model.bytes += client.to_write.len() - before;
                model.said.push((message, model.bytes));
                write(client, model, now);
            }
            Act::Write(who, most) => write(&mut clients[who], &mut models[who], most),
            Act::Hear(who, most) => clients[who].hear(most),
            Act::SayNoMore(who) => {
                clients[who].say_no_more();
                models[who].hung_up = true;
            }
            Act::HangUp(who) => {
                clients[who].hang_up();
                models[who].hung_up = true;
            }
            // (a line is only broken if it is too long. 16 MiB of it, after the hello, would take too long here)
            Act::Break(who) if clients[who].write.is_some() && models[who].broke.is_none() && (clients[who].has_frames || models[who].said.is_empty()) => {
                let (client, model) = (&mut clients[who], &mut models[who]);
                let bad = if client.has_frames { [0, 0, 0, 0, 7, 255, 255, 255, 255].to_vec() } else { vec![b'x'; HELLO_BYTES_MAX as usize + 1] };
                model.breaks_at = model.bytes + bad.len();
                model.broke = Some(model.bytes);
                client.to_write.extend(bad);
                write(client, model, usize::MAX);
            }
            // (the core says nothing before it has heard a hello)
            Act::Send(who, _) | Act::Call(who, _) | Act::Stream(who, _) if desk.said(clients[who].link).is_empty() => {}
            Act::Send(who, long) | Act::Call(who, long) => {
                let message = text(long, n);
                let (how, sent) = if matches!(act, Act::Send(..)) { (How::Message, bus.send(clients[who].link, message.clone())) } else { (How::Call, bus.call(clients[who].link, message.clone())) };
                if sent == Sent::Yes {
                    models[who].told.push((how, Heard::Message(message)));
                }
            }
            Act::Stream(who, long) => {
                let bytes = text(long, n);
                // (whoever speaks lines gets none)
                if bus.stream(clients[who].link, Channel::new(n as u32).unwrap(), bytes.clone().into()) == Sent::Yes && clients[who].has_frames {
                    models[who].told.push((How::Stream, Heard::Stream(bytes)));
                }
            }
            Act::Drop(who) => {
                bus.end_link(clients[who].link, LAST.into());
                if !models[who].was_dropped && !desk.of(clients[who].link).iter().any(|what| matches!(what, What::Closed { .. })) {
                    models[who].was_dropped = true;
                    models[who].told.push((How::Last, Heard::Message(LAST.into())));
                }
            }
            Act::Round => desk.round(),
            Act::Say(..) | Act::Break(_) => {}
        }
    }
    // Whoever hasn't ended it yet says the rest, reads everything and hangs up.
    let begin = Instant::now();
    while desk.links.count() > 0 {
        assert!(begin.elapsed() < Duration::from_secs(40), "{} links don't end", desk.links.count());
        desk.waits(Duration::from_millis(1));
        for (client, model) in clients.iter_mut().zip(&mut models) {
            write(client, model, usize::MAX);
            client.hear(usize::MAX);
            let has_all = model.written == 0 || client.heard.len() >= model.told.len();
            if client.to_write.is_empty() && has_all && client.write.is_some() {
                client.say_no_more();
                model.hung_up = true;
            }
            if client.is_over {
                client.hang_up();
            }
        }
    }
    for (client, model) in clients.iter().zip(&models) {
        let told = desk.of(client.link);
        let said = desk.said(client.link);
        let whole = model.said.iter().filter(|(_, end)| *end <= model.written && model.broke.is_none_or(|broke| *end <= broke)).map(|(message, _)| message.clone()).collect::<Vec<_>>();
        let Some(What::Closed { by_them }) = told.last() else { panic!("its end is the last: {told:?}") };
        assert_eq!((told[0].clone(), told.iter().filter(|what| matches!(what, What::Opened | What::Closed { .. })).count()), (What::Opened, 2));
        if model.was_dropped {
            assert!(!by_them && whole.starts_with(&said));
        } else {
            let has_broken = model.broke.is_some() && model.written >= model.breaks_at;
            assert_eq!((said.len(), said == whole, *by_them), (whole.len(), true, !has_broken), "{:?}", client.link);
        }
        // Whoever read to the end has everything that was on its way.
        if client.is_over {
            // (whoever never said anything can't be told anything)
            let mut told = if model.written > 0 { model.told.clone() } else { vec![] };
            if model.broke.is_some() && client.heard.len() > told.len() {
                told.push((How::Last, client.heard.last().unwrap().clone())); // (why it was ended)
            }
            assert_eq!(client.heard.len(), told.len());
            let at: Vec<_> = told.iter().map(|(_, what)| client.heard.iter().position(|heard| heard == what).expect("it was sent, so it is heard")).collect();
            for (before, then) in (0..told.len()).flat_map(|then| (0..then).map(move |before| (before, then))) {
                let may_overtake = (told[before].0, told[then].0) == (How::Stream, How::Message);
                assert!(at[before] < at[then] || may_overtake, "{:?} came before {:?}", told[then].0, told[before].0);
            }
            assert!(client.bytes.is_empty() && client.streams.is_empty(), "and nothing is cut off");
        }
    }
}

/// So many cases by day. A long test says more with `PROPTEST_CASES`.
fn by_day(few: u32) -> u32 {
    match ProptestConfig::default().cases {
        256 => few,
        many => many,
    }
}
#[test]
#[ignore = "the same for long: many more histories"]
fn each_at_length() {
    let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("link::tests::everybody_hears").env("PROPTEST_CASES", "1000").status().unwrap();
    assert!(done.success(), "{done}");
}
proptest! {
    #![proptest_config(ProptestConfig { cases: by_day(40), max_shrink_time: 30_000, ..ProptestConfig::default() })]
    #[test]
    fn everybody_hears_all_of_it_up_to_the_end(kinds in prop::array::uniform4((prop_oneof![Just(Over::Socket), Just(Over::Pipes)], any::<bool>())), acts in prop::collection::vec(act(), 1..60)) {
        any_history(kinds, &acts);
    }
}

// ---- one thing each

const EVERY_KIND: [(Over, bool); 4] = [(Over::Socket, true), (Over::Socket, false), (Over::Pipes, true), (Over::Pipes, false)];

/// What is written waits for the other end, which reads nothing. The core drops it, and has nothing to do with it any more.
#[test]
fn whoever_reads_nothing_is_closed_soon_after_the_end() {
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let mut silent = desk.open(over, has_frames);
        let mut other = desk.open(over, has_frames);
        silent.say(b"hello");
        desk.until("it says hello", &mut [], |desk, _| !desk.said(LinkId(1)).is_empty());
        let mut bus = desk.links.clone();
        while bus.send(silent.link, vec![b'x'; 1 << 20]) == Sent::Yes {}
        bus.end_link(silent.link, LAST.into());
        assert_eq!(bus.send(silent.link, b"more".into()), Sent::No);
        let begin = Instant::now();
        desk.round();
        assert_eq!(desk.of(LinkId(1)).last(), Some(&What::Closed { by_them: false }), "the core hears of it at once");
        // It is closed in the first round that begins when its time is up. (That says nothing of how fast this machine is.)
        let (heard, mut round) = (Instant::now(), Instant::now());
        while desk.links.count() == 2 {
            assert!(round <= heard + SHORT_LAST_WORDS, "it is still there after {:?}", round - heard);
            round = Instant::now();
            desk.waits(Duration::from_millis(1));
            other.hear(usize::MAX);
        }
        assert!(begin.elapsed() >= SHORT_LAST_WORDS, "{:?}", begin.elapsed());
        assert!(!other.is_over);
        silent.hear(usize::MAX);
        assert!(silent.is_over, "and hears that, once it reads");
    }
}

/// It is ended in the middle of a stream. Why comes behind all of that, and behind it nothing.
#[test]
fn the_last_word_is_the_last() {
    for over in [Over::Socket, Over::Pipes] {
        let mut desk = Desk::new();
        desk.links.set_last_words(LAST_WORDS); // (it has much to read)
        let mut client = desk.open(over, true);
        client.say(b"hello");
        desk.until("it says hello", &mut [], |desk, _| !desk.said(LinkId(1)).is_empty());
        let (mut bus, large, channel) = (desk.links.clone(), text(3 << 20, 1), Channel::new(1).unwrap());
        assert_eq!(bus.stream(client.link, channel, large.clone().into()), Sent::Yes);
        while client.streams.get(&channel).is_none_or(|stream| stream.len() < 1 << 20) {
            desk.round();
            client.hear(100_000);
        }
        assert_eq!(bus.send(client.link, b"between".into()), Sent::Yes);
        bus.end_link(client.link, LAST.into());
        desk.until("it has heard all", &mut [&mut client], |_, clients| clients[0].is_over);
        // (each frame in the order in which it came)
        assert!(client.heard == [Heard::Message(b"between".into()), Heard::Stream(large), Heard::Message(LAST.into())] && client.streams.is_empty(), "{:?} came", client.heard.len());
    }
}

/// The inbox was full with one large message, and with that heard it is empty. The next one has come long ago, so nothing wakes
/// the core for it but the core.
#[test]
fn what_had_no_room_is_heard_without_a_wake() {
    const LONG: Duration = Duration::from_secs(20);
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let mut client = desk.open(over, has_frames);
        client.say(b"hello");
        desk.until("it is there", &mut [], |desk, _| !desk.said(LinkId(1)).is_empty());
        let (large, mut bytes) = (vec![b'x'; INBOX_BYTES_MAX], vec![]);
        for message in [&large[..], b"next"] {
            if has_frames { Frame::Message(message).write(&mut bytes) } else { bytes.extend([message, b"\n"].concat()) }
        }
        // The end of the one comes with all of the other.
        let (most, rest) = bytes.split_at(bytes.len() - 100);
        let mut written = 0;
        while desk.links.0.borrow().links[&client.link].reading.waiting() < most.len() {
            written += client.write.as_mut().unwrap().write(&most[written..]).unwrap_or(0);
            desk.round();
        }
        client.write.as_mut().unwrap().write_all(rest).unwrap();
        let begin = Instant::now();
        desk.waits(LONG);
        assert!(desk.said(client.link)[1..] == [large], "one at a time");
        desk.waits(LONG);
        assert_eq!(desk.said(client.link)[2..], [b"next"]);
        assert!(begin.elapsed() < LONG / 2, "{:?}", begin.elapsed());
    }
}

/// It is refused with much more of it behind its hello. None of that is heard, and nothing of it keeps the core busy.
#[test]
fn whoever_is_refused_takes_what_they_said_with_them() {
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let mut client = desk.open(over, has_frames);
        for _ in 0..51 {
            if has_frames { Frame::Message(b"x").write(&mut client.to_write) } else { client.to_write.extend(b"x\n") }
        }
        client.write(usize::MAX);
        client.say_no_more();
        desk.until("it says hello", &mut [], |desk, _| desk.said(LinkId(1)).len() == 1);
        desk.links.clone().end_link(client.link, LAST.into());
        desk.until("it is gone", &mut [&mut client], |desk, _| desk.links.count() == 0);
        assert_eq!((client.heard, desk.of(LinkId(1)).len()), (vec![Heard::Message(LAST.into())], 3), "{over:?}");
        let begin = Instant::now();
        desk.waits(Duration::from_millis(50));
        assert!(begin.elapsed() >= Duration::from_millis(50), "it doesn't sleep");
    }
}

/// An answer that has come is heard before a deadline, however much came before it. Nothing is that comes after.
#[test]
fn all_that_was_read_is_heard_before_a_deadline() {
    for (over, has_frames) in EVERY_KIND {
        for before in [0, 1, INBOX_MESSAGES_MAX - 1, INBOX_MESSAGES_MAX, INBOX_MESSAGES_MAX + 1, INBOX_MESSAGES_MAX + 100] {
            let mut desk = Desk::new();
            let [mut client, mut other] = [(); 2].map(|()| desk.open(over, has_frames));
            [&mut client, &mut other].into_iter().for_each(|client| client.say(b"hello"));
            desk.until("they are there", &mut [], |desk, _| (1..=2).all(|link| !desk.said(LinkId(link)).is_empty()));
            let mut all = vec![];
            for message in std::iter::repeat_n(&b"x"[..], before).chain([&b"answer"[..]]) {
                if has_frames { Frame::Message(message).write(&mut all) } else { all.extend([message, b"\n"].concat()) }
            }
            client.to_write = all;
            assert!(client.write(usize::MAX) > 0 && client.to_write.is_empty(), "the system takes all of it at once");
            desk.links.wait(Some(Duration::ZERO), None).unwrap();
            desk.links.hear(true);
            let mut said = vec![];
            while let Some(event) = desk.links.next() {
                let Event::Said { link, bytes } = event else { panic!("{event:?}") };
                assert_eq!(link, client.link, "it came too late");
                said.push(bytes);
                other.say(b"more");
                client.say(b"more");
            }
            assert_eq!((said.len(), said.last().map(Vec::as_slice)), (before + 1, Some(&b"answer"[..])), "{over:?}, {before} before it");
        }
    }
}

/// They have hung up, and before the core had heard all that they said, it ended the link itself.
#[test]
fn whom_the_core_ended_did_not_end_it() {
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let mut client = desk.open(over, has_frames);
        [&b"hello"[..], b"one", b"two", b"three"].into_iter().for_each(|message| client.say(message));
        client.say_no_more();
        desk.until("it says one", &mut [], |desk, _| desk.said(LinkId(1)).len() == 2);
        assert_eq!(desk.links.0.borrow().links[&client.link].comes, Comes::HungUp);
        desk.links.clone().end_link(client.link, LAST.into());
        desk.round();
        assert_eq!(desk.of(client.link)[2..], [What::Said(b"one".into()), What::Closed { by_them: false }]);
    }
}

/// The core sleeps while there is nothing to do, whatever state a link is in.
#[test]
fn nobody_keeps_the_core_awake() {
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let mut clients: Vec<_> = (0..6).map(|_| desk.open(over, has_frames)).collect();
        let (mut bus, stuck) = (desk.links.clone(), vec![b'x'; 4 << 20]);
        clients.iter_mut().for_each(|client| client.say(b"hello"));
        desk.until("they are there", &mut [], |desk, _| (1..=6).all(|link| !desk.said(LinkId(link)).is_empty()));
        // The first is idle. One doesn't read, one is half gone, and one is gone altogether. The core drops two, of which one
        // reads nothing.
        for client in [1, 2, 5] {
            assert_eq!(bus.send(clients[client].link, stuck.clone()), Sent::Yes);
        }
        clients[2].say_no_more();
        clients[3].hang_up();
        bus.end_link(clients[4].link, LAST.into());
        bus.end_link(clients[5].link, LAST.into());
        (0..20).for_each(|_| desk.waits(Duration::from_millis(1)));
        let (begin, mut rounds) = (Instant::now(), 0);
        while begin.elapsed() < SHORT_LAST_WORDS + Duration::from_millis(100) || desk.links.count() > 2 {
            desk.waits(Duration::from_millis(100));
            rounds += 1;
            assert!(rounds < 20, "{over:?}: {rounds} rounds, and {} links", desk.links.count());
        }
        assert_eq!(desk.links.count(), 2, "the idle one, and the one that doesn't read");
    }
}

/// One doesn't read, one says things as fast as it can, and the wake pipe is full. Whoever says something now is heard in the
/// next round, whatever that is: a command, or the window's answer to what the core asked it for that command.
#[test]
fn a_flood_and_a_full_link_cost_nobody_a_round() {
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let [mut stalled, mut flood, mut window, mut third] = [(); 4].map(|()| desk.open(over, has_frames));
        let mut bus = desk.links.clone();
        [&mut stalled, &mut flood, &mut window, &mut third].into_iter().for_each(|client| client.say(b"hello"));
        desk.until("they are there", &mut [], |desk, _| (1..=4).all(|link| !desk.said(LinkId(link)).is_empty()));
        while bus.send(stalled.link, vec![b'x'; 1 << 20]) == Sent::Yes {}
        let waker = desk.links.waker();
        let much = (0..2000).map(|n| text(300, n)).collect::<Vec<_>>();
        for n in 0..150 {
            while flood.to_write.len() < 1 << 20 {
                much.iter().for_each(|message| flood.say(message));
            }
            flood.write(usize::MAX);
            stalled.say(b"and so on");
            (0..100_000).take_while(|_| n % 50 == 0).for_each(|_| waker.wake());
            let [command, call, answer, result] = ["command", "call", "answer", "result"].map(|what| format!("{what} {n}").into_bytes());
            let heard = |desk: &mut Desk, client: &Client, message: &[u8]| {
                desk.round();
                assert_eq!(desk.of(client.link).last(), Some(&What::Said(message.into())), "in round {n}");
                assert!(desk.round <= 4, "one message of each: {}", desk.round);
            };
            third.say(&command);
            heard(&mut desk, &third, &command);
            assert_eq!(bus.call(window.link, call.clone()), Sent::Yes);
            desk.round();
            window.hear(usize::MAX);
            assert_eq!(window.heard.last(), Some(&Heard::Message(call)));
            window.say(&answer);
            heard(&mut desk, &window, &answer);
            assert_eq!(bus.send(third.link, result.clone()), Sent::Yes);
            desk.round();
            third.hear(usize::MAX);
            assert_eq!(third.heard.last(), Some(&Heard::Message(result)));
        }
        let heard = &desk.said(flood.link)[1..];
        assert!(heard.len() > 2 * INBOX_MESSAGES_MAX && heard.iter().eq(much.iter().cycle().take(heard.len())), "all of it is heard, once and in its order");
        // What it has said beyond its share still waits with the system, and not here.
        let mut all = desk.links.0.borrow_mut();
        let waits = std::iter::from_fn(|| all.inbox.take(flood.link)).count();
        assert!(waits <= INBOX_MESSAGES_MAX + AT_ONCE / 300 && all.links[&flood.link].reading.waiting() <= AT_ONCE, "{waits} messages");
    }
}

/// The core has ended. Whoever reads has all of it, and nobody is waited for who doesn't.
#[test]
fn at_the_end_everybody_has_what_was_on_its_way() {
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let [mut reads, mut stalled, mut gone] = [(); 3].map(|()| desk.open(over, has_frames));
        [&mut reads, &mut stalled, &mut gone].into_iter().for_each(|client| client.say(b"hello"));
        desk.until("they are there", &mut [], |desk, _| (1..=3).all(|link| !desk.said(LinkId(link)).is_empty()));
        let mut bus = desk.links.clone();
        // (more than a socket or a pipe keeps, and so little that also somebody very slow has it in time)
        let large = text(70 << 10, 1);
        [1, 2, 3].into_iter().for_each(|link| assert_eq!(bus.send(LinkId(link), large.clone()), Sent::Yes));
        gone.hang_up();
        let begin = Instant::now();
        let reader = thread::spawn(move || {
            while !reads.is_over {
                assert!(begin.elapsed() < Duration::from_secs(40));
                reads.hear(usize::MAX);
            }
            (reads.heard, begin.elapsed(), reads.bytes.len())
        });
        part(&desk.links, None, Instant::now() + SHORT_LAST_WORDS).unwrap();
        let took = begin.elapsed();
        let (heard, read_in, cut_off) = reader.join().unwrap();
        assert!(heard == [Heard::Message(large)], "{over:?}, frames {has_frames}: {} came, and {cut_off} bytes of the next, in {read_in:?}", heard.len());
        assert!(read_in < took && took >= SHORT_LAST_WORDS, "who reads waits for nobody who doesn't: {read_in:?}, {took:?}");
        let (late, _write, _read) = ends(over);
        desk.links.door().open(late, NOBODY);
        desk.round();
        assert_eq!(desk.links.count(), 0, "nobody comes in any more");
    }
}

/// Between its pieces there is room for others, on the same link too.
#[test]
fn a_large_stream_holds_up_nobody() {
    for over in [Over::Socket, Over::Pipes] {
        let mut desk = Desk::new();
        let mut client = desk.open(over, true);
        client.say(b"hello");
        desk.until("it is there", &mut [], |desk, _| !desk.said(LinkId(1)).is_empty());
        let mut bus = desk.links.clone();
        let (large, second) = (text(3 << 20, 1), text(100_000, 2));
        let of = Streamed::new(Channel::MIN, &large);
        assert_eq!(bus.view(client.link, b"view".into(), Some((Channel::MIN, large.clone().into()))), Sent::Yes);
        assert_eq!(bus.send(client.link, b"answer".into()), Sent::Yes);
        assert_eq!((bus.view(client.link, b"after".into(), None), bus.send(client.link, b"last".into())), (Sent::Yes, Sent::Yes));
        assert_eq!(bus.stream(client.link, Channel::new(2).unwrap(), second.clone().into()), Sent::Yes);
        desk.until("the answer", &mut [&mut client], |_, clients| clients[0].heard.len() >= 2);
        assert_eq!(client.heard, [b"view", &b"answer"[..]].map(|message| Heard::Message(message.into())));
        assert!(client.streams.get(&Channel::MIN).map_or(0, Vec::len) < large.len() / 2, "long before the end of the stream");
        desk.until("all of it", &mut [&mut client], |_, clients| clients[0].heard.len() >= 6);
        let mut incoming = Incoming::new(of, large.len() as u64).unwrap();
        let [_, _, Heard::Stream(bytes), after, last, Heard::Stream(second_bytes)] = &client.heard[..] else { panic!("{} came", client.heard.len()) };
        incoming.piece(0, bytes).unwrap();
        assert!(incoming.done().is_ok() && *second_bytes == second);
        assert_eq!([after, last], [&Heard::Message(b"after".into()), &Heard::Message(b"last".into())], "no view goes between the pieces of one");
    }
}

/// Not its change, and not what the core asks about that. An answer that is about none does.
#[test]
fn nothing_of_a_view_goes_between_the_parts_of_another() {
    for over in [Over::Socket, Over::Pipes] {
        let mut desk = Desk::new();
        let mut client = desk.open(over, true);
        client.say(b"hello");
        desk.until("it is there", &mut [], |desk, _| !desk.said(LinkId(1)).is_empty());
        let mut bus = desk.links.clone();
        let large = text(3 << 20, 1);
        assert_eq!(bus.view(client.link, b"view".into(), Some((Channel::MIN, large.clone().into()))), Sent::Yes);
        assert_eq!(bus.send(client.link, b"answer".into()), Sent::Yes);
        // (its first pieces are on their way)
        desk.round();
        assert_eq!((bus.view(client.link, b"change".into(), None), bus.call(client.link, b"call".into())), (Sent::Yes, Sent::Yes));
        desk.until("all of it", &mut [&mut client], |_, clients| clients[0].heard.len() >= 5);
        let heard = [b"view", &b"answer"[..]].map(|message| Heard::Message(message.into())).into_iter().chain([Heard::Stream(large)]);
        let heard: Vec<_> = heard.chain([b"change", &b"call"[..]].map(|message| Heard::Message(message.into()))).collect();
        let order: Vec<_> = client.heard.iter().map(|heard| if let Heard::Message(message) = heard { String::from_utf8_lossy(message).into() } else { "a stream".to_string() }).collect();
        assert!(client.heard == heard, "{order:?}");
    }
}

/// Two that connect one after the other, and the second is known sooner. The core hears of it first, and still knows that it is the
/// one that was opened last.
#[test]
fn a_link_has_its_number_from_when_it_was_opened() {
    let place = tempfile::Builder::new().prefix("dh").permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700)).tempdir_in("/tmp").unwrap();
    let path = place.path().join(deckhand_os::places::CORE_SOCKET);
    let listening = sock::listen(&path).unwrap();
    let mut desk = Desk::new();
    let (goes_on, waits) = mpsc::channel();
    let opens = |looks: Box<dyn FnOnce() + Send>| {
        let theirs = sock::connect(&path).unwrap();
        let ours = sock::accept(&listening).unwrap();
        let opener = Opener::of(&ours).unwrap();
        desk.links.0.borrow_mut().look_at(ByteStream::Socket(ours), opener, move |_| {
            looks();
            Err("this is a test")
        });
        File::from(theirs)
    };
    let mut clients = [Box::new(move || waits.recv_timeout(Duration::from_secs(40)).unwrap()) as Box<dyn FnOnce() + Send>, Box::new(|| {})].map(opens);
    clients.iter_mut().zip(["first\n", "second\n"]).for_each(|(client, says)| client.write_all(says.as_bytes()).unwrap());
    desk.until("the second is heard", &mut [], |desk, _| desk.heard == [(LinkId(2), What::Opened), (LinkId(2), What::Said(b"second".into()))]);
    goes_on.send(()).unwrap();
    desk.until("the first is heard", &mut [], |desk, _| desk.heard[2..] == [(LinkId(1), What::Opened), (LinkId(1), What::Said(b"first".into()))]);
}

/// Not even a program that has the link from it, whether that still runs or not. (Linux names whoever connected, for good, but
/// has no window either.)
#[cfg(target_os = "macos")]
#[test]
fn nobody_but_the_window_speaks_on_its_link() {
    use std::process::{Command, Stdio};
    let place = tempfile::Builder::new().prefix("dh").permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700)).tempdir_in("/tmp").unwrap();
    let listening = sock::listen(&place.path().join(deckhand_os::places::CORE_SOCKET)).unwrap();
    let mut desk = Desk::new();
    let opens = |desk: &mut Desk| {
        let socket = sock::connect(&place.path().join(deckhand_os::places::CORE_SOCKET)).unwrap();
        let here = sock::accept(&listening).unwrap();
        let window = Some(Opener::of(&here).unwrap());
        let arrival = Arrival { stream: ByteStream::Socket(here), peer: NOBODY, name: "the window".into(), window, was_looked_at: None };
        desk.links.door().arrivals.send(arrival).unwrap();
        desk.opened += 1;
        let (write, read) = (Some(socket.try_clone().unwrap().into()), Some(socket.into()));
        let mut client = Client { link: LinkId(desk.opened), has_frames: false, write, read, to_write: vec![], bytes: vec![], looked: 0, streams: BTreeMap::new(), heard: vec![], is_over: false };
        client.say(b"hello");
        let link = client.link;
        desk.until("it is there", &mut [], |desk, _| !desk.said(link).is_empty());
        client
    };
    for stays in [true, false] {
        let mut window = opens(&mut desk);
        let link = window.link;
        let output = Stdio::from(window.write.as_ref().unwrap().try_clone().unwrap());
        // (it ends when its input does: with this test, at the latest)
        let mut child = Command::new("/bin/sh").args(["-c", if stays { "echo theirs; read x" } else { "echo theirs" }]).stdin(Stdio::piped()).stdout(output).spawn().unwrap();
        if !stays {
            assert!(child.wait().unwrap().success());
        }
        // (the window doesn't touch its end meanwhile, or macOS would name it again)
        desk.until("it has ended", &mut [], |desk, _| matches!(desk.of(link).last(), Some(What::Closed { .. })));
        desk.until("it is told", &mut [&mut window], |_, clients| clients[0].is_over);
        drop(child.stdin.take());
        child.wait().unwrap();
        assert_eq!(desk.of(link)[1..], [What::Said(b"hello".into()), What::Closed { by_them: false }], "stays: {stays}");
        let Some(Heard::Message(last)) = window.heard.last() else { panic!("it isn't told why") };
        assert!(String::from_utf8_lossy(last).contains("not_deckhand"));
    }
    // What it says before it hangs up counts, though nobody can say any more who that was.
    let mut window = opens(&mut desk);
    let link = window.link;
    window.say(b"last");
    window.hang_up();
    desk.until("it has ended", &mut [], |desk, _| matches!(desk.of(link).last(), Some(What::Closed { .. })));
    assert_eq!(desk.of(link)[1..], [What::Said(b"hello".into()), What::Said(b"last".into()), What::Closed { by_them: true }]);
}

/// The core gives the view that there is, when the reader comes to it, and is asked once.
#[test]
fn a_view_that_had_no_room_is_asked_for_once() {
    for (over, has_frames) in EVERY_KIND {
        let mut desk = Desk::new();
        let mut client = desk.open(over, has_frames);
        client.say(b"hello");
        desk.until("it is there", &mut [], |desk, _| !desk.said(LinkId(1)).is_empty());
        let mut bus = desk.links.clone();
        let change = vec![b'c'; OUTBOX_VIEW_BYTES_MAX / 4];
        // (the system takes some of it)
        let sent = (0..)
            .take_while(|_| {
                bus.view(client.link, change.clone(), None) == Sent::Yes && {
                    desk.round();
                    true
                }
            })
            .count();
        desk.round();
        assert_eq!(bus.send(client.link, b"answer".into()), Sent::Yes);
        assert!(!desk.of(client.link).contains(&What::Room), "it isn't its turn: what was on its way still is");
        desk.until("the core is asked", &mut [&mut client], |desk, _| desk.of(LinkId(1)).contains(&What::Room));
        (0..5).for_each(|_| desk.waits(Duration::from_millis(1)));
        assert_eq!(desk.of(client.link).iter().filter(|what| **what == What::Room).count(), 1);
        assert!(client.heard.len() < sent, "the changes behind it aren't sent any more");
        assert_eq!(bus.view(client.link, b"whole".into(), None), Sent::Yes);
        desk.until("all of it", &mut [&mut client], |_, clients| clients[0].heard.last() == Some(&Heard::Message(b"answer".into())));
        assert_eq!(client.heard[client.heard.len() - 2], Heard::Message(b"whole".into()));
    }
}

/// They wait until somebody has gone, and none of them is lost.
#[test]
fn with_too_many_links_the_next_ones_wait() {
    let (_, most) = many_descriptors();
    assert!(most as usize > 3 * HELD_MOST, "this machine lets a program have {most} descriptors");
    let mut desk = Desk::new();
    let mut clients = vec![];
    for _ in 0..HELD_MOST {
        clients.push(desk.open(Over::Socket, true));
        desk.round();
    }
    assert_eq!((desk.links.count(), desk.heard.len()), (HELD_MOST, HELD_MOST));
    let late = desk.open(Over::Socket, true);
    (0..5).for_each(|_| desk.round());
    assert_eq!(desk.of(late.link), []);
    clients[7].hang_up();
    desk.until("there is a place", &mut [], |desk, _| !desk.of(late.link).is_empty());
    assert_eq!(desk.links.count(), HELD_MOST);
}
/// Whoever connects waits with the system until there is one, the core doesn't try all the time, and says it in its log.
#[test]
fn without_a_descriptor_nobody_is_let_in_for_a_while() {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let place = tempfile::Builder::new().prefix("dh").permissions(std::os::unix::fs::PermissionsExt::from_mode(0o700)).tempdir_in("/tmp").unwrap();
    let mut desk = Desk::new();
    desk.links.listen(Some(sock::listen(&place.path().join(deckhand_os::places::CORE_SOCKET)).unwrap()));
    let comes = || sock::connect(&place.path().join(deckhand_os::places::CORE_SOCKET)).unwrap();
    let somebody = comes();
    let limit = getrlimit(Resource::Nofile);
    // (the next one gets the lowest number that is free, and there is none below this)
    let next = std::os::fd::AsRawFd::as_raw_fd(&rustix::io::dup(desk.links.0.borrow().wakes.as_fd()).unwrap());
    setrlimit(Resource::Nofile, Rlimit { current: Some(next as u64), ..limit }).unwrap();
    let (begin, mut rounds) = (Instant::now(), 0);
    while begin.elapsed() < 3 * LET_IN_AGAIN {
        desk.waits(LET_IN_AGAIN);
        rounds += 1;
    }
    setrlimit(Resource::Nofile, limit).unwrap();
    let notes = desk.links.notes();
    assert!(rounds < 12 && !notes.is_empty() && notes.iter().all(|note| note.contains("nobody can be let in")), "{rounds} rounds: {notes:?}");
    assert_eq!(desk.heard, []);
    // Linux keeps whoever waits. macOS hangs up on them, and they have to come again.
    let is_thrown_out = rustix::io::read(&somebody, &mut [0; 1]) == Ok(0);
    assert_eq!(is_thrown_out, cfg!(target_os = "macos"));
    let _again = is_thrown_out.then(comes);
    desk.until("there is one", &mut [], |desk, _| desk.heard == [(LinkId(1), What::Opened)]);
}

/// As many as this program may have. Each test is a process of its own. (what it had, and has now)
fn many_descriptors() -> (u64, u64) {
    use rustix::process::{Resource, Rlimit, getrlimit, setrlimit};
    let limit = getrlimit(Resource::Nofile);
    // (macOS says that there is no limit, and has one)
    let most = limit.maximum.unwrap_or(u64::MAX).min(10_240);
    setrlimit(Resource::Nofile, Rlimit { current: Some(most), ..limit }).unwrap();
    (limit.current.unwrap_or(0), most)
}

/// What waits here can't be taken back, so little does. Whoever reads gets all of it, in its order.
#[test]
fn a_terminal_goes_on_once_its_reader_does() {
    let channel = Channel::new(3).unwrap();
    for over in [Over::Socket, Over::Pipes] {
        let mut desk = Desk::new();
        let mut client = desk.open(over, true);
        client.say(b"hello");
        desk.until("it is there", &mut [], |desk, _| !desk.said(LinkId(1)).is_empty());
        let (link, mut bus, mut offset) = (client.link, desk.links.clone(), 0);
        let mut print = |bus: &mut Links| {
            let mut frame = vec![];
            Frame::Data { channel, offset, bytes: &[offset as u8; 5000] }.write(&mut frame);
            assert_eq!(bus.frame(link, frame), Sent::Yes);
            offset += 5000;
        };
        // (the system takes some of it)
        for _ in 0..3 {
            while bus.flows(link, 0) {
                print(&mut bus);
            }
            desk.round();
        }
        while bus.flows(link, 0) {
            print(&mut bus);
        }
        let flows = |desk: &Desk| desk.of(link).iter().filter(|what| **what == What::Flows).count();
        let before = flows(&desk);
        (0..5).for_each(|_| desk.waits(Duration::from_millis(1)));
        assert_eq!((flows(&desk), bus.flows(link, 0)), (before, false), "nobody reads");
        desk.until("the core is told", &mut [&mut client], |desk, _| flows(desk) > before);
        print(&mut bus);
        desk.until("all of it", &mut [&mut client], |_, clients| clients[0].streams.get(&channel).is_some_and(|all| all.len() as u64 == offset));
        let all = &client.streams[&channel];
        assert!(all.chunks(5000).enumerate().all(|(n, piece)| piece == [(n * 5000) as u8; 5000]));
        assert_eq!(flows(&desk), before + 1, "it is told once");
        // And what is said on its channel comes in its place.
        Frame::Data { channel, offset: 0, bytes: b"ls" }.write(&mut client.to_write);
        client.say(b"a message");
        Frame::Credit { channel, bytes: 5000 }.write(&mut client.to_write);
        desk.until("it is heard", &mut [&mut client], |desk, _| desk.of(link).contains(&What::OnChannel(OnChannel::Took(5000))));
        let said = [What::OnChannel(OnChannel::Typed { by_user: true, offset: 0, bytes: b"ls".into() }), What::Said(b"a message".into()), What::OnChannel(OnChannel::Took(5000))];
        assert!(desk.of(link).ends_with(&said));
    }
}
