//! What the links have sent and the core hasn't looked at yet: one queue for each link. Whoever reads the sockets fills it, and
//! the core's thread empties it. In each round it takes one message of every link that has some, so a flood on one costs the
//! others nothing but one message each round.
//!
//! **Only this says what there is, and whose.** Nothing is counted beside it.

use std::collections::{BTreeMap, VecDeque};

use deckhand_protocol::frame::Channel;

use super::io::{Event, LinkId, OnChannel};
use crate::limits::{INBOX_BYTES_MAX, INBOX_MESSAGES_MAX};

/// What came: a message, or something on a terminal's channel. A link's stay in the order in which they were sent.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Said {
    Message(Vec<u8>),
    OnChannel(Channel, OnChannel),
}
impl Said {
    fn bytes(&self) -> usize {
        match self {
            Self::Message(message) => message.len(),
            Self::OnChannel(_, OnChannel::Typed { bytes, .. }) => bytes.len(),
            Self::OnChannel(..) => 0,
        }
    }
    /// The core's next turn.
    pub fn of(self, link: LinkId) -> Event {
        match self {
            Self::Message(bytes) => Event::Said { link, bytes },
            Self::OnChannel(channel, said) => Event::OnChannel { link, channel, said },
        }
    }
}

#[derive(Default)]
struct Queue {
    messages: VecDeque<Said>,
    bytes: usize,
}

#[derive(Default)]
pub struct Inbox(BTreeMap<LinkId, Queue>);

impl Inbox {
    /// Everything that was read goes in, so that nothing waits elsewhere: the limit is for reading on.
    pub fn put(&mut self, link: LinkId, message: Said) {
        let queue = self.0.entry(link).or_default();
        queue.bytes += message.bytes();
        queue.messages.push_back(message);
    }
    /// Whether to read on from this link.
    pub fn has_room(&self, link: LinkId) -> bool {
        self.0.get(&link).is_none_or(|queue| queue.messages.len() < INBOX_MESSAGES_MAX && queue.bytes < INBOX_BYTES_MAX)
    }
    /// Everybody who has sent something that is still here.
    pub fn links(&self) -> impl Iterator<Item = LinkId> {
        self.0.keys().copied()
    }
    /// The next message of this link.
    pub fn take(&mut self, link: LinkId) -> Option<Said> {
        let queue = self.0.get_mut(&link)?;
        let message = queue.messages.pop_front().expect("a queue without a message goes");
        queue.bytes -= message.bytes();
        if queue.messages.is_empty() {
            self.0.remove(&link);
        }
        Some(message)
    }
    /// What it had sent is still done: `Closed` comes after the last of it.
    pub fn is_empty(&self, link: LinkId) -> bool {
        !self.0.contains_key(&link)
    }
    /// The link is gone, or was ended here: nothing that it said counts any more.
    pub fn forget(&mut self, link: LinkId) {
        self.0.remove(&link);
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn message(bytes: &[u8]) -> Said {
        Said::Message(bytes.into())
    }
    fn fill(inbox: &mut Inbox, link: u64) {
        while inbox.has_room(LinkId(link)) {
            inbox.put(LinkId(link), message(b"flood"));
        }
    }
    /// One of each.
    fn round(inbox: &mut Inbox) -> Vec<(u64, Said)> {
        let links: Vec<_> = inbox.links().collect();
        links.into_iter().map(|link| (link.0, inbox.take(link).unwrap())).collect()
    }

    #[test]
    fn a_flood_costs_the_others_one_message_a_round() {
        let mut inbox = Inbox::default();
        fill(&mut inbox, 1);
        fill(&mut inbox, 3);
        assert!(inbox.has_room(LinkId(2)), "nobody else's flood fills this link's queue");
        inbox.put(LinkId(2), message(b"save"));
        let flood = |link| (link, message(b"flood"));
        assert_eq!(round(&mut inbox), [flood(1), (2, message(b"save")), flood(3)]);
        assert_eq!(round(&mut inbox), [flood(1), flood(3)]);
    }

    #[test]
    pub fn a_full_queue_stops_its_own_link_only() {
        let typed = |bytes| Said::OnChannel(Channel::MIN, OnChannel::Typed { by_user: true, offset: 0, bytes: vec![0; bytes] });
        let all = [
            (message(b"x"), INBOX_MESSAGES_MAX),
            (message(&vec![0; INBOX_BYTES_MAX / 2]), 2),
            (message(&vec![0; INBOX_BYTES_MAX]), 1),
            (Said::OnChannel(Channel::MIN, OnChannel::Took(1)), INBOX_MESSAGES_MAX),
            (typed(INBOX_BYTES_MAX / 2), 2),
        ];
        for (one, most) in all {
            let mut inbox = Inbox::default();
            for _ in 0..most {
                assert!(inbox.has_room(LinkId(1)));
                inbox.put(LinkId(1), one.clone());
            }
            assert!(!inbox.has_room(LinkId(1)) && inbox.has_room(LinkId(2)), "{} bytes", one.bytes());
            // (what one read brought goes in all the same)
            inbox.put(LinkId(1), message(b"last"));
            (0..2).for_each(|_| drop(inbox.take(LinkId(1))));
            assert!(inbox.has_room(LinkId(1)));
        }
    }

    #[test]
    fn a_links_messages_stay_in_their_order() {
        let mut inbox = Inbox::default();
        (0..10_u8).for_each(|n| inbox.put(LinkId(1 + u64::from(n % 2)), message(&[n])));
        let all: Vec<_> = std::iter::from_fn(|| inbox.take(LinkId(1))).collect();
        assert!(all == [0, 2, 4, 6, 8].map(|n| message(&[n])) && inbox.is_empty(LinkId(1)));
        assert_eq!(inbox.take(LinkId(2)), Some(message(&[1])));
    }

    #[test]
    fn a_link_that_goes_takes_its_messages_with_it() {
        let mut inbox = Inbox::default();
        [1, 2].iter().for_each(|link| fill(&mut inbox, *link));
        inbox.forget(LinkId(1));
        assert!(inbox.is_empty(LinkId(1)) && inbox.take(LinkId(1)).is_none() && inbox.has_room(LinkId(1)));
        assert_eq!(inbox.links().collect::<Vec<_>>(), [LinkId(2)]);
    }
}
