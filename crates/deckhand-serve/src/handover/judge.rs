//! Whether a core works: a thread of its own asks it as any program does, over its own socket, again and again. A core that hangs
//! anywhere doesn't answer, and one that never came to listen doesn't either.

use std::{
    io::{self, ErrorKind},
    os::fd::{AsFd, AsRawFd, OwnedFd},
    path::Path,
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_os::{machine, poll, sock};
use deckhand_protocol::{
    hello::{Client, Hello, ProgramHello, write_hello},
    message::{CoreMessage, FromCore, read_core},
    text::Secret,
    version::PROTOCOL,
};
use deckhand_trust::peer_read_token;

/// How long a new version has, for each thing. A test has less time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Limits {
    /// From its lock to its first answer, and from one answer to the next. A core serves after 8 s whatever its holder does, but
    /// this machine can have fifty times as much to do as it can. To wait too long costs half a minute, once; to wait too
    /// briefly turns a good version away.
    pub answers_within: Duration,
    /// So long after its first answer it still answers: then it works. It is what the session holder calls a healthy core, too. One
    /// that falls over the first thing that a window asks for has answered a hello before.
    pub goes_on: Duration,
    /// From one question to the next.
    pub asks_every: Duration,
    /// It says what it is within this time, while the core before it serves on. Nobody waits for that. On a Mac the system looks through a
    /// program at its first start, and this machine can have a lot to do. (At a cold start somebody waits: `SAYS_WITHIN`.)
    pub says_within: Duration,
    /// So long the core before it lets its workers go on, such as with a clone or a push. As in v1.
    pub works_most: Duration,
}

pub const LIMITS: Limits = Limits {
    answers_within: Duration::from_secs(30),
    goes_on: Duration::from_secs(60),
    asks_every: Duration::from_secs(5),
    says_within: Duration::from_secs(30),
    works_most: Duration::from_secs(120),
};

/// It looks at the clock this often, or whenever there is an answer.
const LOOKS_EVERY: Duration = Duration::from_secs(1);
/// More than this between two looks, and none of it counts: then nobody ran here, the core neither.
const LOOK_MOST: Duration = Duration::from_secs(2);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Verdict {
    Works,
    /// It hasn't answered for too long.
    Hangs,
}

/// What follows from the answers and the time. **The time that counts is the time in which this thread ran.** The clock stands
/// still while the machine sleeps (macOS: `CLOCK_UPTIME_RAW`, Linux: `CLOCK_MONOTONIC`), and a process that was stopped, or a
/// virtual machine that was, comes back with one long step, which doesn't count.
struct Judge {
    limits: Limits,
    looked: Moment,
    /// The time that counts. The others are of this one.
    time: Duration,
    asks_at: Duration,
    first: Option<Duration>,
    last: Duration,
}

impl Judge {
    fn new(limits: Limits, now: Moment) -> Self {
        Self { limits, looked: now, time: Duration::ZERO, asks_at: Duration::ZERO, first: None, last: Duration::ZERO }
    }
    /// `None`: nobody knows yet. An answer counts even if it is found only at the look at which it would be too late.
    fn looks(&mut self, now: Moment, has_answered: bool) -> Option<Verdict> {
        self.time += Some(now.since(self.looked)).filter(|step| *step <= LOOK_MOST).unwrap_or_default();
        self.looked = now;
        if has_answered {
            self.last = self.time;
            self.first.get_or_insert(self.time);
        }
        match self.first {
            Some(first) if self.last - first >= self.limits.goes_on => Some(Verdict::Works),
            _ if self.time - self.last > self.limits.answers_within => Some(Verdict::Hangs),
            _ => None,
        }
    }
    /// Whether it is time for the next question. Until the first answer that is at each look: it may not even listen yet.
    fn asks(&mut self) -> bool {
        let is_time = self.time >= self.asks_at;
        if is_time {
            self.asks_at = self.time + if self.first.is_some() { self.limits.asks_every } else { LOOKS_EVERY };
        }
        is_time
    }
}

/// Asks until it knows.
pub fn judge(socket: &Path, limits: Limits) -> Verdict {
    let now = || Moment(machine::awake());
    let mut judge = Judge::new(limits, now());
    let mut question = None;
    let pause = LOOKS_EVERY.min(limits.asks_every);
    loop {
        if question.is_none() && judge.asks() {
            question = Question::new(socket).ok();
        }
        let answer = match &mut question {
            Some(question) => question.wait(pause),
            None => {
                std::thread::sleep(pause);
                Ok(false)
            }
        };
        let has_answered = matches!(answer, Ok(true));
        // (one that hung up without a word is asked anew)
        if answer.is_err() || has_answered {
            question = None;
        }
        if let Some(verdict) = judge.looks(now(), has_answered) {
            return verdict;
        }
    }
}

/// A hello, until there is an answer to it. It is of a program with a token that nobody gave it: so the core has to look at it
/// in its one loop, says no, and has nobody more connected than before.
struct Question {
    socket: OwnedFd,
    answer: Vec<u8>,
}

/// More than any refusal has.
const ANSWER_MOST: usize = 16 << 10;

impl Question {
    fn new(path: &Path) -> io::Result<Self> {
        let socket = sock::connect(path)?;
        // (cores of several data folders can have one runtime folder)
        if peer_read_token(socket.as_raw_fd()).0.pid != rustix::process::getpid().as_raw_nonzero().get() {
            return Err(ErrorKind::NotFound.into());
        }
        let mut token = [0; 32];
        machine::random(&mut token);
        let token = Secret::new(token.iter().map(|byte| format!("{byte:02x}")).collect::<String>());
        let mut hello = write_hello(&Hello { protocol: PROTOCOL, client: Client::Program(ProgramHello { token }), version: None, run: None });
        hello.push(b'\n');
        // (so little always goes at once into a new socket)
        let sent = sock::send(&socket, &hello, &[])?;
        if sent < hello.len() { Err(ErrorKind::WriteZero.into()) } else { Ok(Self { socket, answer: vec![] }) }
    }
    /// Whether it has answered, by then. An error: there never comes one.
    fn wait(&mut self, most: Duration) -> io::Result<bool> {
        poll::wait(&[poll::Want { name: (), fd: self.socket.as_fd(), read: true, write: false }], Some(most))?;
        let mut bytes = [0; 4096];
        match rustix::io::read(&self.socket, &mut bytes) {
            Ok(0) => return Err(ErrorKind::UnexpectedEof.into()),
            Ok(count) => self.answer.extend_from_slice(&bytes[..count]),
            Err(e) if [rustix::io::Errno::WOULDBLOCK, rustix::io::Errno::INTR].contains(&e) => return Ok(false),
            Err(e) => return Err(e.into()),
        }
        let Some(end) = self.answer.iter().position(|byte| *byte == b'\n') else {
            return if self.answer.len() > ANSWER_MOST { Err(ErrorKind::InvalidData.into()) } else { Ok(false) };
        };
        match read_core(&self.answer[..end]) {
            Ok(FromCore::Message(CoreMessage::Refused(_) | CoreMessage::Welcome(_))) => Ok(true),
            _ => Err(ErrorKind::InvalidData.into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use proptest::prelude::*;

    use super::*;

    const SECOND: Duration = Duration::from_secs(1);

    /// Looks at these times after its beginning, and each time whether there was an answer.
    fn judged(looks: impl IntoIterator<Item = (Duration, bool)>) -> Vec<Option<Verdict>> {
        let begin = Moment(5_000_000_000);
        let mut judge = Judge::new(LIMITS, begin);
        looks.into_iter().map(|(at, has_answered)| judge.looks(begin.after(at), has_answered)).collect()
    }
    /// The first verdict that is one, and when.
    fn decides(answers: impl Fn(u64) -> bool) -> (Verdict, u64) {
        let all = judged((1..500).map(|n| (SECOND * n as u32, answers(n))));
        let at = all.iter().position(Option::is_some).expect("it decides at some time");
        (all[at].unwrap(), at as u64 + 1)
    }

    #[test]
    fn a_minute_of_answers_is_enough_and_half_a_minute_without_one_is_too_long() {
        assert_eq!(decides(|n| n % 5 == 0), (Verdict::Works, 65));
        assert_eq!(decides(|_| false), (Verdict::Hangs, 31));
        assert_eq!(decides(|n| n == 30), (Verdict::Hangs, 61), "one that is slow at its beginning has as long again");
        assert_eq!(decides(|n| n == 31), (Verdict::Hangs, 62), "an answer is one also when it is found at the last look");
        assert_eq!(decides(|n| n == 32), (Verdict::Hangs, 31), "and after that nobody looks");
        assert_eq!(decides(|n| n % 30 == 0), (Verdict::Works, 90), "and one that is always slow works");
        assert_eq!(decides(|n| n % 5 == 0 && n < 65), (Verdict::Hangs, 91), "it has to answer after that minute");
    }

    proptest! {
        /// However long nobody ran here, and how often: none of that is the core's silence, and none of it is its minute.
        #[test]
        fn a_machine_that_sleeps_is_no_core_that_hangs(steps in prop::collection::vec((0..=2_u64, any::<bool>(), prop::option::weighted(0.2, 3..100_000_u64)), 1..200)) {
            let (mut with, mut without) = (Duration::ZERO, Duration::ZERO);
            let (mut slept, mut awake) = (vec![], vec![]);
            for (step, has_answered, sleeps) in steps {
                with += sleeps.map_or(SECOND * step as u32, Duration::from_secs);
                without += sleeps.map_or(SECOND * step as u32, |_| Duration::ZERO);
                slept.push((with, has_answered));
                awake.push((without, has_answered));
            }
            prop_assert_eq!(judged(slept), judged(awake));
        }
    }

    /// It was silent for 29 s, and then nobody ran here for an hour. So it still has its last second.
    #[test]
    fn a_stop_is_not_the_last_two_seconds_of_a_timeout() {
        let looks = (1..=29).map(|n| (SECOND * n, false)).chain([(SECOND * 3600, false), (SECOND * 3600 + SECOND / 10, true)]);
        assert!(judged(looks).iter().all(Option::is_none));
    }

    #[test]
    fn it_asks_every_five_seconds_once_it_was_answered() {
        let begin = Moment(0);
        let mut judge = Judge::new(LIMITS, begin);
        let asked: Vec<_> = (0..20_u32)
            .filter(|n| {
                judge.looks(begin.after(SECOND * *n), *n == 3);
                judge.asks()
            })
            .collect();
        assert_eq!(asked, [0, 1, 2, 3, 8, 13, 18]);
    }
}
