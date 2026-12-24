//! What happened, for whoever listens: in its order, and as much of it as there is room for.

use std::collections::VecDeque;

use deckhand_protocol::message::{Event, EventPlace, EventsSubscribe, Missed, write};

/// So many wait here, or so many bytes of them. The core keeps as many for whoever missed some.
const WAIT_MAX: usize = 1024;
const WAIT_BYTES_MAX: usize = 4 << 20;

#[derive(Debug, Clone, PartialEq)]
pub enum Heard {
    Event(Box<Event>),
    /// Something happened before the next one, and nobody can say any more what it was. How everything is now, the core says
    /// (`state.get`).
    Missed,
}

#[derive(Default)]
pub(crate) struct Events {
    /// What this client asked for. A plugin is told of its own things without that.
    asked: Option<EventsSubscribe>,
    has_own: bool,
    waits: VecDeque<(Heard, usize)>,
    bytes: usize,
    /// Of the last one that was taken in, or is known to be gone.
    last: Option<EventPlace>,
    /// There was no room. What has come since is dropped, and asked for again.
    is_behind: bool,
}

impl Events {
    pub fn new(has_own: bool) -> Self {
        Self { has_own, ..Self::default() }
    }
    pub fn ask(&mut self, what: EventsSubscribe) {
        self.last = what.since.or(self.last);
        self.asked = Some(what);
    }

    pub fn came(&mut self, event: Event) {
        // (one that came before is among those that are asked for again)
        let is_old = self.last.is_some_and(|last| last.epoch == event.place.epoch && event.place.seq <= last.seq);
        let (place, bytes) = (event.place, if is_old || self.is_behind { 0 } else { write(&event).len() });
        if !is_old && self.has_room() {
            self.put(Heard::Event(Box::new(event)), bytes);
            self.last = Some(place);
        }
    }
    pub fn missed(&mut self, missed: &Missed) {
        if self.has_room() {
            self.put(Heard::Missed, 0);
            self.last = Some(missed.to);
        }
    }
    fn has_room(&mut self) -> bool {
        self.is_behind |= self.waits.len() >= WAIT_MAX || self.bytes >= WAIT_BYTES_MAX;
        !self.is_behind
    }
    fn put(&mut self, heard: Heard, bytes: usize) {
        self.bytes += bytes;
        self.waits.push_back((heard, bytes));
        assert!(self.waits.len() <= WAIT_MAX, "there was room");
    }
    pub fn take(&mut self) -> Option<Heard> {
        let (heard, bytes) = self.waits.pop_front()?;
        self.bytes -= bytes;
        Some(heard)
    }

    /// Everything that is here was given out, and there is more.
    pub fn is_behind(&self) -> bool {
        self.is_behind && self.waits.is_empty()
    }
    /// What to ask the core for, from the last one on: on a new link, or once there is room again. It is asked once.
    pub fn again(&mut self) -> Option<EventsSubscribe> {
        let listens = self.asked.is_some() || self.has_own;
        self.is_behind = false;
        if !listens {
            return None;
        }
        if self.last.is_none() && self.waits.is_empty() {
            // (whether anything happened while the link was gone, nobody can say)
            self.put(Heard::Missed, 0);
        }
        // Whoever listens for nothing is still told of its own.
        let nothing = || EventsSubscribe { only: Some(vec![]), session: None, project: None, harness: None, since: None };
        Some(EventsSubscribe { since: self.last, ..self.asked.clone().unwrap_or_else(nothing) })
    }
}

#[cfg(test)]
mod tests {
    use deckhand_protocol::{
        message::{Happened, Tick},
        number::Count,
        text::Wall,
    };
    use proptest::prelude::*;

    use super::*;

    fn place(epoch: u32, seq: u64) -> EventPlace {
        EventPlace { epoch: epoch.into(), seq: Count::new(seq).unwrap() }
    }
    fn event(epoch: u32, seq: u64) -> Event {
        Event { place: place(epoch, seq), at: Wall::at(0), what: Happened::Tick(Tick {}) }
    }
    fn listens() -> EventsSubscribe {
        EventsSubscribe { only: None, session: None, project: None, harness: None, since: None }
    }
    fn seq(heard: &Heard) -> Option<u64> {
        if let Heard::Event(event) = heard { Some(event.place.seq.get()) } else { None }
    }

    /// Links are lost, and whoever listens is slow now and then. A core that has them all gives them again.
    #[derive(Debug, Clone)]
    enum Now {
        Happens(usize),
        IsRead(usize),
        LinkIsLost,
    }
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(64))]
        #[test]
        fn each_is_heard_once_and_in_its_order(all in prop::collection::vec(prop_oneof![(0..1500usize).prop_map(Now::Happens), (0..1500usize).prop_map(Now::IsRead), Just(Now::LinkIsLost)], 1..12)) {
            let mut events = Events::default();
            events.ask(EventsSubscribe { since: Some(place(1, 0)), ..listens() });
            let (mut happened, mut heard) = (0, vec![]);
            let tell = |events: &mut Events, since: u64, to: u64| (since + 1..=to).for_each(|seq| events.came(event(1, seq)));
            for now in all.into_iter().chain([Now::IsRead(usize::MAX)]) {
                match now {
                    Now::Happens(more) => {
                        tell(&mut events, happened, happened + more as u64);
                        happened += more as u64;
                    }
                    Now::LinkIsLost => {
                        let since = events.again().unwrap().since.unwrap();
                        // (it begins one too early: that one was heard)
                        tell(&mut events, since.seq.get().saturating_sub(1), happened);
                    }
                    Now::IsRead(most) => {
                        for _ in 0..most {
                            if events.is_behind() {
                                let since = events.again().unwrap().since.unwrap();
                                tell(&mut events, since.seq.get(), happened);
                            }
                            let Some(it) = events.take() else { break };
                            heard.push(seq(&it).expect("none is gone"));
                        }
                    }
                }
                prop_assert!(events.waits.len() <= WAIT_MAX);
            }
            prop_assert_eq!(heard, (1..=happened).collect::<Vec<_>>());
        }
    }

    #[test]
    fn whoever_missed_some_is_told_once() {
        let mut events = Events::default();
        assert_eq!(events.again(), None, "nobody listens");
        events.ask(listens());
        assert_eq!((events.again().unwrap().since, events.take(), events.take()), (None, Some(Heard::Missed), None), "there was no place yet to ask from");
        events.came(event(1, 5));
        events.missed(&Missed { since: place(1, 5), to: place(2, 3) });
        events.came(event(2, 4));
        assert_eq!(events.again().unwrap().since, Some(place(2, 4)));
        assert_eq!(std::iter::from_fn(|| events.take()).map(|it| seq(&it)).collect::<Vec<_>>(), [Some(5), None, Some(4)]);
    }

    /// Its actions, and what its programs did: it is told of them without having asked.
    #[test]
    fn a_plugin_misses_nothing_of_its_own() {
        let mut events = Events::new(true);
        events.came(event(1, 7));
        let again = events.again().unwrap();
        assert_eq!((again.only, again.since), (Some(vec![]), Some(place(1, 7))));
    }

    #[test]
    fn large_ones_take_more_room() {
        let mut events = Events::default();
        let title = deckhand_protocol::text::Line::cleaned(&"x".repeat(500));
        for seq in 1..=(WAIT_MAX as u64) {
            events.bytes += 8 << 10; // (as if each had an output beside it)
            let what = Happened::NoticePosted(deckhand_protocol::message::NoticePosted {
                kind: deckhand_protocol::command::desk::NoticeKind::Job,
                title: title.clone(),
                summary: None,
                session: None,
                tab: None,
            });
            events.came(Event { what, ..event(1, seq) });
        }
        assert!(events.is_behind && events.waits.len() < WAIT_MAX / 2, "{}", events.waits.len());
    }
}
