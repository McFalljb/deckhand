//! Bytes to messages and back, for both ways in which a client can speak (`deckhand_protocol::frame`): in frames, or in
//! lines of JSON. The first byte that comes says which, and it stays so for the whole link.

use std::sync::Arc;

use deckhand_core::engine::outbox::{Next, Outbox, Sending};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    frame::{BadFrame, Channel, Frame, split_line},
    limits::{FRAME_BYTES_MAX, HELLO_BYTES_MAX},
    stream::pieces,
};

/// So much memory a link keeps for what comes and goes next.
const KEPT: usize = 128 << 10;
/// So much is taken out of the outbox at once: what is taken gives way to nothing any more.
const AT_ONCE: usize = 64 << 10;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Speaks {
    Frames,
    Lines,
}

/// What has come, and wasn't handed on yet.
#[derive(Default)]
pub struct Reading {
    speaks: Option<Speaks>,
    bytes: Vec<u8>,
    /// What was handed on ends here.
    start: usize,
    /// No line ends before this.
    looked: usize,
    has_begun: bool,
}

impl Reading {
    /// Their very first byte says how they speak. (What is neither is a line that isn't JSON, and is told so.)
    pub fn begins(&mut self, first: u8) {
        self.speaks.get_or_insert(if first == 0 { Speaks::Frames } else { Speaks::Lines });
    }
    pub fn came(&mut self, bytes: &[u8]) {
        bytes.first().into_iter().for_each(|first| self.begins(*first));
        self.bytes.drain(..self.start);
        self.looked = self.looked.saturating_sub(self.start);
        self.start = 0;
        self.bytes.extend_from_slice(bytes);
    }
    /// The next message, if all of it has come. An error is the end of the link: nobody knows where the next one begins.
    pub fn next(&mut self) -> Result<Option<Vec<u8>>, Refusal> {
        let most = if self.has_begun { FRAME_BYTES_MAX } else { HELLO_BYTES_MAX };
        loop {
            let Some(speaks) = self.speaks.filter(|_| self.start < self.bytes.len()) else {
                (self.start, self.looked) = (0, 0);
                self.bytes.clear();
                self.bytes.shrink_to(KEPT);
                return Ok(None);
            };
            let (message, length) = match speaks {
                Speaks::Frames => match Frame::split(&self.bytes[self.start..], most).map_err(refusal)? {
                    None => return Ok(None),
                    Some((Frame::Message(message), length)) => (Some(message.to_vec()), length),
                    // Of a kind that this build doesn't know, or for a stream that nobody here reads: skipped, as the wire has it
                    Some((_, length)) => (None, length),
                },
                Speaks::Lines => {
                    // (a long line comes in many pieces, and isn't gone through again with each)
                    let looked = self.looked.max(self.start);
                    self.looked = self.bytes.len();
                    let has_end = self.bytes[looked..].contains(&b'\n');
                    if !has_end && self.bytes.len() - self.start <= most as usize {
                        return Ok(None);
                    }
                    let Some((line, length)) = split_line(&self.bytes[self.start..], most).map_err(refusal)? else { return Ok(None) };
                    let line = line.to_vec();
                    self.looked = self.start + length;
                    (Some(line), length)
                }
            };
            self.start += length;
            if message.is_some() {
                self.has_begun = true;
                return Ok(message);
            }
        }
    }
    #[cfg(test)]
    pub fn waiting(&self) -> usize {
        self.bytes.len() - self.start
    }
    /// Whether they speak in frames. `None`: they haven't said anything, so nobody knows how to tell them anything.
    pub fn has_frames(&self) -> Option<bool> {
        self.speaks.map(|speaks| speaks == Speaks::Frames)
    }
}

fn refusal(bad: BadFrame) -> Refusal {
    match bad {
        BadFrame::TooLarge => Refusal::new(ErrorCode::TooLarge, "A message is larger than Deckhand reads."),
        BadFrame::WrongChannel | BadFrame::Malformed => Refusal::new(ErrorCode::BadMessage, "What came isn't a frame that Deckhand knows."),
    }
}

/// What is on its way out.
#[derive(Default)]
pub struct Writing {
    bytes: Vec<u8>,
    /// What was written ends here.
    start: usize,
    /// The rest of a stream, from this piece on.
    stream: Option<(Channel, Arc<[u8]>, usize)>,
}

impl Writing {
    pub fn waiting(&self) -> &[u8] {
        &self.bytes[self.start..]
    }
    pub fn went(&mut self, bytes: usize) {
        assert!(bytes <= self.waiting().len(), "more than there was");
        self.start += bytes;
    }
    /// Takes the next from the outbox, once all is written that was taken. `AskForView`: that has to be told to the core.
    pub fn fill(&mut self, outbox: &mut Outbox, has_frames: bool) -> Next {
        assert!(self.waiting().is_empty(), "first what was taken before");
        self.start = 0;
        self.bytes.clear();
        self.bytes.shrink_to(KEPT);
        while self.bytes.len() < AT_ONCE {
            if self.stream.is_some() {
                // (as many of them as of a stream: neither waits for long)
                while self.bytes.len() < AT_ONCE
                    && let Some(message) = outbox.take_between()
                {
                    self.message(&message, has_frames);
                }
                self.piece();
                continue;
            }
            match outbox.take() {
                Next::Send(Sending::Message(message)) => self.message(&message, has_frames),
                Next::Send(Sending::Stream(channel, bytes)) if has_frames => self.stream = Some((channel, bytes, 0)),
                // Lines have no streams. The message before it has named one, and whoever speaks lines knows that they get none.
                Next::Send(Sending::Stream(..)) => {}
                other => return other,
            }
        }
        Next::Nothing
    }
    fn message(&mut self, message: &[u8], has_frames: bool) {
        if has_frames {
            Frame::Message(message).write(&mut self.bytes);
        } else {
            self.bytes.extend_from_slice(message);
            self.bytes.push(b'\n');
        }
    }
    /// The next one of the stream, or its end.
    fn piece(&mut self) {
        let (channel, bytes, piece) = self.stream.take().expect("one is on its way");
        let next = pieces(&bytes).nth(piece);
        match next {
            Some((offset, bytes)) => Frame::Data { channel, offset, bytes }.write(&mut self.bytes),
            None => Frame::Close { channel }.write(&mut self.bytes),
        }
        self.stream = next.is_some().then(|| (channel, bytes.clone(), piece + 1));
    }
}

#[cfg(test)]
mod tests {
    use deckhand_core::{engine::io::Sent, limits::OUTBOX_BYTES_MAX};
    use proptest::prelude::*;

    use super::*;

    #[derive(Debug, Clone)]
    enum Item {
        Message(Vec<u8>),
        /// Of a stream, or of a kind that only a later build knows.
        Other(u8, Vec<u8>),
    }
    fn item() -> impl Strategy<Value = Item> {
        let bytes = || prop::collection::vec(any::<u8>(), 0..40);
        prop_oneof![3 => bytes().prop_map(Item::Message), 1 => (any::<bool>(), bytes()).prop_map(|(is_known, bytes)| Item::Other(if is_known { 1 } else { 200 }, bytes))]
    }
    /// All that is read from this, in pieces of these sizes.
    fn read(bytes: &[u8], sizes: &[usize]) -> (Vec<Vec<u8>>, Option<ErrorCode>) {
        let (mut reading, mut all, mut rest, mut sizes) = (Reading::default(), vec![], bytes, sizes.iter().cycle());
        while !rest.is_empty() {
            let (now, later) = rest.split_at((*sizes.next().unwrap()).min(rest.len()));
            rest = later;
            reading.came(now);
            loop {
                match reading.next() {
                    Ok(Some(message)) => all.push(message),
                    Ok(None) => break,
                    Err(why) => return (all, Some(why.code())),
                }
            }
        }
        (all, None)
    }

    proptest! {
        #[test]
        fn any_pieces_give_the_same_messages(items in prop::collection::vec(item(), 0..12), has_frames: bool, breaks: bool, sizes in prop::collection::vec(1..50usize, 1..6)) {
            let (mut bytes, mut want) = (vec![], vec![]);
            for item in items {
                match item {
                    Item::Message(mut message) => {
                        if has_frames {
                            Frame::Message(&message).write(&mut bytes);
                        } else {
                            message.iter_mut().for_each(|byte| *byte = (*byte).clamp(b' ', b'~'));
                            bytes.extend([&message[..], b"\n"].concat());
                        }
                        want.push(message);
                    }
                    // (a frame that begins with another byte than zero is the first thing that nobody says)
                    Item::Other(kind, payload) if has_frames && !want.is_empty() => {
                        bytes.extend([&[1, 0, 0, 0, kind][..], &(payload.len() as u32 + 8).to_le_bytes(), &[0; 8], &payload].concat());
                    }
                    Item::Other(..) => {}
                }
            }
            let mut why = None;
            if breaks && has_frames {
                bytes.extend([0, 0, 0, 0, 7, 0, 0, 0, 255]);
                why = Some(ErrorCode::TooLarge);
            }
            prop_assert_eq!(read(&bytes, &sizes), (want.clone(), why));
            prop_assert_eq!(read(&bytes, &[bytes.len().max(1)]), (want, why), "all at once");
        }

        /// Whatever a stranger sends: it never breaks this, and costs no more memory than it is long.
        #[test]
        fn anything_can_come(bytes in prop::collection::vec(prop_oneof![Just(0), Just(7), Just(b'{'), Just(b'\n'), any::<u8>()], 0..300), sizes in prop::collection::vec(1..50usize, 1..6)) {
            prop_assert_eq!(read(&bytes, &sizes), read(&bytes, &[300]));
        }
    }

    #[test]
    fn a_hello_is_small_and_nothing_is_larger_than_a_frame() {
        let line = |length: u32| [vec![b'x'; length as usize], b"\n".to_vec()].concat();
        let frame = |length: u32| [&[0, 0, 0, 0, 7][..], &length.to_le_bytes(), &vec![b'x'; length as usize]].concat();
        for message in [&line as &dyn Fn(u32) -> Vec<u8>, &frame] {
            let after = |length| [message(1), message(length)].concat();
            for (bytes, want) in [
                (message(HELLO_BYTES_MAX), (1, None)),
                (message(HELLO_BYTES_MAX + 1), (0, Some(ErrorCode::TooLarge))),
                (after(FRAME_BYTES_MAX), (2, None)),
                (after(FRAME_BYTES_MAX + 1), (1, Some(ErrorCode::TooLarge))),
            ] {
                let (all, why) = read(&bytes, &[AT_ONCE]);
                assert_eq!((all.len(), why), want, "{} bytes", bytes.len());
            }
        }
        // It is refused by what a frame says of itself, before its bytes come.
        assert_eq!(read(&frame(FRAME_BYTES_MAX + 1)[..9], &[9]).1, Some(ErrorCode::TooLarge));
        assert_eq!(read(&[0, 0, 0, 0, 1, 8, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0], &[1]).1, Some(ErrorCode::BadMessage), "there is no stream 0");
    }

    /// What is taken out of the outbox gives way to nothing any more, so it is little.
    #[test]
    fn little_is_taken_at_once() {
        let (mut outbox, mut writing) = (Outbox::default(), Writing::default());
        while outbox.send(Sending::Message(vec![b'x'; 1000])) == Sent::Yes {}
        let mut count = 0;
        while writing.fill(&mut outbox, true) == Next::Nothing && !writing.waiting().is_empty() {
            assert!(writing.waiting().len() < AT_ONCE + 1100);
            count += writing.waiting().len();
            writing.went(writing.waiting().len());
        }
        assert!(count > OUTBOX_BYTES_MAX);
    }
}
