//! What waits to be sent on one link. A slow reader costs a bounded amount of memory: changes of the views give way to one
//! whole view, made when the reader comes to it, and a link whose other messages don't fit either is dropped.

use std::{collections::VecDeque, sync::Arc};

use deckhand_protocol::frame::Channel;

use super::io::Sent;
use crate::limits::{OUTBOX_BYTES_MAX, OUTBOX_FRAMES_BYTES_MAX, OUTBOX_VIEW_BYTES_MAX};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sending {
    Message(Vec<u8>),
    Stream(Channel, Arc<[u8]>),
    /// Of a terminal, as it is on the wire.
    Frame(Vec<u8>),
}
impl Sending {
    fn bytes(&self) -> usize {
        match self {
            Self::Message(bytes) | Self::Frame(bytes) => bytes.len(),
            Self::Stream(_, bytes) => bytes.len(),
        }
    }
}

enum Waits {
    Other(Sending),
    /// `beside`: what is too large to be in it. `is_fixed`: a call came after it, so no whole view takes its place.
    View {
        message: Vec<u8>,
        beside: Option<Sending>,
        is_fixed: bool,
    },
    /// The next view goes here.
    Place,
    /// A call, or the last word: it comes behind all that was there before it, also behind the end of a stream.
    Behind(Vec<u8>),
}

/// What the writer of a link does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Send(Sending),
    /// Tell the core that there is `Event::Room`, and go on when the outbox changed.
    AskForView,
    Nothing,
}

pub struct Outbox {
    waits: VecDeque<Waits>,
    /// Of the views that one whole view can take the place of, and of all else.
    bytes: (usize, usize),
    /// How many there may be of each.
    most: (usize, usize),
    /// Of the frames, which are in neither.
    frames: usize,
    /// They were too many, and nobody has heard yet that they aren't any more.
    stopped: bool,
    asked: bool,
    ended: bool,
}
impl Default for Outbox {
    fn default() -> Self {
        Self::of(OUTBOX_VIEW_BYTES_MAX, OUTBOX_BYTES_MAX)
    }
}

impl Outbox {
    /// With limits of its own, for a test that fills it with little.
    pub fn of(views: usize, others: usize) -> Self {
        Self { waits: VecDeque::new(), bytes: (0, 0), most: (views, others), frames: 0, stopped: false, asked: false, ended: false }
    }
    pub fn send(&mut self, what: Sending) -> Sent {
        // (one more than fills it still goes, or a large picture or view would never fit)
        if self.ended || self.bytes.1 >= self.most.1 {
            return Sent::No;
        }
        self.bytes.1 += what.bytes();
        self.waits.push_back(Waits::Other(what));
        Sent::Yes
    }
    /// The same for what the core asks of a client: that is about what the views before it show, and nothing of the views
    /// after it. So they stay as they are, and count like all else. They are still views.
    pub fn call(&mut self, message: Vec<u8>) -> Sent {
        assert!(!self.waits.iter().any(|waits| matches!(waits, Waits::Place)), "the view comes first that it is about");
        for waits in &mut self.waits {
            if let Waits::View { is_fixed, .. } = waits {
                *is_fixed = true;
            }
        }
        self.bytes = (0, self.bytes.0 + self.bytes.1);
        if self.ended || self.bytes.1 >= OUTBOX_BYTES_MAX {
            return Sent::No;
        }
        self.bytes.1 += message.len();
        self.waits.push_back(Waits::Behind(message));
        Sent::Yes
    }
    pub fn view(&mut self, message: Vec<u8>, beside: Option<Sending>) -> Sent {
        if self.ended {
            return Sent::No;
        }
        let bytes = view_bytes(&message, &beside);
        if let Some(place) = self.waits.iter().position(|waits| matches!(waits, Waits::Place)) {
            self.asked = false;
            self.bytes.0 = bytes;
            self.waits[place] = Waits::View { message, beside, is_fixed: false };
            return Sent::Yes;
        }
        if self.bytes.0 > 0 && self.bytes.0 + bytes > self.most.0 {
            let gives_way = |waits: &Waits| matches!(waits, Waits::View { is_fixed: false, .. });
            let first = self.waits.iter().position(gives_way).expect("their bytes are counted");
            self.waits[first] = Waits::Place;
            self.waits.retain(|waits| !gives_way(waits));
            self.bytes.0 = 0;
            return Sent::No;
        }
        self.bytes.0 += bytes;
        self.waits.push_back(Waits::View { message, beside, is_fixed: false });
        Sent::Yes
    }
    /// It costs nobody their link: whoever sends one asks `flows` first. So there are never more than `OUTBOX_FRAMES_BYTES_MAX`
    /// and one frame.
    pub fn frame(&mut self, frame: Vec<u8>) -> Sent {
        if self.ended {
            return Sent::No;
        }
        assert!(self.flows(0), "whoever has a frame asks first");
        self.frames += frame.len();
        self.stopped |= !self.flows(0);
        self.waits.push_back(Waits::Other(Sending::Frame(frame)));
        Sent::Yes
    }
    /// Whether one more may come, behind so many bytes that are about to.
    pub fn flows(&self, beside: usize) -> bool {
        self.frames + beside < OUTBOX_FRAMES_BYTES_MAX
    }
    /// Whether they may again, and may not have since this was last yes: that has to be told to the core.
    pub fn flows_again(&mut self) -> bool {
        self.flows(0) && std::mem::take(&mut self.stopped)
    }
    pub fn is_empty(&self) -> bool {
        self.waits.is_empty()
    }
    /// No view comes any more, so nothing waits for one.
    pub fn no_views(&mut self) {
        self.waits.retain(|waits| !matches!(waits, Waits::Place));
        self.asked = false;
    }
    /// The link ends once this is sent. Only the first counts: whatever comes after it isn't sent.
    pub fn ends(&mut self, last: Vec<u8>) {
        if !self.ended {
            self.no_views();
            self.bytes.1 += last.len();
            self.waits.push_back(Waits::Behind(last));
            self.ended = true;
        }
    }
    /// What may go between two pieces of a stream (`deckhand_protocol::stream`), so that nobody waits for all of it: the next
    /// message, unless it is about what the stream may bring, or the last, and a terminal's frame. The first is a view, and what
    /// the core asks of the client.
    pub fn take_between(&mut self) -> Option<Sending> {
        let Some(Waits::Other(what)) = self.waits.pop_front_if(|next| matches!(next, Waits::Other(Sending::Message(_) | Sending::Frame(_)))) else { return None };
        self.went(&what);
        Some(what)
    }
    fn went(&mut self, what: &Sending) {
        *(if matches!(what, Sending::Frame(_)) { &mut self.frames } else { &mut self.bytes.1 }) -= what.bytes();
    }
    /// What it gives out is on its way: nothing takes its place any more.
    pub fn take(&mut self) -> Next {
        if let Some(Waits::Place) = self.waits.front() {
            return if std::mem::replace(&mut self.asked, true) { Next::Nothing } else { Next::AskForView };
        }
        match self.waits.pop_front() {
            None => Next::Nothing,
            Some(Waits::Other(what)) => {
                self.went(&what);
                Next::Send(what)
            }
            Some(Waits::View { message, beside, is_fixed }) => {
                let bytes = view_bytes(&message, &beside);
                *(if is_fixed { &mut self.bytes.1 } else { &mut self.bytes.0 }) -= bytes;
                if let Some(beside) = beside {
                    self.bytes.1 += beside.bytes();
                    self.waits.push_front(Waits::Other(beside));
                }
                Next::Send(Sending::Message(message))
            }
            Some(Waits::Behind(message)) => {
                self.bytes.1 -= message.len();
                Next::Send(Sending::Message(message))
            }
            Some(Waits::Place) => unreachable!("looked at above"),
        }
    }
}

fn view_bytes(message: &[u8], beside: &Option<Sending>) -> usize {
    message.len() + beside.as_ref().map_or(0, Sending::bytes)
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn all(outbox: &mut Outbox) -> Vec<Next> {
        std::iter::from_fn(|| Some(outbox.take()).filter(|next| *next != Next::Nothing)).collect()
    }
    fn message(text: &[u8]) -> Sending {
        Sending::Message(text.into())
    }

    fn stream(bytes: &[u8]) -> Sending {
        Sending::Stream(Channel::MIN, bytes.into())
    }

    #[test]
    pub fn the_whole_view_comes_where_the_first_change_was() {
        let mut outbox = Outbox::default();
        let half = vec![1; OUTBOX_VIEW_BYTES_MAX / 2];
        assert_eq!(outbox.send(message(b"before")), Sent::Yes);
        assert_eq!((outbox.view(half.clone(), None), outbox.send(message(b"needs the first")), outbox.view(half, None)), (Sent::Yes, Sent::Yes, Sent::Yes));
        assert_eq!(outbox.view(vec![1], None), Sent::No, "one byte too many");
        assert_eq!(outbox.send(message(b"needs the last")), Sent::Yes);
        assert_eq!(all(&mut outbox), [Next::Send(message(b"before")), Next::AskForView]);
        assert_eq!(outbox.take(), Next::Nothing, "it asks once");
        assert_eq!(outbox.view(b"whole".into(), Some(stream(b"rest"))), Sent::Yes);
        assert_eq!(all(&mut outbox), [message(b"whole"), stream(b"rest"), message(b"needs the first"), message(b"needs the last")].map(Next::Send));
    }

    /// Else a click could come to a page that has changed since.
    #[test]
    fn no_view_overtakes_a_call() {
        let mut outbox = Outbox::default();
        let half = vec![1; OUTBOX_VIEW_BYTES_MAX / 2];
        assert_eq!((outbox.view(half.clone(), Some(stream(b"beside"))), outbox.call(b"call".into())), (Sent::Yes, Sent::Yes));
        assert_eq!((outbox.view(half.clone(), None), outbox.view(half.clone(), None), outbox.view(vec![1], None)), (Sent::Yes, Sent::Yes, Sent::No));
        // For the next call the view that it is about comes at once, whether there is room or not.
        assert_eq!((outbox.view(b"whole".into(), None), outbox.call(b"another".into())), (Sent::Yes, Sent::Yes));
        let all_of_it = [message(&half), stream(b"beside"), message(b"call"), message(b"whole"), message(b"another")].map(Next::Send);
        assert_eq!((all(&mut outbox), outbox.bytes), (all_of_it.into(), (0, 0)));
    }

    /// An answer does, and neither a view, nor a call that is about one, nor whatever stands behind such a one.
    #[test]
    fn only_what_is_about_no_view_goes_between_the_pieces_of_a_stream() {
        let mut outbox = Outbox::default();
        assert_eq!((outbox.send(message(b"answer")), outbox.view(b"view".into(), None), outbox.send(message(b"another"))), (Sent::Yes, Sent::Yes, Sent::Yes));
        assert_eq!((outbox.take_between(), outbox.take_between()), (Some(message(b"answer")), None));
        assert_eq!((outbox.call(b"call".into()), outbox.send(stream(b"beside")), outbox.send(message(b"last"))), (Sent::Yes, Sent::Yes, Sent::Yes));
        assert_eq!(outbox.take(), Next::Send(message(b"view")));
        assert_eq!((outbox.take_between(), outbox.take_between()), (Some(message(b"another")), None));
        assert_eq!(outbox.take(), Next::Send(message(b"call")));
        assert_eq!((outbox.take_between(), outbox.take()), (None, Next::Send(stream(b"beside"))));
        // A key's echo doesn't wait either.
        assert_eq!((outbox.frame(b"echo".into()), outbox.frames), (Sent::Yes, 4));
        assert_eq!([(); 3].map(|()| outbox.take_between()), [Some(message(b"last")), Some(Sending::Frame(b"echo".into())), None]);
        assert_eq!((outbox.bytes, outbox.frames), ((0, 0), 0));
    }

    // ---- in every order

    #[derive(Debug, Clone, Copy)]
    enum Act {
        Answer,
        Call,
        Change,
        /// With what is too large to be in it: two of them don't fit.
        Large,
        /// The writer does one thing.
        Write,
    }

    /// The core, the writer and whoever reads, around one outbox.
    struct Desk {
        outbox: Outbox,
        large: Arc<[u8]>,
        /// Of the views, as the core has them. `lacks`: it was told that there is no room, so whole ones come next.
        revision: usize,
        lacks: bool,
        /// How many answers and calls were sent.
        sent: usize,
        /// Of a stream so many pieces are still to go.
        pieces: usize,
        /// What the reader has seen of the views, and of all else.
        seen: usize,
        read: usize,
        /// It has read why the link ends.
        is_over: bool,
    }
    impl Desk {
        /// A message says what it is, and which revision it is about: a change comes after the one before it.
        fn view(&mut self, kind: u8, beside: bool) {
            self.revision += 1;
            if self.lacks {
                return;
            }
            let beside = beside.then(|| Sending::Stream(Channel::MIN, self.large.clone()));
            self.lacks = self.outbox.view(vec![kind, self.revision as u8], beside) == Sent::No;
        }
        fn whole(&mut self) {
            assert_eq!(self.outbox.view(vec![b'w', self.revision as u8], None), Sent::Yes, "there is a place for it");
            self.lacks = false;
        }
        fn does(&mut self, act: Act) {
            match act {
                Act::Answer => assert_eq!(self.outbox.send(Sending::Message(vec![b'a', self.revision as u8])), Sent::Yes),
                Act::Call => {
                    if self.lacks {
                        self.whole();
                    }
                    assert_eq!(self.outbox.call(vec![b'k', self.revision as u8]), Sent::Yes);
                }
                Act::Change => return self.view(b'c', false),
                Act::Large => return self.view(b'l', true),
                Act::Write => {
                    self.writes();
                    return;
                }
            }
            self.sent += 1;
        }
        /// As a link's writer does it: messages go between the pieces of a stream. Whether there was something.
        fn writes(&mut self) -> bool {
            if self.pieces > 0 {
                match self.outbox.take_between() {
                    Some(Sending::Message(message)) => self.reads(&message),
                    Some(other) => panic!("{other:?}"),
                    None => self.pieces -= 1,
                }
                return true;
            }
            match self.outbox.take() {
                Next::Send(Sending::Message(message)) => self.reads(&message),
                Next::Send(Sending::Stream(..)) => self.pieces = 2,
                Next::Send(Sending::Frame(_)) => unreachable!("nobody sends one"),
                Next::AskForView => self.whole(),
                Next::Nothing => return false,
            }
            true
        }
        fn reads(&mut self, message: &[u8]) {
            let (kind, of) = (message[0], usize::from(message[1]));
            assert!(self.pieces == 0 || kind == b'a', "{:?} goes between the parts of a view", kind as char);
            assert!(!self.is_over, "{:?} comes behind the last word", kind as char);
            match kind {
                b'w' => self.seen = of,
                b'c' | b'l' => assert_eq!(std::mem::replace(&mut self.seen, of) + 1, of, "a change comes after the one before it"),
                b'k' => assert_eq!(self.seen, of, "a call is about what they see"),
                b'e' => self.is_over = true,
                // (one that had no room doesn't come any more once the link ends, and the answers do)
                _ => assert!(self.seen >= of || self.outbox.ended && self.lacks, "the view that it needs comes first"),
            }
            self.read += usize::from(matches!(kind, b'a' | b'k'));
        }
    }

    #[test]
    fn whatever_comes_in_whichever_order_each_view_is_whole_before_the_next_and_the_last_word_is_the_last() {
        const LONG: u32 = 7;
        let all = [Act::Answer, Act::Call, Act::Change, Act::Large, Act::Write];
        let large: Arc<[u8]> = vec![0; OUTBOX_VIEW_BYTES_MAX * 2 / 3].into();
        let mut had_no_room = 0;
        for (n, ends_early) in (0..all.len().pow(LONG)).flat_map(|n| [(n, false), (n, true)]) {
            let acts: Vec<_> = (0..LONG).map(|at| all[n / all.len().pow(at) % all.len()]).collect();
            let ends = std::panic::catch_unwind(|| {
                let mut desk = Desk { outbox: Outbox::default(), large: large.clone(), revision: 0, lacks: false, sent: 0, pieces: 0, seen: 0, read: 0, is_over: false };
                let mut lacked = false;
                for act in &acts {
                    desk.does(*act);
                    lacked |= desk.lacks;
                }
                if ends_early {
                    desk.outbox.ends(vec![b'e', 0]);
                }
                while desk.writes() {}
                assert!(desk.seen == desk.revision || ends_early && desk.lacks, "a view is missing");
                assert_eq!((desk.read, desk.outbox.bytes, desk.is_over), (desk.sent, (0, 0), ends_early), "nothing is left");
                lacked
            });
            had_no_room += usize::from(ends.unwrap_or_else(|_| panic!("{acts:?}, and it ends: {ends_early}")));
        }
        assert!(had_no_room > 1000);
    }

    #[test]
    pub fn one_large_message_always_fits() {
        let mut outbox = Outbox::default();
        assert_eq!(outbox.send(message(b"small")), Sent::Yes);
        assert_eq!(outbox.view(vec![1; 2 * OUTBOX_VIEW_BYTES_MAX], None), Sent::Yes);
        assert_eq!(outbox.send(Sending::Stream(Channel::MIN, vec![1; OUTBOX_BYTES_MAX].into())), Sent::Yes);
        assert_eq!(outbox.send(message(b"x")), Sent::No, "and then nothing more");
        assert_eq!(all(&mut outbox).len(), 3);
        assert_eq!((outbox.send(message(b"x")), outbox.view(vec![1], None)), (Sent::Yes, Sent::Yes));
    }

    /// A picture is as large as it is, and nothing comes behind it. It costs neither a view nor the link.
    #[test]
    pub fn terminals_go_on_once_little_of_them_waits() {
        let mut outbox = Outbox::default();
        assert!(outbox.flows(0) && !outbox.flows_again(), "nothing has stopped them");
        let sizes = [1, OUTBOX_FRAMES_BYTES_MAX - 2, OUTBOX_BYTES_MAX];
        assert!(sizes.iter().all(|size| outbox.frame(vec![0; *size]) == Sent::Yes));
        assert!(!outbox.flows(0) && std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| outbox.frame(vec![0]))).is_err(), "nobody was asked");
        assert_eq!((outbox.bytes, outbox.send(message(b"answer")), outbox.view(b"view".into(), None)), ((0, 0), Sent::Yes, Sent::Yes));
        let mut again = vec![];
        for _ in 0..5 {
            assert!(matches!(outbox.take(), Next::Send(_)));
            again.push(outbox.flows_again());
        }
        assert_eq!((again, outbox.frames), (vec![false, false, true, false, false], 0), "it is said once");
        assert!(outbox.flows(OUTBOX_FRAMES_BYTES_MAX - 1) && !outbox.flows(OUTBOX_FRAMES_BYTES_MAX), "what is about to come counts");
    }

    /// However full it is, and whatever still comes.
    #[test]
    fn a_link_that_ends_says_why_and_nothing_after() {
        for is_full in [false, true] {
            let mut outbox = Outbox::default();
            while outbox.view(vec![1; OUTBOX_VIEW_BYTES_MAX / 2], None) == Sent::Yes {}
            while is_full && outbox.send(Sending::Message(vec![1; OUTBOX_BYTES_MAX / 4])) == Sent::Yes {}
            outbox.ends(b"why".into());
            assert_eq!((outbox.send(message(b"x")), outbox.view(vec![1], None), outbox.call(b"x".into())), (Sent::No, Sent::No, Sent::No));
            outbox.ends(b"another".into());
            let all = all(&mut outbox);
            assert_eq!((all.last(), all.contains(&Next::AskForView), outbox.bytes), (Some(&Next::Send(message(b"why"))), false, (0, 0)));
        }
    }

    /// It is asked for the next ones as if there had been none.
    #[test]
    fn whoever_wants_no_views_waits_for_none() {
        let mut outbox = Outbox::default();
        let large = || vec![1; OUTBOX_VIEW_BYTES_MAX];
        for _ in 0..2 {
            assert_eq!((outbox.view(large(), None), outbox.view(large(), None)), (Sent::Yes, Sent::No));
            assert_eq!(outbox.take(), Next::AskForView);
            outbox.no_views();
            assert_eq!(outbox.take(), Next::Nothing);
        }
    }
}
