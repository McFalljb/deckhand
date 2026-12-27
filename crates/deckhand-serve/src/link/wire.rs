//! Bytes to messages and back, for both ways in which a client can speak (`deckhand_protocol::frame`): in frames, or in
//! lines of JSON. The first byte that comes says which, and it stays so for the whole link.

use std::sync::Arc;

use deckhand_core::engine::{
    inbox::Said,
    io::OnChannel,
    outbox::{Next, Outbox, Sending},
};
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
    /// The next message, or what is said on a channel, if all of it has come. An error is the end of the link: nobody knows where the next one begins.
    pub fn next(&mut self) -> Result<Option<Said>, Refusal> {
        let most = if self.has_begun { FRAME_BYTES_MAX } else { HELLO_BYTES_MAX };
        loop {
            let Some(speaks) = self.speaks.filter(|_| self.start < self.bytes.len()) else {
                (self.start, self.looked) = (0, 0);
                self.bytes.clear();
                self.bytes.shrink_to(KEPT);
                return Ok(None);
            };
            let (said, length) = match speaks {
                Speaks::Frames => match Frame::split(&self.bytes[self.start..], most).map_err(refusal)? {
                    None => return Ok(None),
                    Some((Frame::Message(message), length)) => (Some(Said::Message(message.to_vec())), length),
                    // (nobody has a channel before their hello. What no client says, or this build doesn't know, is skipped, as the wire
                    // has it)
                    Some((frame, length)) => (OnChannel::of(&frame).filter(|_| self.has_begun).map(|(channel, said)| Said::OnChannel(channel, said)), length),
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
                    (Some(Said::Message(line)), length)
                }
            };
            self.start += length;
            if said.is_some() {
                self.has_begun = true;
                return Ok(said);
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
                    && let Some(what) = outbox.take_between()
                {
                    self.sends(what, has_frames);
                }
                self.piece();
                continue;
            }
            match outbox.take() {
                Next::Send(what) => self.sends(what, has_frames),
                other => return other,
            }
        }
        Next::Nothing
    }
    fn sends(&mut self, what: Sending, has_frames: bool) {
        match what {
            Sending::Message(message) => self.message(&message, has_frames),
            // Lines have no streams. The message before it has named one, and whoever speaks lines knows that they get none.
            Sending::Stream(..) | Sending::Frame(_) if !has_frames => {}
            Sending::Stream(channel, bytes) => self.stream = Some((channel, bytes, 0)),
            // (a picture is large, and most often comes alone)
            Sending::Frame(frame) if self.bytes.is_empty() => self.bytes = frame,
            Sending::Frame(frame) => self.bytes.extend_from_slice(&frame),
        }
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
    use deckhand_protocol::frame::{Grid, SnapshotFormat};
    use proptest::prelude::*;

    use super::*;

    #[derive(Debug, Clone)]
    enum Item {
        Message(Vec<u8>),
        /// On a channel.
        Other(usize, Vec<u8>),
    }
    fn item() -> impl Strategy<Value = Item> {
        let bytes = || prop::collection::vec(any::<u8>(), 0..40);
        prop_oneof![3 => bytes().prop_map(Item::Message), 2 => (0..9usize, bytes()).prop_map(|(kind, bytes)| Item::Other(kind, bytes))]
    }
    const GRID: Grid = Grid { cols: 80, rows: 24, width: 0, height: 0 };
    /// What a client can say on a channel, and four that are skipped: what only the core says, and a kind that only a later build
    /// knows.
    fn on_channel(kind: usize, bytes: &[u8]) -> (Vec<u8>, Option<Said>) {
        let channel = Channel::new(9).unwrap();
        let (frame, said) = match kind {
            0 => (Frame::Data { channel, offset: 5, bytes }, Some(OnChannel::Typed { by_user: true, offset: 5, bytes: bytes.into() })),
            1 => (Frame::Credit { channel, bytes: 7 }, Some(OnChannel::Took(7))),
            2 => (Frame::Resize { channel, offset: 0, grid: GRID }, Some(OnChannel::Fits(GRID))),
            3 => (Frame::Focus { channel, gained: true }, Some(OnChannel::Focus(true))),
            4 => (Frame::Snapshot { channel, offset: 0, grid: GRID, format: SnapshotFormat::Vt, bytes }, None),
            5 => (Frame::Close { channel }, None),
            6 => (Frame::Report { channel, offset: 5, bytes }, Some(OnChannel::Typed { by_user: false, offset: 5, bytes: bytes.into() })),
            7 => (Frame::Scroll { channel, offset: 5 }, None),
            _ => (Frame::Unknown { channel: 9, kind: 200 }, None),
        };
        let mut written = vec![];
        frame.write(&mut written);
        (written, said.map(|said| Said::OnChannel(channel, said)))
    }
    /// All that is read from this, in pieces of these sizes.
    fn read(bytes: &[u8], sizes: &[usize]) -> (Vec<Said>, Option<ErrorCode>) {
        let (mut reading, mut all, mut rest, mut sizes) = (Reading::default(), vec![], bytes, sizes.iter().cycle());
        while !rest.is_empty() {
            let (now, later) = rest.split_at((*sizes.next().unwrap()).min(rest.len()));
            rest = later;
            reading.came(now);
            loop {
                match reading.next() {
                    Ok(Some(said)) => all.push(said),
                    Ok(None) => break,
                    Err(why) => return (all, Some(why.code())),
                }
            }
        }
        (all, None)
    }

    /// So many cases by day. A long test says more with `PROPTEST_CASES`.
    fn by_day(few: u32) -> u32 {
        match ProptestConfig::default().cases {
            256 => few,
            many => many,
        }
    }
    #[test]
    #[ignore = "the same for long: many more messages"]
    fn each_at_length() {
        let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("link::wire::tests::").env("PROPTEST_CASES", "4000").status().unwrap();
        assert!(done.success(), "{done}");
    }
    proptest! {
        #![proptest_config(ProptestConfig { cases: by_day(64), ..ProptestConfig::default() })]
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
                        want.push(Said::Message(message));
                    }
                    // (a frame that begins with another byte than zero is the first thing that nobody says)
                    Item::Other(kind, payload) if has_frames && !want.is_empty() => {
                        let (written, said) = on_channel(kind, &payload);
                        bytes.extend(written);
                        want.extend(said);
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

    /// Nobody was given one yet, so it is about nothing.
    #[test]
    fn nothing_on_a_channel_counts_before_the_hello() {
        let mut bytes = vec![];
        Frame::Message(b"hello").write(&mut bytes);
        let (typed, said) = on_channel(0, b"ls");
        // (the first byte is a zero for channel 256, too)
        let early = [&[0, 1, 0, 0][..], &typed[4..]].concat();
        assert_eq!(read(&[early, bytes, typed].concat(), &[300]), (vec![Said::Message(b"hello".into()), said.unwrap()], None));
    }

    /// Its frames are as the core wrote them, in their place, and between the pieces of a document that is on its way. Lines have
    /// none.
    #[test]
    fn a_terminals_frames_are_written_as_they_are() {
        let frame = |bytes: &[u8]| on_channel(0, bytes).0;
        let picture = frame(&[b'p'; 60_000]);
        for has_frames in [true, false] {
            let (mut outbox, mut writing, mut all) = (Outbox::default(), Writing::default(), vec![]);
            assert_eq!((outbox.frame(picture.clone()), outbox.send(Sending::Message(b"{}".into())), outbox.frame(frame(b"a"))), (Sent::Yes, Sent::Yes, Sent::Yes));
            let document = Sending::Stream(Channel::MIN, vec![b'd'; 3 * AT_ONCE].into());
            assert_eq!((outbox.send(document), outbox.frame(frame(b"echo"))), (Sent::Yes, Sent::Yes));
            while writing.fill(&mut outbox, has_frames) == Next::Nothing && !writing.waiting().is_empty() {
                all.extend_from_slice(writing.waiting());
                writing.went(writing.waiting().len());
            }
            if !has_frames {
                assert_eq!(all, b"{}\n");
                continue;
            }
            let (mut rest, mut order) = (&all[..], vec![]);
            while let Some((frame, length)) = Frame::split(rest, FRAME_BYTES_MAX).unwrap() {
                order.push(match frame {
                    Frame::Message(_) => "message",
                    Frame::Data { channel, bytes, .. } if channel == Channel::MIN => {
                        if bytes.is_empty() {
                            "?"
                        } else {
                            "document"
                        }
                    }
                    Frame::Data { bytes: b"echo", .. } => "echo",
                    Frame::Data { .. } => "terminal",
                    _ => "end",
                });
                rest = &rest[length..];
            }
            assert_eq!(order, ["terminal", "message", "terminal", "echo", "document", "document", "document", "end"]);
        }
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
