//! What the links have sent and the core hasn't looked at yet: one queue for each link, served in turn. So a flood on one
//! link costs the others nothing but one message each round. Whoever reads the sockets fills it, and the core's thread
//! empties it.

use std::collections::{BTreeMap, VecDeque};

use super::io::{LinkId, Sent};
use crate::limits::{INBOX_BYTES_MAX, INBOX_MESSAGES_MAX};

#[derive(Default)]
struct Queue {
    messages: VecDeque<Vec<u8>>,
    bytes: usize,
}

#[derive(Default)]
pub struct Inbox {
    links: BTreeMap<LinkId, Queue>,
    last: Option<LinkId>,
}

impl Inbox {
    /// `No`: this link's queue is full. The reader keeps the message, and reads nothing more of this link until `has_room`.
    pub fn put(&mut self, link: LinkId, message: &mut Vec<u8>) -> Sent {
        if !self.has_room(link, message.len()) {
            return Sent::No;
        }
        let queue = self.links.entry(link).or_default();
        queue.bytes += message.len();
        queue.messages.push_back(std::mem::take(message));
        Sent::Yes
    }
    /// Whether `put` would take a message of this size.
    pub fn has_room(&self, link: LinkId, bytes: usize) -> bool {
        self.links.get(&link).is_none_or(|queue| queue.messages.len() < INBOX_MESSAGES_MAX && queue.bytes + bytes <= INBOX_BYTES_MAX)
    }
    /// The next message: of the link after the one that was served last.
    pub fn take(&mut self) -> Option<(LinkId, Vec<u8>)> {
        let after = self.last.and_then(|last| self.links.range(last..).map(|(link, _)| *link).find(|link| *link != last));
        let link = after.or_else(|| self.links.keys().next().copied())?;
        let queue = self.links.get_mut(&link)?;
        let message = queue.messages.pop_front()?;
        queue.bytes -= message.len();
        if queue.messages.is_empty() {
            self.links.remove(&link);
        }
        self.last = Some(link);
        Some((link, message))
    }
    /// What it had sent is still done: `Closed` comes after the last of it.
    pub fn is_empty(&self, link: LinkId) -> bool {
        !self.links.contains_key(&link)
    }
}

#[cfg(test)]
pub(super) mod tests {
    use super::*;

    fn put(inbox: &mut Inbox, link: u64, message: &[u8]) -> Sent {
        inbox.put(LinkId(link), &mut message.to_vec())
    }

    #[test]
    fn a_flood_costs_the_others_one_message_a_round() {
        let mut inbox = Inbox::default();
        while put(&mut inbox, 1, b"flood") == Sent::Yes {}
        while put(&mut inbox, 3, b"flood") == Sent::Yes {}
        assert_eq!(inbox.take().unwrap().0, LinkId(1));
        assert_eq!(put(&mut inbox, 2, b"save"), Sent::Yes, "nobody else's flood fills this link's queue");
        assert_eq!(inbox.take().unwrap(), (LinkId(2), b"save".to_vec()));
        assert_eq!([inbox.take().unwrap().0, inbox.take().unwrap().0, inbox.take().unwrap().0], [LinkId(3), LinkId(1), LinkId(3)]);
    }

    #[test]
    pub fn a_full_queue_stops_its_own_link_only() {
        let mut inbox = Inbox::default();
        for _ in 0..INBOX_MESSAGES_MAX {
            assert_eq!(put(&mut inbox, 1, b"x"), Sent::Yes);
        }
        let mut kept = b"x".to_vec();
        assert_eq!((inbox.put(LinkId(1), &mut kept), kept), (Sent::No, b"x".to_vec()), "the reader still has it");
        assert!(!inbox.has_room(LinkId(1), 1) && inbox.has_room(LinkId(2), 1));
        inbox.take();
        assert_eq!(put(&mut inbox, 1, b"x"), Sent::Yes);

        let mut inbox = Inbox::default();
        assert_eq!(put(&mut inbox, 1, &vec![0; INBOX_BYTES_MAX]), Sent::Yes);
        assert_eq!(put(&mut inbox, 1, b"x"), Sent::No, "by its bytes");
    }

    #[test]
    fn a_links_messages_stay_in_their_order() {
        let mut inbox = Inbox::default();
        for n in 0..10u8 {
            let _ = put(&mut inbox, 1 + u64::from(n % 2), &[n]);
        }
        let all: Vec<_> = std::iter::from_fn(|| inbox.take()).collect();
        assert_eq!(all.iter().filter(|(link, _)| *link == LinkId(1)).map(|(_, message)| message[0]).collect::<Vec<_>>(), [0, 2, 4, 6, 8]);
        assert!(all.len() == 10 && inbox.is_empty(LinkId(1)) && inbox.take().is_none());
    }
}
