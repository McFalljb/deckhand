//! The link by itself, with a test at its other end, in the core's place, and with a clock of the test's own. The real holder is in
//! `tests/lifecycle/core.rs`, and a core that has clients too in `tests/it/hello.rs`.

use std::{
    fs::File,
    io::{Read, Write},
    sync::{Arc, Mutex, mpsc},
    thread,
    time::Instant,
};

use deckhand_core::engine::io::{Peer, ProcessId};
use deckhand_holder_wire::{
    ChildKey, Instance,
    message::Piece,
    record::{After, HolderRecord, Supervision},
};
use deckhand_os::poll;
use deckhand_protocol::id::StoreEpoch;
use proptest::prelude::*;

use super::*;
use deckhand_holder_wire::limits::PING_EVERY;

use crate::{launch::system::WAITS, link::ByteStream};
use std::os::fd::OwnedFd;

const NOBODY: ProcessId = ProcessId { pid: 1, started: 1 };

/// What the next one who looks finds.
type Finds = Result<Option<File>, Not>;

/// A core's end of the link, and what it was told.
struct Desk {
    link: Link,
    clients: Links,
    now: Moment,
    finds: Arc<Mutex<VecDeque<Finds>>>,
    /// How often somebody was sent to look, and whether they were to start one.
    looked: Arc<Mutex<Vec<bool>>>,
    /// So long a round waits for whoever looks.
    waits: Duration,
    heard: Vec<FromHolder>,
}
impl Desk {
    fn new() -> Self {
        let (finds, looked) = (Arc::new(Mutex::new(VecDeque::<Finds>::new())), Arc::new(Mutex::new(vec![])));
        let (all, begun) = (finds.clone(), looked.clone());
        let look: Looks = Arc::new(move |starts, _| {
            begun.lock().unwrap().push(starts);
            let found = all.lock().unwrap().pop_front().unwrap_or_else(|| Err(Not::IsNone("nobody is there now".into())));
            Ok(found?.map(|link| There { link: link.into(), who: NOBODY, child: None }))
        });
        let clients = Links::new().unwrap();
        Self { link: Link::new(look, &clients, Some("/x/deckhand-core-serve".into()), WAITS), clients, now: now(), finds, looked, waits: Duration::from_secs(20), heard: vec![] }
    }
    /// In real time.
    fn first(&self, most: Duration, is_told_to_end: bool) -> First {
        self.link.first(most, || is_told_to_end, |most, want| self.clients.wait(most, want)).unwrap()
    }
    /// Somebody can be found from now on.
    fn holder(&self) -> Played {
        let (here, there) = sock::pair().unwrap();
        self.finds.lock().unwrap().push_back(Ok(Some(here.into())));
        Played { socket: there.into(), bytes: vec![], heard: vec![], is_closed: false }
    }
    /// One round, in which nobody waits longer than for whoever looks.
    fn round(&mut self) {
        self.looks();
        self.hears();
    }
    /// What waits is sent, and then whoever is at the other end is looked at.
    fn looks(&mut self) {
        let mut all = self.link.0.borrow_mut();
        all.go_on(self.now);
        let is_looking = matches!(all.state, State::Looking { .. });
        let ready = all.state.link().map(|link| poll::wait(&[Want { name: (), fd: link.as_fd(), read: true, write: false }], Some(Duration::ZERO)).unwrap());
        (all.looked, all.is_ready) = (self.now, ready.is_some_and(|ready| !ready.is_empty()));
        drop(all);
        if is_looking {
            self.clients.wait(Some(self.waits), None).unwrap();
        }
    }
    fn hears(&mut self) {
        self.link.hear(false);
        while let Some(event) = self.link.next() {
            self.heard.push(event);
        }
        self.link.check();
    }
    fn rounds(&mut self, holder: &mut Played) {
        for _ in 0..8 {
            self.round();
            holder.hear(usize::MAX);
        }
    }
    /// With this one at the other end.
    fn attached(&mut self) -> Played {
        let mut holder = self.holder();
        self.rounds(&mut holder);
        holder.lets_in(b"");
        self.rounds(&mut holder);
        assert!(matches!(self.heard.pop(), Some(FromHolder::Attached(_))), "{:?}", self.link.notes());
        holder
    }
    fn later(&mut self, by: Duration) {
        self.now = self.now.after(by);
    }
    fn next_due(&self) -> Option<Duration> {
        self.link.0.borrow().next_due(self.now).map(|at| at.since(self.now))
    }
    fn notes(&self) -> String {
        self.link.notes().join("\n")
    }
    fn tells(&mut self, key: u64, size: usize) {
        let mut frame = vec![];
        input(key, &vec![7; size], &mut frame);
        self.link.tell_holder(frame);
    }
}
fn input(key: u64, bytes: &[u8], frame: &mut Vec<u8>) {
    ToHolder::Input { key: ChildKey::new(key).unwrap(), piece: Piece { offset: 0, bytes } }.put(frame).unwrap();
}
fn mark(revision: u64) -> Mark {
    Mark { epoch: StoreEpoch(7), revision }
}

/// The holder's end, which does only what a test says.
struct Played {
    socket: File,
    bytes: Vec<u8>,
    heard: Vec<String>,
    is_closed: bool,
}
impl Played {
    /// Reads all that is there, but no more than this.
    fn hear(&mut self, most: usize) {
        let mut into = vec![0; most.min(1 << 20)];
        let mut left = most;
        while left > 0 {
            match self.socket.read(&mut into[..left.min(1 << 20)]) {
                Ok(0) => {
                    self.is_closed = true;
                    break;
                }
                Ok(count) => {
                    left -= count;
                    self.bytes.extend_from_slice(&into[..count]);
                }
                Err(_) => break,
            }
        }
        let mut from = 0;
        while let Some(length) = self.bytes[from..].get(..HEADER_BYTES).map(|header| measure(header).unwrap())
            && let Some(frame) = self.bytes[from..].get(..length)
        {
            self.heard.push(short(&ToHolder::read(&Frame::parse(frame, false).unwrap()).unwrap()));
            from += length;
        }
        self.bytes.drain(..from);
    }
    fn takes(&mut self) -> Vec<String> {
        self.hear(usize::MAX);
        mem::take(&mut self.heard)
    }
    fn says(&mut self, words: &ToCore<'_>) {
        let mut frame = vec![];
        words.put(&mut frame).unwrap();
        self.socket.write_all(&frame).unwrap();
    }
    fn lets_in(&mut self, mark: &[u8]) {
        self.says(&ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark });
        self.says(&ToCore::Holder(HolderRecord { pid: 1, revision: 1, after: After::Nothing, upgrade_failed: None, keeps_sessions: true }));
        self.says(&ToCore::Listed);
    }
}
/// As a test writes it.
fn short(said: &ToHolder<'_>) -> String {
    match said {
        ToHolder::Hello { .. } => "hello".into(),
        ToHolder::Stored { mark } => format!("stored {}", str::from_utf8(mark).unwrap().split_once(' ').unwrap().1),
        ToHolder::Input { key, .. } => format!("said {}", key.get()),
        ToHolder::Supervise(Supervise::Watch { program }) => format!("watch {program}"),
        ToHolder::Ping { .. } => "ping".into(),
        ToHolder::Keep { sessions } => format!("keep {sessions}"),
        ToHolder::Goodbye(how) => format!("goodbye {how:?}"),
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_core_begins_when_the_list_is_whole() {
    let mut desk = Desk::new();
    desk.link.stored(mark(4));
    let mut holder = desk.holder();
    desk.rounds(&mut holder);
    assert_eq!(holder.takes(), ["hello"]);
    holder.says(&ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark: b"0000000000000007 3" });
    desk.rounds(&mut holder);
    // what is said now is for no holder, and what the store has is told once there is one
    desk.tells(1, 5);
    desk.link.stored(mark(5));
    assert!(desk.heard.is_empty() && !desk.link.has_room() && holder.takes().is_empty());
    holder.says(&ToCore::Holder(HolderRecord { pid: 1, revision: 1, after: After::Nothing, upgrade_failed: None, keeps_sessions: true }));
    holder.says(&ToCore::Listed);
    // (what comes behind the list is news, also if it is read at once)
    holder.says(&ToCore::Output { key: ChildKey::new(9).unwrap(), piece: Piece { offset: 0, bytes: b"x" } });
    desk.rounds(&mut holder);
    let [FromHolder::Attached(it), FromHolder::Said(_)] = &desk.heard[..] else { panic!("{:?}", desk.heard) };
    assert_eq!(it.mark, b"0000000000000007 3");
    desk.tells(2, 5);
    desk.link.serves();
    desk.rounds(&mut holder);
    assert_eq!(holder.takes(), ["stored 5", "said 2", "watch /x/deckhand-core-serve"]);
}

#[derive(Debug, Clone)]
enum Act {
    Stores,
    Says(usize),
    Round,
    /// So much of what was sent is read.
    Reads(usize),
    /// The holder goes, and another one is there.
    Lost,
}
fn acts() -> impl Strategy<Value = Vec<Act>> {
    let act = prop_oneof![
        4 => Just(Act::Stores),
        6 => prop_oneof![Just(0), Just(100), Just(60_000)].prop_map(Act::Says),
        4 => Just(Act::Round),
        2 => prop_oneof![Just(1), Just(1000), Just(1 << 20)].prop_map(Act::Reads),
        1 => Just(Act::Lost),
    ];
    prop::collection::vec(act, 1..80)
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
    let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("holder::tests::nothing_passes").env("PROPTEST_CASES", "2000").status().unwrap();
    assert!(done.success(), "{done}");
}
proptest! {
    #![proptest_config(ProptestConfig { cases: by_day(40), ..ProptestConfig::default() })]
    /// Each holder hears a beginning of what was said to it, in that order, and begins with the last mark there was. In the end
    /// it has all.
    #[test]
    fn nothing_passes_the_mark_of_what_it_follows_from(acts in acts()) {
        let mut desk = Desk::new();
        let mut holder = desk.attached();
        holder.takes();
        let (mut wanted, mut heard, mut revision, mut key) = (vec![], vec![], 0, 0);
        for act in acts {
            match act {
                Act::Stores => {
                    revision += 1;
                    desk.link.stored(mark(revision));
                    wanted.push(format!("stored {revision}"));
                }
                Act::Says(size) => {
                    key += 1;
                    desk.tells(key, size);
                    wanted.push(format!("said {key}"));
                }
                Act::Round => desk.round(),
                Act::Reads(most) => {
                    holder.hear(most);
                    heard.append(&mut holder.heard);
                }
                Act::Lost => {
                    prop_assert!(wanted.starts_with(&heard), "{heard:?}, and not {wanted:?}");
                    drop(holder);
                    // (the link has to last for a while, or the next one waits longer)
                    desk.later(PAUSE_MOST);
                    while desk.link.0.borrow_mut().state.link().is_some() {
                        desk.round();
                    }
                    holder = desk.holder();
                    desk.rounds(&mut holder);
                    holder.lets_in(b"");
                    desk.round();
                    desk.round();
                    prop_assert_eq!(holder.heard.remove(0), "hello");
                    (wanted, heard) = ((revision > 0).then(|| format!("stored {revision}")).into_iter().collect(), vec![]);
                }
            }
            prop_assert!(wanted.starts_with(&heard), "{heard:?}, and not {wanted:?}");
        }
        for _ in 0..200 {
            desk.round();
            heard.append(&mut holder.takes());
        }
        prop_assert_eq!(heard, wanted);
    }
}

#[test]
fn whoever_was_told_that_there_is_no_room_hears_of_it_once() {
    let mut desk = Desk::new();
    assert!(!desk.link.has_room(), "nobody is there");
    let mut holder = desk.attached();
    assert!(desk.link.has_room());
    // (more than any socket takes of it)
    let mut key = 0;
    while desk.link.has_room() {
        (0..20).for_each(|_| desk.tells(key + 1, 60_000));
        key += 1;
        desk.round();
        assert!(desk.heard.is_empty() && key < 100);
    }
    desk.tells(1000, 0); // it is taken all the same
    assert!(!desk.link.has_room());
    while desk.heard.is_empty() {
        holder.hear(100_000);
        desk.round();
    }
    assert!(matches!(desk.heard[..], [FromHolder::Room]) && desk.link.has_room());
    // (on macOS a socket holds only a few KB, so what is left takes many rounds)
    let mut rounds = 0;
    while holder.heard.last().is_none_or(|last| last != "said 1000") {
        desk.rounds(&mut holder);
        rounds += 1;
        assert!(rounds < 100, "the last one never comes, after {:?}", holder.heard.last());
    }
    assert_eq!(desk.heard.len(), 1);
}

/// Nothing wakes the core but the question whether the other end is still there, which the wire wants every five seconds, and its
/// answer. Neither is anything that the core is told.
#[test]
fn at_rest_there_is_only_the_ping() {
    let mut desk = Desk::new();
    let mut holder = desk.attached();
    holder.takes();
    let (begin, mut wakes) = (desk.now, 0);
    while desk.now < begin.after(Duration::from_secs(60)) {
        let due = desk.next_due().unwrap();
        assert!(due > Duration::ZERO, "it doesn't sleep");
        desk.later(due);
        desk.round();
        assert_eq!(holder.takes(), ["ping"]);
        holder.says(&ToCore::Pong { ask: 1 });
        desk.round();
        wakes += 2;
    }
    assert_eq!((wakes, desk.heard.len()), (24, 0));
}

#[test]
fn whoever_says_nothing_any_more_is_looked_for_again() {
    let mut desk = Desk::new();
    let _hangs = desk.attached();
    let begin = desk.now;
    while desk.heard.is_empty() {
        desk.later(desk.next_due().unwrap());
        desk.round();
    }
    assert!(matches!(desk.heard[..], [FromHolder::Gone]));
    assert_eq!(desk.now.since(begin), SILENCE_MAX);
    // and it can be the same one, once it answers
    desk.heard.clear();
    desk.later(PAUSE_MOST);
    desk.attached();
}

/// The socket was empty, and then a client's turn took long. What came meanwhile is heard in the next round, and it is no matter
/// how late it is by then.
#[test]
fn somebody_elses_long_turn_makes_nobody_silent() {
    let mut desk = Desk::new();
    let mut holder = desk.attached();
    let begin = desk.now;
    while desk.now < begin.after(SILENCE_MAX - Duration::from_secs(2)) {
        desk.later(PING_EVERY.min(Duration::from_secs(4)));
        desk.round();
    }
    desk.looks();
    holder.says(&ToCore::Pong { ask: 1 });
    desk.later(Duration::from_secs(9));
    desk.hears();
    desk.round();
    assert!(desk.heard.is_empty(), "{}", desk.notes());
    desk.tells(1, 5);
    desk.round();
    assert_eq!(holder.takes().last().unwrap(), "said 1");
}

/// Nobody spoke 1 ms before its time was over. It answers while a client is heard, and that takes 2 ms.
#[test]
fn whoever_answers_while_a_client_has_their_turn_isnt_silent() {
    let mut desk = Desk::new();
    let mut holder = desk.attached();
    let begin = desk.now;
    CLOCK.set(begin.after(SILENCE_MAX - Duration::from_millis(1)));
    desk.link.0.borrow_mut().clock = || CLOCK.get();
    let (client, there) = sock::pair().unwrap();
    assert!(desk.clients.door().open(ByteStream::socket(there).unwrap(), Peer::Browser { device: "dev_a1".parse().unwrap() }));
    let clients = desk.clients.clone();
    let mut has_their_turn = || {
        if clients.next().is_some() {
            holder.says(&ToCore::Pong { ask: 1 });
            CLOCK.set(begin.after(SILENCE_MAX + Duration::from_millis(1)));
        }
    };
    let sleeps = |most, want: Option<Want<'_, ()>>| {
        let ready = clients.wait(most, want);
        has_their_turn();
        ready
    };
    desk.link.wait(Some(Duration::ZERO), sleeps).unwrap();
    clients.hear(false);
    has_their_turn();
    assert!(CLOCK.get() > begin.after(SILENCE_MAX), "the client was heard");
    desk.hears();
    assert!(desk.heard.is_empty(), "{}", desk.notes());
    drop(client);
}

/// It has gone, or has closed only the half that it reads from. All that it said is heard, and what is said to it is lost: so the
/// core hears that the link is gone. (macOS takes what is sent to such a half, and says nothing. There its silence tells.)
#[test]
fn whoever_takes_nothing_any_more_is_heard_out_and_gone() {
    let ways = [(1, true), (3 * FRAMES_AT_ONCE, true), (1, false), (3 * FRAMES_AT_ONCE, false)];
    for (frames, is_all) in ways.into_iter().filter(|(_, is_all)| *is_all || cfg!(target_os = "linux")) {
        let mut desk = Desk::new();
        let mut holder = desk.attached();
        for n in 0..frames {
            holder.says(&ToCore::Output { key: ChildKey::new(9).unwrap(), piece: Piece { offset: n as u64, bytes: b"x" } });
        }
        rustix::net::shutdown(&holder.socket, rustix::net::Shutdown::Read).unwrap();
        let holder = (!is_all).then_some(holder);
        desk.tells(1, 5);
        desk.link.stored(mark(2));
        desk.round();
        let (gone, said) = desk.heard.split_last().unwrap();
        assert!(matches!(gone, FromHolder::Gone) && said.len() == frames && said.iter().all(|it| matches!(it, FromHolder::Said(_))), "{frames}: {}", desk.heard.len());
        assert!(!desk.link.has_room() && desk.notes().contains(if is_all { "no link to the session holder" } else { "it takes nothing any more" }));
        drop(holder);
        // and it goes as if the other end had closed it
        desk.heard.clear();
        let mut holder = desk.holder();
        desk.rounds(&mut holder);
        assert_eq!(holder.takes(), ["hello"]);
        holder.lets_in(b"");
        desk.rounds(&mut holder);
        assert_eq!(holder.takes(), ["stored 2"]);
    }
}

// ---- by when a core serves

/// What becomes of a look for a holder.
#[derive(Clone, Copy, Debug)]
enum Holds {
    SaysNothing,
    ReadsNothing,
    WelcomesAndListsNothing,
    /// The welcome and the list, so many tenths of a second after the hello.
    Welcomes(u64),
    HangsUp(u64),
    NeverListens,
    /// It was started, and is gone again.
    Ends,
    TakesALinkAndEnds,
    IsntThere,
}
use Holds::*;
const ALL: [Holds; 14] =
    [SaysNothing, ReadsNothing, WelcomesAndListsNothing, Welcomes(0), Welcomes(30), Welcomes(60), Welcomes(80), HangsUp(1), HangsUp(50), HangsUp(79), NeverListens, Ends, TakesALinkAndEnds, IsntThere];
/// How long a look takes, in tenths of a second.
const LOOKS: [u64; 6] = [0, 1, 29, 50, 79, 80];
const NEVER: u64 = 1 << 20;
fn tenths(count: u64) -> Duration {
    Duration::from_millis(100 * count)
}
thread_local! {
    static CLOCK: std::cell::Cell<Moment> = const { std::cell::Cell::new(Moment(0)) };
}
/// What happens next in the made-up world of [`begins`].
enum Next {
    LookEnds(Holds),
    Says(Holds, Played),
}

/// A core begins, and its clock goes only while it sleeps, to whatever comes next. `order`: how long each look takes, and what comes
/// of it. `woken`: each sleep is ended after so long, for nothing. How it began, after how long, and with how many looks. `None`: it
/// looks more often than that.
fn begins(order: &[(u64, Holds)], woken: Option<Duration>) -> Option<(First, Duration, usize)> {
    let begin = Moment(1 << 40);
    CLOCK.set(begin);
    let desk = Desk::new();
    let (answers, waits) = mpsc::channel();
    let waits = Mutex::new(waits);
    desk.link.0.borrow_mut().clock = || CLOCK.get();
    desk.link.0.borrow_mut().looks = Arc::new(move |_, _| waits.lock().unwrap().recv().unwrap_or_else(|_| Err(Not::IsAway("the test is over".into()))));

    let (mut looks, mut sleeps, mut next, mut there) = (0, 0, None, None);
    let first = desk.link.first(
        FIRST,
        || false,
        |most, want| {
            let now = CLOCK.get();
            sleeps += 1;
            assert!(sleeps < 100, "it goes round and round, {:?} after its beginning, with {order:?}", now.since(begin));
            if want.is_none() && !matches!(next, Some((_, Next::LookEnds(_)))) {
                looks += 1;
                // (one that nobody has thought of never ends)
                let (takes, holds) = order.get(looks - 1).copied().unwrap_or((NEVER, NeverListens));
                next = Some((now.after(tenths(if let NeverListens = holds { NEVER } else { takes })), Next::LookEnds(holds)));
            }
            let until = now.after(most.into_iter().chain(woken).min().expect("it never sleeps for good"));
            let what = next.take_if(|(at, _)| *at <= until);
            CLOCK.set(what.as_ref().map_or(until, |(at, _)| *at));
            match what {
                Some((at, Next::LookEnds(holds))) => {
                    let found = match holds {
                        Ends => Err(Not::IsAway("it is gone again".into())),
                        IsntThere => Err(Not::IsNone("there is no such program".into())),
                        _ => {
                            let (here, socket) = sock::pair().unwrap();
                            let (mut here, socket) = (File::from(here), socket.into());
                            while let (ReadsNothing, Ok(_)) = (holds, here.write(&[0; 512])) {}
                            let later = match holds {
                                Welcomes(later) | HangsUp(later) => later,
                                WelcomesAndListsNothing | TakesALinkAndEnds => 0,
                                _ => NEVER,
                            };
                            next = Some((at.after(tenths(later)), Next::Says(holds, Played { socket, bytes: vec![], heard: vec![], is_closed: false })));
                            Ok(Some(There { link: here.into(), who: NOBODY, child: None }))
                        }
                    };
                    answers.send(found).unwrap();
                    desk.clients.wait(Some(Duration::from_secs(20)), None)?; // (whoever looks is a thread, and wakes the loop at its end)
                }
                Some((_, Next::Says(holds, mut holder))) => {
                    match holds {
                        Welcomes(_) => holder.lets_in(b"0000000000000007 3"),
                        WelcomesAndListsNothing => holder.says(&ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark: b"" }),
                        _ => {}
                    }
                    there = matches!(holds, Welcomes(_) | WelcomesAndListsNothing).then_some(holder);
                }
                None => {}
            }
            Ok(want.and_then(|want| poll::wait(&[want], Some(Duration::ZERO)).unwrap().pop()))
        },
    );
    drop(there);
    (looks <= order.len()).then(|| (first.unwrap(), CLOCK.get().since(begin), looks))
}

/// Nine kinds of holders, in every order in which a core meets them, each found at once or late: it serves after eight seconds at
/// the latest, and not a moment later. Whatever it could know by then, it knows.
#[test]
fn no_core_serves_later_than_it_may() {
    let (mut count, mut seen) = (0, vec![]);
    for woken in [None, Some(tenths(7))] {
        let mut orders = vec![vec![]];
        while let Some(order) = orders.pop() {
            let Some((first, took, looks)) = begins(&order, woken) else {
                orders.extend(LOOKS.iter().flat_map(|takes| ALL.map(|holds| [&order[..], &[(*takes, holds)]].concat())));
                continue;
            };
            // (whoever hangs up for the first time is looked for again at once)
            let before: u64 = order[..looks - 1].iter().map(|(takes, holds)| takes + if let HangsUp(later) = holds { *later } else { 0 }).sum();
            let (takes, holds) = order[looks - 1];
            let wanted = match holds {
                Welcomes(later) if before + takes < 80 && before + takes + later <= 80 => Marked::Last(mark(3)),
                IsntThere if before + takes <= 80 => Marked::Nothing,
                _ => Marked::Unknown,
            };
            assert!(took <= FIRST && first == First::Goes(wanted), "{first:?} after {took:?} with {order:?}, woken {woken:?}");
            count += 1;
            seen.push((looks, first, took == FIRST));
        }
    }
    let has = |looks, marked, is_late| seen.contains(&(looks, First::Goes(marked), is_late));
    assert!(count > 1000 && seen.iter().all(|it| it.0 <= 2), "{count} orders");
    assert!([1, 2].into_iter().all(|looks| has(looks, Marked::Last(mark(3)), false) && has(looks, Marked::Unknown, true) && has(looks, Marked::Nothing, false)));
}

/// The system doesn't answer whoever looks: a folder on a dead network, say. The core begins without a holder, nobody else is
/// sent, and the log names it once. Whoever is found in the end is the holder all the same.
#[test]
fn a_look_that_hangs_hinders_nobody() {
    let (found, waits) = mpsc::channel::<OwnedFd>();
    let (waits, looks) = (Mutex::new(waits), Arc::new(Mutex::new(0)));
    let count = looks.clone();
    let hangs: Looks = Arc::new(move |_, _| {
        *count.lock().unwrap() += 1;
        let link = waits.lock().unwrap().recv().map_err(|_| Not::IsAway("the test is over".into()))?;
        Ok(Some(There { link, who: NOBODY, child: None }))
    });
    let mut desk = Desk { waits: Duration::ZERO, ..Desk::new() };
    desk.link.0.borrow_mut().looks = hangs;
    let begin = Instant::now();
    assert_eq!(desk.first(Duration::from_millis(200), false), First::Goes(Marked::Unknown));
    assert!(begin.elapsed() < Duration::from_secs(5), "{:?}", begin.elapsed());
    desk.now = now();
    assert!(desk.next_due().unwrap() <= LOOK_MOST);
    let mut notes = vec![];
    for _ in 0..100 {
        desk.later(Duration::from_secs(1));
        desk.round();
        notes.extend(desk.link.notes());
    }
    assert_eq!((*looks.lock().unwrap(), notes.len(), desk.next_due()), (1, 1, None), "{notes:?}");
    assert!(notes[0].contains("isn't back after 8 s"));
    let (here, there) = sock::pair().unwrap();
    found.send(here).unwrap();
    let mut holder = Played { socket: there.into(), bytes: vec![], heard: vec![], is_closed: false };
    desk.waits = Duration::from_secs(20);
    desk.rounds(&mut holder);
    holder.lets_in(b"");
    desk.rounds(&mut holder);
    assert!(matches!(desk.heard[..], [FromHolder::Attached(_)]));
}

/// The first one that hangs up is only missed for a moment. Whoever doesn't last is asked less and less often, and one that lasted
/// is asked at once again. Every one of them may be started, since nobody was there.
#[test]
fn the_pauses_grow_until_a_link_lasts() {
    let mut desk = Desk::new();
    let mut pauses = vec![];
    for _ in 0..8 {
        drop(desk.attached());
        desk.round();
        assert!(matches!(desk.heard.pop(), Some(FromHolder::Gone)));
        let pause = desk.next_due().unwrap();
        pauses.push(pause.as_secs());
        desk.later(pause);
    }
    assert_eq!(pauses, [0, 1, 2, 4, 8, 16, 30, 30]);
    let lasts = desk.attached();
    desk.later(PAUSE_MOST);
    drop(lasts);
    desk.round();
    assert_eq!(desk.next_due(), Some(Duration::ZERO));
    assert!(desk.looked.lock().unwrap().iter().all(|starts| *starts));
}

/// Nobody can be started, or one is there that can't be used: the core goes on without one, and doesn't ask all the time.
#[test]
fn nobody_who_answers_isnt_nobody() {
    let mut desk = Desk::new();
    assert_eq!(desk.first(FIRST, false), First::Goes(Marked::Nothing));
    assert!(desk.notes().contains("nobody is there now") && desk.next_due().unwrap() > Duration::from_millis(500));
    let hangs = Desk::new();
    hangs.finds.lock().unwrap().push_back(Err(Not::IsAway("it hangs".into())));
    assert_eq!(hangs.first(FIRST, false), First::Goes(Marked::Unknown));
    desk.later(PAUSE_MOST);
    // this one takes the link, and says nothing
    let mut hangs = desk.holder();
    desk.rounds(&mut hangs);
    assert_eq!((hangs.takes(), desk.next_due()), (vec!["hello".to_string()], Some(deckhand_holder_wire::limits::WELCOME_WAIT)));
    desk.later(deckhand_holder_wire::limits::WELCOME_WAIT);
    desk.round();
    desk.round();
    hangs.hear(1);
    assert!(hangs.is_closed && desk.notes().contains("doesn't answer") && desk.heard.is_empty());
    // this one speaks no language of ours, and this one refuses us
    for (says, why) in [(ToCore::Listed, "a message out of its turn"), (ToCore::Refused { key: None, code: Code::Busy, wire: 1, text: "busy right now" }, "busy right now")] {
        desk.later(PAUSE_MOST);
        let mut other = desk.holder();
        desk.rounds(&mut other);
        other.says(&says);
        desk.rounds(&mut other);
        assert!(other.is_closed && desk.notes().contains(why) && desk.heard.is_empty());
        assert!(desk.next_due().unwrap() >= WAITS.link);
    }
}

#[test]
fn a_core_that_isnt_the_one_who_is_awaited_goes() {
    let desk = Desk::new();
    let mut holder = desk.holder();
    holder.says(&ToCore::Refused { key: None, code: Code::Reserved, wire: 1, text: "the holder waits for the Deckhand that is updating" });
    assert_eq!(desk.first(FIRST, false), First::Reserved);
    assert!(desk.link.is_reserved() && desk.link.has_left());
}

#[test]
fn what_the_holder_was_told_of_the_store_is_known_before_the_core_begins() {
    for (said, wanted) in [(&b""[..], Marked::Nothing), (b"0000000000000007 3", Marked::Last(mark(3))), (b"what?", Marked::Unknown)] {
        let desk = Desk::new();
        let mut holder = desk.holder();
        holder.lets_in(said);
        assert_eq!(desk.first(FIRST, false), First::Goes(wanted));
    }
    let desk = Desk::new();
    let _hangs = desk.holder();
    desk.clients.waker().wake();
    assert_eq!(desk.first(FIRST, true), First::ToldToEnd);
}

/// Whatever there is of a link when the core leaves: the holder hears of it, after all that was said before, and whether programs go
/// on now. Nobody is started for that.
#[test]
fn a_goodbye_is_heard() {
    let leaves = |desk: &mut Desk, holder: &mut Played| {
        desk.rounds(holder);
        assert!(!desk.link.has_left());
        holder.says(&ToCore::Output { key: ChildKey::new(9).unwrap(), piece: Piece { offset: 0, bytes: b"x" } });
        holder.says(&ToCore::Bye { secret: None });
        desk.round();
        assert!(desk.link.has_left() && !desk.link.is_reserved() && desk.heard.is_empty());
        holder.takes()
    };
    // while there is one
    let mut desk = Desk::new();
    let mut holder = desk.attached();
    holder.takes();
    desk.tells(1, 5);
    desk.link.stored(mark(2));
    desk.link.leave(Some(Leave::EndAll), Some(true));
    assert_eq!(leaves(&mut desk, &mut holder), ["said 1", "stored 2", "keep true", "goodbye EndAll"]);
    // before its list was whole
    let mut desk = Desk::new();
    let mut holder = desk.holder();
    desk.rounds(&mut holder);
    desk.link.leave(Some(Leave::Stay), None);
    holder.lets_in(b"");
    assert_eq!(leaves(&mut desk, &mut holder), ["hello", "goodbye Stay"]);
    // when it was lost just before, and the next look would be much later
    let mut desk = Desk::new();
    desk.link.0.borrow_mut().pause = PAUSE_MOST;
    drop(desk.attached());
    desk.round();
    desk.heard.clear();
    desk.link.leave(Some(Leave::Stay), Some(false));
    let mut holder = desk.holder();
    desk.rounds(&mut holder);
    holder.lets_in(b"");
    assert_eq!(leaves(&mut desk, &mut holder), ["hello", "keep false", "goodbye Stay"]);
    assert_eq!(*desk.looked.lock().unwrap(), [true, false]);
    // when it goes with the goodbye on its way, and nobody is there any more
    let mut desk = Desk::new();
    let holder = desk.attached();
    desk.link.leave(Some(Leave::Stay), None);
    desk.finds.lock().unwrap().push_back(Ok(None));
    drop(holder);
    (0..4).for_each(|_| desk.round());
    assert!(desk.link.has_left());
}

/// It becomes another version: nobody says goodbye. Before there is no way back the holder has to have answered, on this very link, what it was
/// asked behind all else. And then it is to watch over the next one: what it had said of this one doesn't count for that. At the very end the
/// link goes on in any case: a holder that hears nothing more takes that for a crash, and may end what runs.
#[test]
fn a_link_is_handed_on_when_all_is_read() {
    let mut desk = Desk::new();
    let mut holder = desk.attached();
    desk.link.serves();
    let watches = |desk: &mut Desk, holder: &mut Played| {
        holder.says(&ToCore::Supervision(Supervision { attached: true, failures: 0, gave_up: false, previous: false }));
        desk.rounds(holder);
    };
    // (an answer to what it was asked before doesn't count, and nor does one from before the core thought better of it)
    let answers = |desk: &mut Desk, holder: &mut Played, ask| {
        holder.says(&ToCore::Pong { ask });
        desk.rounds(holder);
        desk.link.handed_on()
    };
    assert!(desk.link.handed_on().is_err() && answers(&mut desk, &mut holder, 1).is_err(), "it doesn't watch over it yet");
    watches(&mut desk, &mut holder);
    assert_eq!(desk.link.handed_on(), Ok(Some(1)));
    desk.link.forgets();
    assert!(desk.link.handed_on().is_err() && answers(&mut desk, &mut holder, 1).is_err());
    assert_eq!((answers(&mut desk, &mut holder, 2), holder.takes()), (Ok(Some(1)), ["hello", "watch /x/deckhand-core-serve", "ping", "ping"].map(String::from).to_vec()));
    desk.tells(1, 5);
    desk.link.becomes("/x/next".into());
    desk.link.leave(None, Some(true));
    desk.rounds(&mut holder);
    assert_eq!(holder.takes(), ["said 1", "keep true", "watch /x/next"]);
    assert!(!desk.link.has_left() && desk.link.handed_on().is_err() && desk.link.link().is_some());
    watches(&mut desk, &mut holder);
    assert!(desk.link.has_left() && desk.link.handed_on().unwrap().is_some() && desk.link.link().is_some());
    // Another holder has said nothing of it. Without any there is nothing to hand on
    let mut desk = Desk::new();
    let mut holder = desk.attached();
    desk.link.serves();
    watches(&mut desk, &mut holder);
    drop(holder);
    (0..4).for_each(|_| desk.round());
    assert!(matches!(desk.link.handed_on(), Ok(None) | Err(_)) && desk.link.link().is_none());
    let mut holder = desk.holder();
    desk.link.0.borrow_mut().pause = Duration::ZERO;
    desk.now = desk.now.after(PAUSE_MOST);
    desk.rounds(&mut holder);
    holder.lets_in(b"");
    desk.rounds(&mut holder);
    assert!(matches!(desk.link.0.borrow().state, State::Attached(_)) && desk.link.handed_on().is_err());
}

/// A round takes in no more than its share, however much there is. If something was due, that is all that was there when it began,
/// and else a few frames: also of those that say nothing to the core.
#[test]
fn a_round_has_an_end() {
    let mut desk = Desk::new();
    let mut holder = desk.attached();
    let mut pair = vec![];
    ToCore::Pong { ask: 0 }.put(&mut pair).unwrap();
    ToCore::Output { key: ChildKey::new(9).unwrap(), piece: Piece { offset: 0, bytes: b"x" } }.put(&mut pair).unwrap();
    // (far more than a socket holds, and it has an end itself)
    let (length, flood) = (pair.len(), pair.repeat((16 << 20) / pair.len()));
    let floods = thread::spawn(move || {
        rustix::io::ioctl_fionbio(&holder.socket, false).unwrap();
        let _ = holder.socket.write_all(&flood);
    });
    for (all, most) in [(false, FRAMES_AT_ONCE / 2), (true, 2 * AT_ONCE / length)] {
        let begin = Instant::now();
        let mut full = 0;
        while full < 10 {
            assert!(begin.elapsed() < Duration::from_secs(20), "it is never full");
            desk.link.0.borrow_mut().is_ready = true;
            desk.link.hear(all);
            let count = std::iter::from_fn(|| desk.link.next()).count();
            assert!(count <= most, "{count} in a round, and not {most}");
            // (what a socket holds is up to the system: but more than a round's few frames)
            full += usize::from(if all { count > 2 * FRAMES_AT_ONCE } else { count == most });
        }
    }
    drop(desk); // (and with it the link, or the flood would wait for ever)
    floods.join().unwrap();
}

#[test]
fn regression_holder_link_control_drives_recover_replace_and_restart_reconnect() {
    use deckhand_core::engine::io::{Holder, HolderControl, ProcessId};

    // 1. HolderRestart: ToCore::Bye while core is running resets pause to 0 and immediately reconnects without advancing the clock.
    let mut desk = Desk::new();
    assert!(desk.link.has_control());
    let mut holder = desk.attached();
    let mut restarted = desk.holder();
    holder.says(&ToCore::Bye { secret: None });
    desk.rounds(&mut holder);
    assert!(desk.heard.iter().any(|ev| matches!(ev, FromHolder::Gone)), "expected Gone after Bye: {:?}", desk.heard);
    desk.heard.clear();
    restarted.lets_in(b"");
    desk.rounds(&mut restarted);
    assert!(desk.heard.iter().any(|ev| matches!(ev, FromHolder::Attached(_))), "ToCore::Bye on HolderRestart must reconnect immediately without backoff: {:?}", desk.heard);

    // 2. Recover(stop: false) triggers immediate retry even while backed off, emits RecoverFailed on failure, and attaches when healthy.
    let mut desk = Desk::new();
    let holder = desk.attached();
    drop(holder);
    desk.round();
    assert!(matches!(desk.heard.pop(), Some(FromHolder::Gone)));
    // Fail once so backoff is active.
    desk.finds.lock().unwrap().push_back(Err(Not::IsAway("temporarily unreachable".into())));
    desk.round();
    assert!(desk.next_due().unwrap() > Duration::ZERO);

    // Ask Link to recover while backed off -> fails -> must emit RecoverFailed so retries are never stranded at Busy!
    desk.finds.lock().unwrap().push_back(Err(Not::IsAway("still down".into())));
    assert!(desk.link.control_holder(HolderControl::Recover { pid: 1, stop: false }));
    desk.round();
    assert!(desk.heard.iter().any(|ev| matches!(ev, FromHolder::RecoverFailed)), "failed recovery must emit FromHolder::RecoverFailed: {:?}", desk.heard);
    desk.heard.clear();

    // Retry recover when holder is back -> attaches!
    let mut back = desk.holder();
    assert!(desk.link.control_holder(HolderControl::Recover { pid: 1, stop: false }));
    desk.rounds(&mut back);
    back.lets_in(b"");
    desk.rounds(&mut back);
    assert!(desk.heard.iter().any(|ev| matches!(ev, FromHolder::Attached(_))), "recovery should attach: {:?}", desk.heard);

    // 3. Foreign holder emits FromHolder::FromAnotherBuild; Replace(stop: false) enters WithoutHolder and stops polling.
    let mut desk = Desk::new();
    let foreign = ProcessId { pid: 4242, started: 99 };
    desk.finds.lock().unwrap().push_back(Err(Not::Foreign { who: foreign, sessions: 3, why: "different build".into() }));
    desk.round();
    assert!(matches!(desk.heard.pop(), Some(FromHolder::FromAnotherBuild { pid: 4242, sessions: 3 })), "foreign holder must emit FromHolder::FromAnotherBuild");
    assert!(desk.next_due().is_none(), "foreign holder awaits user decision without polling");
    assert!(desk.link.control_holder(HolderControl::Replace { pid: 4242, stop: false }));
    assert!(desk.next_due().is_none(), "continue without holder stops polling");
    assert!(matches!(desk.link.0.borrow().state, State::WithoutHolder));
}

#[test]
fn regression_incompatible_wire_enters_foreign_and_emits_from_another_build() {
    use deckhand_holder_wire::Versions;

    // 1. Holder too new: ToCore::Refused { code: Code::Wire, .. } enters State::Foreign and emits FromAnotherBuild.
    let mut desk = Desk::new();
    let mut newer = desk.holder();
    desk.rounds(&mut newer);
    newer.says(&ToCore::Refused { key: None, code: Code::Wire, wire: 9, text: "too new" });
    desk.rounds(&mut newer);
    assert!(newer.is_closed, "incompatible holder link must close");
    assert!(matches!(desk.link.0.borrow().state, State::Foreign { .. }), "Code::Wire must enter State::Foreign");
    assert!(desk.heard.iter().any(|ev| matches!(ev, FromHolder::FromAnotherBuild { pid: 1, sessions: 0 })), "Code::Wire must emit FromHolder::FromAnotherBuild: {:?}", desk.heard);
    assert!(desk.next_due().is_none(), "State::Foreign must stop polling");

    // 2. Holder too old: AttachError::TooOld enters State::Foreign and emits FromAnotherBuild.
    let mut desk = Desk::new();
    let mut older = desk.holder();
    desk.round();
    desk.round();
    if let State::Greeting { it, .. } = &mut desk.link.0.borrow_mut().state {
        *it = Attaching::new(Versions { oldest: 2, newest: 2 }, desk.now);
    } else {
        panic!("expected State::Greeting");
    }
    older.says(&ToCore::Welcome { wire: 1, instance: Instance([1; 16]), mark: b"" });
    desk.rounds(&mut older);
    assert!(older.is_closed, "too-old holder link must close");
    assert!(matches!(desk.link.0.borrow().state, State::Foreign { .. }), "TooOld must enter State::Foreign");
    assert!(desk.heard.iter().any(|ev| matches!(ev, FromHolder::FromAnotherBuild { pid: 1, sessions: 0 })), "TooOld must emit FromHolder::FromAnotherBuild: {:?}", desk.heard);
    assert!(desk.next_due().is_none(), "State::Foreign must stop polling");
}
