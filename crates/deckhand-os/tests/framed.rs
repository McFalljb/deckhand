//! Whole messages out of any pieces, and never more held than was agreed.
#![cfg(unix)]

use std::collections::VecDeque;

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

    #[test]
    fn any_pieces_give_the_same_messages(lengths in prop::collection::vec(prop_oneof![2..40_usize, 2..=MOST], 0..12), pieces in prop::collection::vec(1..30_000_usize, 1..8)) {
        let sent: Vec<_> = lengths.into_iter().map(message).collect();
        let stream = sent.concat();
        let (mut rest, mut got) = (&stream[..], vec![]);
        let mut incoming = Incoming::new(MOST);
        for piece in pieces.iter().cycle() {
            while let Some(m) = incoming.next(measure).unwrap() {
                got.push(m.to_vec());
            }
            if rest.is_empty() {
                break;
            }
            let room = incoming.room();
            prop_assert!(!room.is_empty() && room.len() <= MOST + 16 * 1024);
            let n = room.len().min(*piece).min(rest.len());
            room[..n].copy_from_slice(&rest[..n]);
            rest = &rest[n..];
            incoming.came(n);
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
    let mut incoming = Incoming::new(100);
    let put = |incoming: &mut Incoming, bytes: &[u8]| {
        incoming.room()[..bytes.len()].copy_from_slice(bytes);
        incoming.came(bytes.len());
    };
    put(&mut incoming, &[101, 0]);
    assert_eq!(incoming.next(measure), Err(TooLong), "two bytes are enough to know");
    // and one that never says how long it is
    let mut incoming = Incoming::new(100);
    put(&mut incoming, &[0; 99]);
    assert_eq!(incoming.next(|_| Ok::<_, TooLong>(None)), Ok(None));
    put(&mut incoming, &[0]);
    assert_eq!(incoming.next(|_| Ok::<_, TooLong>(None)), Err(TooLong));
}

#[test]
fn over_a_real_socket() {
    let (a, b) = sock::pair().unwrap();
    let (mut a, mut b) = (Framed::new(a, MOST, 1 << 20), Framed::new(b, MOST, 0));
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
    assert_eq!(b.fill().unwrap().bytes, 0);
    assert!(b.is_partial(), "it was cut off");
}
