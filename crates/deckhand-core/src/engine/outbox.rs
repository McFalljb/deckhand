//! What waits to be sent on one link. A slow reader costs a bounded amount of memory: changes of the views give way to one
//! whole view, made when the reader comes to it, and a link whose other messages don't fit either is dropped.

use std::{collections::VecDeque, sync::Arc};

use deckhand_protocol::frame::Channel;

use super::io::Sent;
use crate::limits::{OUTBOX_BYTES_MAX, OUTBOX_VIEW_BYTES_MAX};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Sending {
    Message(Vec<u8>),
    Stream(Channel, Arc<[u8]>),
}
impl Sending {
    fn bytes(&self) -> usize {
        match self {
            Self::Message(message) => message.len(),
            Self::Stream(_, bytes) => bytes.len(),
        }
    }
}

enum Waits {
    Other(Sending),
    /// With what is too large to be in it.
    View(Vec<u8>, Option<Sending>),
    /// The next view goes here.
    Place,
    Call(Vec<u8>),
}

/// What the writer of a link does next.
#[derive(Debug, PartialEq, Eq)]
pub enum Next {
    Send(Sending),
    /// Tell the core that there is `Event::Room`, and go on when the outbox changed.
    AskForView,
    Nothing,
}

#[derive(Default)]
pub struct Outbox {
    waits: VecDeque<Waits>,
    /// Of the views, and of all else.
    bytes: (usize, usize),
    asked: bool,
    ended: bool,
}

impl Outbox {
    pub fn send(&mut self, what: Sending) -> Sent {
        // (one more than fills it still goes, or a large picture or view would never fit)
        if self.ended || self.bytes.1 >= OUTBOX_BYTES_MAX {
            return Sent::No;
        }
        self.bytes.1 += what.bytes();
        self.waits.push_back(Waits::Other(what));
        Sent::Yes
    }
    /// The same for what the core asks of a client: that is about what the views before it show, and nothing of the views
    /// after it. So they stay as they are, and count like all else.
    pub fn call(&mut self, message: Vec<u8>) -> Sent {
        assert!(!self.waits.iter().any(|waits| matches!(waits, Waits::Place)), "the view comes first that it is about");
        let before = std::mem::take(&mut self.waits);
        self.waits = before
            .into_iter()
            .flat_map(|waits| if let Waits::View(message, beside) = waits { [Some(Sending::Message(message)), beside].map(|it| it.map(Waits::Other)) } else { [Some(waits), None] })
            .flatten()
            .collect();
        self.bytes = (0, self.bytes.0 + self.bytes.1);
        if self.ended || self.bytes.1 >= OUTBOX_BYTES_MAX {
            return Sent::No;
        }
        self.bytes.1 += message.len();
        self.waits.push_back(Waits::Call(message));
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
            self.waits[place] = Waits::View(message, beside);
            return Sent::Yes;
        }
        if self.bytes.0 > 0 && self.bytes.0 + bytes > OUTBOX_VIEW_BYTES_MAX {
            let first = self.waits.iter().position(|waits| matches!(waits, Waits::View(..))).expect("their bytes are counted");
            self.waits[first] = Waits::Place;
            self.waits.retain(|waits| !matches!(waits, Waits::View(..)));
            self.bytes.0 = 0;
            return Sent::No;
        }
        self.bytes.0 += bytes;
        self.waits.push_back(Waits::View(message, beside));
        Sent::Yes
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
            self.waits.push_back(Waits::Other(Sending::Message(last)));
            self.ended = true;
        }
    }
    /// What may go between two pieces of a stream (`deckhand_protocol::stream`), so that nobody waits for all of it: the next
    /// message, unless it is about what the stream may bring. That is a view, and what the core asks of the client.
    pub fn take_between(&mut self) -> Option<Vec<u8>> {
        let Some(Waits::Other(Sending::Message(message))) = self.waits.pop_front_if(|next| matches!(next, Waits::Other(Sending::Message(_)))) else { return None };
        self.bytes.1 -= message.len();
        Some(message)
    }
    /// What it gives out is on its way: nothing takes its place any more.
    pub fn take(&mut self) -> Next {
        if let Some(Waits::Place) = self.waits.front() {
            return if std::mem::replace(&mut self.asked, true) { Next::Nothing } else { Next::AskForView };
        }
        match self.waits.pop_front() {
            None => Next::Nothing,
            Some(Waits::Other(what)) => {
                self.bytes.1 -= what.bytes();
                Next::Send(what)
            }
            Some(Waits::View(message, beside)) => {
                self.bytes.0 -= view_bytes(&message, &beside);
                if let Some(beside) = beside {
                    self.bytes.1 += beside.bytes();
                    self.waits.push_front(Waits::Other(beside));
                }
                Next::Send(Sending::Message(message))
            }
            Some(Waits::Call(message)) => {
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
        assert_eq!((outbox.take_between(), outbox.take_between()), (Some(b"answer".into()), None));
        assert_eq!((outbox.call(b"call".into()), outbox.send(stream(b"beside")), outbox.send(message(b"last"))), (Sent::Yes, Sent::Yes, Sent::Yes));
        assert_eq!(outbox.take(), Next::Send(message(b"view")));
        assert_eq!((outbox.take_between(), outbox.take_between()), (Some(b"another".into()), None));
        assert_eq!(outbox.take(), Next::Send(message(b"call")));
        assert_eq!((outbox.take_between(), outbox.take()), (None, Next::Send(stream(b"beside"))));
        assert_eq!((outbox.take_between(), outbox.take_between(), outbox.bytes), (Some(b"last".into()), None, (0, 0)));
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
