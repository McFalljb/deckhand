//! Whole messages out of any pieces, and never more held than was agreed.
#![cfg(unix)]

use std::collections::VecDeque;
use std::os::fd::{AsFd, BorrowedFd};
use std::rc::Rc;

use deckhand_os::framed::{Framed, Incoming, Outgoing, Unreadable};
use deckhand_os::sock;
use proptest::prelude::*;

const MOST: usize = 40_000;

/// A message here: its whole length as two bytes, then anything.
const HEADER: usize = 2;
fn measure(header: &[u8]) -> Result<usize, Unreadable> {
    Ok(usize::from(u16::from_le_bytes(header.try_into().unwrap())))
}
fn message(length: usize) -> Vec<u8> {
    let mut m = vec![length as u8; length];
    m[..2].copy_from_slice(&(length as u16).to_le_bytes());
    m
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Some messages have a token at their first byte. A read brings all tokens of its bytes, as Linux does.
    #[test]
    fn any_pieces_give_the_same_messages(lengths in prop::collection::vec((prop_oneof![2..40_usize, 2..=MOST], any::<bool>()), 0..12), pieces in prop::collection::vec(1..30_000_usize, 1..8)) {
        let sent: Vec<_> = lengths.iter().map(|(n, _)| message(*n)).collect();
        let stream = sent.concat();
        let begins = sent.iter().scan(0, |at, m| Some(std::mem::replace(at, *at + m.len())));
        let mut tokens: VecDeque<_> = begins.enumerate().filter(|(i, _)| lengths[*i].1).map(|(i, at)| (at, Rc::new(i))).collect();
        let alive: Vec<_> = tokens.iter().map(|(_, token)| Rc::downgrade(token)).collect();
        let (mut at, mut got) = (0, vec![]);
        let mut incoming = Incoming::new(HEADER, MOST);
        for piece in pieces.iter().cycle() {
            if let Some(m) = incoming.next(measure).unwrap() {
                prop_assert_eq!(m.descriptor, lengths[got.len()].1.then(|| Rc::new(got.len())), "its own, or none");
                got.push(m.bytes.to_vec());
            }
            prop_assert!(alive.iter().filter(|token| token.strong_count() > 0).count() <= tokens.len() + 1, "one waits at most");
            if at == stream.len() {
                break;
            }
            let room = incoming.room();
            let n = room.len().min(*piece).min(stream.len() - at);
            room[..n].copy_from_slice(&stream[at..at + n]);
            at += n;
            let along = std::iter::from_fn(|| tokens.pop_front_if(|(place, _)| *place < at)).map(|(_, token)| token).collect();
            prop_assert_eq!(incoming.came(n, along), Ok(()));
        }
        prop_assert_eq!(got, sent);
        prop_assert!(!incoming.is_partial());
    }

    /// Against a queue that couldn't be simpler.
    #[test]
    fn what_goes_out_is_what_was_added(steps in prop::collection::vec((any::<bool>(), 0..70_usize), 0..60)) {
        let (mut out, mut twin) = (Outgoing::new(100), VecDeque::new());
        for (i, (add, n)) in steps.into_iter().enumerate() {
            if add {
                let fits = twin.len() + n <= 100;
                prop_assert_eq!(out.add(&vec![i as u8; n]), fits);
                if fits {
                    twin.extend(vec![i as u8; n]);
                }
            } else {
                let n = n.min(twin.len());
                out.went(n);
                twin.drain(..n);
            }
            prop_assert_eq!(out.waiting(), twin.make_contiguous());
            prop_assert_eq!(out.room(), 100 - twin.len());
        }
    }
}

/// One read.
fn put(incoming: &mut Incoming<u8>, bytes: &[u8], along: &[u8]) -> Result<(), Unreadable> {
    incoming.room()[..bytes.len()].copy_from_slice(bytes);
    incoming.came(bytes.len(), along.to_vec())
}

#[test]
fn a_message_that_is_too_long_is_not_awaited() {
    let mut incoming = Incoming::new(HEADER, 100);
    put(&mut incoming, &[101, 0], &[]).unwrap();
    assert_eq!(incoming.next(measure), Err(Unreadable::TooLong), "its header is enough to know");
    let mut incoming = Incoming::new(HEADER, 100);
    put(&mut incoming, &[100, 0], &[]).unwrap();
    assert_eq!(incoming.next(measure), Ok(None));
    assert_eq!(incoming.room().len(), 98, "and no more than the message");
}

/// Nobody could tell what these are for.
#[test]
fn a_descriptor_in_the_wrong_place_is_the_end() {
    let end = Err(Unreadable::Descriptors);
    assert_eq!(put(&mut Incoming::new(HEADER, 100), &[9, 0], &[1, 2]), end, "two with one message");
    assert_eq!(put(&mut Incoming::new(HEADER, 100), &[], &[1]), end, "with nothing");
    for before in [&[9][..], &[9, 0], &[9, 0, 1, 1]] {
        let mut incoming = Incoming::new(HEADER, 100);
        for byte in before {
            assert_eq!(incoming.next(measure), Ok(None));
            put(&mut incoming, &[*byte], &[]).unwrap();
        }
        assert_eq!(incoming.next(measure), Ok(None));
        assert_eq!(put(&mut incoming, &[0], &[1]), end, "after {} bytes", before.len());
    }
}

#[test]
fn over_a_real_socket() {
    let (a, b) = sock::pair().unwrap();
    let (mut a, mut b) = (Framed::new(a, HEADER, MOST, 1 << 20).unwrap(), Framed::new(b, HEADER, MOST, 0).unwrap());
    let sent: Vec<_> = (0..20).map(|i| message(2 + i * 1999)).collect();
    assert!(sent.iter().all(|m| a.outgoing.add(m)));
    let mut got = vec![];
    while got.len() < sent.len() {
        a.flush().unwrap();
        b.fill().unwrap();
        while let Some(m) = b.next(measure).unwrap() {
            got.push(m.bytes.to_vec());
        }
    }
    assert_eq!(got, sent);
    assert!(a.flush().unwrap() && !b.is_partial());
    assert!(a.outgoing.add(&message(50)[..20]));
    a.flush().unwrap();
    drop(a);
    while b.fill().unwrap() > 0 {
        assert!(b.next(measure).unwrap().is_none());
    }
    assert!(b.is_partial(), "it was cut off");
}

/// A socket that came from elsewhere, and so waits by itself. (The time limit is only for this test's own end.)
#[test]
fn a_link_whose_reader_sleeps_holds_nobody_up() {
    let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
    let limit = std::time::Duration::from_secs(4);
    a.set_write_timeout(Some(limit)).unwrap();
    let mut a = Framed::new(a.into(), HEADER, MOST, 8 << 20).unwrap();
    assert!(a.outgoing.add(&vec![1; 8 << 20]));
    let start = std::time::Instant::now();
    assert!(!a.flush().unwrap());
    assert!(start.elapsed() < limit / 2, "{:?}", start.elapsed());
}

/// Real sockets, whose systems join what was sent in ways of their own. Each message gets the very descriptor that was
/// sent with it, or none, wherever the stream is cut, and whether or not it is read at the cut.
#[test]
fn a_descriptor_comes_with_its_own_message() {
    let files = [tempfile::tempfile().unwrap(), tempfile::tempfile().unwrap()];
    let identity = |fd: BorrowedFd<'_>| rustix::fs::fstat(fd).map(|s| (s.st_dev, s.st_ino)).unwrap();
    let cases: [&[Option<usize>]; 5] = [&[None, Some(0)], &[Some(0), None], &[Some(0), Some(1)], &[Some(0), None, Some(1)], &[None, Some(1), None, None, Some(0)]];
    for with in cases {
        let messages: Vec<_> = (0..with.len()).map(|i| message(HEADER + 5 * i)).collect(); // the first is only a header
        for cut in 0..messages.concat().len() {
            for read_at_the_cut in [true, false] {
                let (a, b) = sock::pair().unwrap();
                let mut b = Framed::new(b, HEADER, MOST, 0).unwrap();
                let mut got = vec![];
                let mut read_all = |b: &mut Framed| {
                    while b.fill().is_ok() {
                        while let Some(m) = b.next(measure).unwrap() {
                            got.push((m.bytes.to_vec(), m.descriptor.map(|fd| identity(fd.as_fd()))));
                        }
                    }
                };
                let mut begin = 0;
                for (m, with) in messages.iter().zip(with) {
                    let at = cut.checked_sub(begin).filter(|at| (1..m.len()).contains(at)).unwrap_or(m.len());
                    let fds: Vec<_> = with.iter().map(|i| files[*i].as_fd()).collect();
                    assert_eq!(sock::send(&a, &m[..at], &fds).unwrap(), at);
                    if read_at_the_cut && at < m.len() {
                        read_all(&mut b);
                    }
                    if at < m.len() {
                        sock::send(&a, &m[at..], &[]).unwrap();
                    }
                    begin += m.len();
                }
                read_all(&mut b);
                let sent: Vec<_> = messages.iter().cloned().zip(with.iter().map(|w| w.map(|i| identity(files[i].as_fd())))).collect();
                assert_eq!(got, sent, "{with:?} cut at {cut}, read there: {read_at_the_cut}");
            }
        }
    }
}

/// A message may hold a secret, also when it is half there: its bytes are never shown, only that they differ. And it can be
/// wiped where it was read.
#[test]
fn what_was_read_isnt_shown_and_can_be_wiped() {
    let with = |bytes: &[u8]| {
        let mut incoming = Incoming::<u8>::new(HEADER, 100);
        incoming.room()[..bytes.len()].copy_from_slice(bytes);
        incoming.came(bytes.len(), vec![]).unwrap();
        incoming
    };
    let shown = |bytes: &[u8]| format!("{:?}", with(bytes));
    assert!(!shown(&[201; HEADER]).contains("201"));
    assert_eq!(shown(&[7; 2]), shown(&[7; 2]));
    assert!(shown(&[7]) != shown(&[7, 7]) && shown(&[7, 7]) != shown(&[7, 8]));
    let mut incoming = with(&[7; HEADER]);
    incoming.next(|_| Ok::<_, Unreadable>(HEADER)).unwrap().unwrap();
    assert_eq!(format!("{incoming:?}"), shown(&[]), "one that was taken leaves no trace");
    assert!(incoming.memory().contains(&7));
    incoming.memory().fill(0);
    assert_eq!(incoming.memory(), [0; HEADER]);
}
