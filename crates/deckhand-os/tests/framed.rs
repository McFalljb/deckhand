//! Whole messages out of any pieces, and never more held than was agreed.
#![cfg(unix)]

use std::collections::VecDeque;
use std::io::Read;
use std::ops::Range;
use std::os::fd::AsFd;
use std::rc::{Rc, Weak};

use deckhand_os::framed::{Framed, Incoming, Outgoing, TooLong};
use deckhand_os::sock;
use proptest::prelude::*;

const MOST: usize = 40_000;

/// A message here: its whole length as two bytes, then anything.
fn measure(start: &[u8]) -> Result<Option<usize>, TooLong> {
    Ok(start.first_chunk().map(|n| usize::from(u16::from_le_bytes(*n))))
}
fn message(length: usize) -> Vec<u8> {
    let mut m = vec![length as u8; length];
    m[..2].copy_from_slice(&(length as u16).to_le_bytes());
    m
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(200))]

    /// Every other piece brings a token along, and each message that has a mark claims.
    #[test]
    fn any_pieces_give_the_same_messages(lengths in prop::collection::vec((prop_oneof![2..40_usize, 2..=MOST], any::<bool>()), 0..12), pieces in prop::collection::vec(1..30_000_usize, 1..8)) {
        let sent: Vec<_> = lengths.iter().map(|(n, _)| message(*n)).collect();
        let stream = sent.concat();
        let (mut at, mut got, mut began) = (0, vec![], 0);
        let mut reads: Vec<(Range<usize>, Weak<usize>)> = vec![];
        let mut incoming = Incoming::new(MOST);
        for piece in pieces.iter().cycle() {
            while let Some(m) = incoming.next(measure).unwrap().map(<[u8]>::to_vec) {
                if lengths[got.len()].1 {
                    // the read it began in, unless an earlier message of that read took it
                    let claimed: Vec<_> = incoming.claim().iter().map(|token: &Rc<usize>| **token).collect();
                    let read = reads.iter().position(|(range, _)| range.contains(&began)).unwrap();
                    let taken = got.iter().zip(&lengths).scan(0, |to, (m, (_, claims))| { *to += Vec::len(m); Some((*to - m.len(), *claims)) }).any(|(from, claims)| claims && reads[read].0.contains(&from));
                    prop_assert_eq!(claimed, if taken || pieces[read % pieces.len()] % 2 == 0 { vec![] } else { vec![read] });
                    prop_assert!(incoming.claim().is_empty(), "once");
                }
                began += m.len();
                got.push(m);
            }
            // what a message that is still coming may claim is there, and nothing else
            let kept: Vec<_> = reads.iter().filter(|(_, token)| token.strong_count() > 0).map(|(range, _)| range.contains(&began)).collect();
            prop_assert!(kept.is_empty() || kept == [true], "{kept:?}");
            if at == stream.len() {
                break;
            }
            let room = incoming.room();
            prop_assert!(!room.is_empty() && room.len() <= MOST + 16 * 1024);
            let n = room.len().min(*piece).min(stream.len() - at);
            room[..n].copy_from_slice(&stream[at..at + n]);
            let token = Rc::new(reads.len());
            reads.push((at..at + n, Rc::downgrade(&token)));
            at += n;
            incoming.came(n, if piece % 2 == 0 { vec![] } else { vec![token] });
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

#[test]
fn a_message_that_is_too_long_is_not_awaited() {
    let mut incoming = Incoming::<()>::new(100);
    let put = |incoming: &mut Incoming<()>, bytes: &[u8]| {
        incoming.room()[..bytes.len()].copy_from_slice(bytes);
        incoming.came(bytes.len(), vec![]);
    };
    put(&mut incoming, &[101, 0]);
    assert_eq!(incoming.next(measure), Err(TooLong), "two bytes are enough to know");
    // and one that never says how long it is
    let mut incoming = Incoming::<()>::new(100);
    put(&mut incoming, &[0; 99]);
    assert_eq!(incoming.next(|_| Ok::<_, TooLong>(None)), Ok(None));
    put(&mut incoming, &[0]);
    assert_eq!(incoming.next(|_| Ok::<_, TooLong>(None)), Err(TooLong));
}

#[test]
fn over_a_real_socket() {
    let (a, b) = sock::pair().unwrap();
    let (mut a, mut b) = (Framed::new(a, MOST, 1 << 20).unwrap(), Framed::new(b, MOST, 0).unwrap());
    let sent: Vec<_> = (0..20).map(|i| message(2 + i * 1999)).collect();
    assert!(sent.iter().all(|m| a.outgoing.add(m)));
    let mut got = vec![];
    while got.len() < sent.len() {
        a.flush().unwrap();
        b.fill().unwrap();
        while let Some(m) = b.next(measure).unwrap() {
            got.push(m.to_vec());
        }
    }
    assert_eq!(got, sent);
    assert!(a.flush().unwrap() && !b.is_partial());
    assert!(a.outgoing.add(&message(50)[..20]));
    a.flush().unwrap();
    drop(a);
    b.fill().unwrap();
    assert_eq!(b.next(measure), Ok(None));
    assert_eq!(b.fill().unwrap(), 0);
    assert!(b.is_partial(), "it was cut off");
}

/// A socket that came from elsewhere, and so waits by itself. (The time limit is only for this test's own end.)
#[test]
fn a_link_whose_reader_sleeps_holds_nobody_up() {
    let (a, _b) = std::os::unix::net::UnixStream::pair().unwrap();
    let limit = std::time::Duration::from_secs(4);
    a.set_write_timeout(Some(limit)).unwrap();
    let mut a = Framed::new(a.into(), MOST, 8 << 20).unwrap();
    assert!(a.outgoing.add(&vec![1; 8 << 20]));
    let start = std::time::Instant::now();
    assert!(!a.flush().unwrap());
    assert!(start.elapsed() < limit / 2, "{:?}", start.elapsed());
}

/// A message of 30 bytes with a descriptor at its first one, cut at every place, with a message before and after it.
/// Whoever handles it can take the descriptor however it came; if nobody does, it is closed.
#[test]
fn a_descriptor_waits_for_the_whole_message() {
    for cut in 1..30 {
        for taken in [true, false] {
            let (a, b) = sock::pair().unwrap();
            let mut b = Framed::new(b, MOST, 0).unwrap();
            let (mut reader, writer) = std::io::pipe().unwrap();
            let (with, other) = (message(30), message(9));
            assert_eq!(sock::send(&a, &other, &[]).unwrap(), 9);
            assert_eq!(sock::send(&a, &with[..cut], &[writer.as_fd()]).unwrap(), cut);
            drop(writer);
            let mut got = vec![];
            let mut read_all = |b: &mut Framed| {
                while b.fill().is_ok() {
                    while let Some(length) = b.next(measure).unwrap().map(<[u8]>::len) {
                        let fds = if length == 30 && taken { b.claim() } else { vec![] };
                        got.push((length, fds));
                    }
                }
            };
            read_all(&mut b);
            sock::send(&a, &with[cut..], &[]).unwrap();
            read_all(&mut b);
            sock::send(&a, &other, &[]).unwrap();
            read_all(&mut b);
            assert_eq!(got.iter().map(|(length, fds)| (*length, fds.len())).collect::<Vec<_>>(), [(9, 0), (30, usize::from(taken)), (9, 0)], "cut at {cut}");
            let [_, (_, fds), _] = &mut got[..] else { panic!() };
            if let Some(fd) = fds.pop() {
                rustix::io::write(&fd, b"through").unwrap();
            }
            // nobody has it any more: this end is seen, though the link is still open
            let mut text = String::new();
            reader.read_to_string(&mut text).unwrap();
            assert_eq!(text, if taken { "through" } else { "" }, "cut at {cut}");
        }
    }
}
