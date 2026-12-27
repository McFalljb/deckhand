//! What happened, for whoever listens: in its order, and as much of it as there is room for.

use std::{
    collections::{BTreeMap, VecDeque},
    mem,
};

use deckhand_protocol::{
    message::{Event, EventPlace, EventsSubscribe, Missed, write},
    number::Count,
};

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
    /// What came since the core was asked for all after `last`, until it has answered `ping`: only then is all of it here. What
    /// happened before the core read the question comes first, and once more in its place. (The ping stands behind the question:
    /// between two messages of one client the core reads those of others.)
    held: BTreeMap<Count, (Event, usize)>,
    ping: Option<u32>,
    /// Of both.
    bytes: usize,
    /// Of the last one that waits or was given out, or is known to be gone.
    last: Option<EventPlace>,
    /// There was no room for this one. It and all later ones are asked for again.
    cut: Option<Count>,
    /// Of the last one that came, also if there was no room for it.
    newest: Option<EventPlace>,
    /// What comes now is told to nobody (`forget`).
    forgets: bool,
}

impl Events {
    pub fn new(has_own: bool) -> Self {
        Self { has_own, ..Self::default() }
    }
    /// `ping`: the one that stands behind it.
    pub fn ask(&mut self, what: EventsSubscribe, ping: u32) {
        if let Some(since) = what.since {
            // (those that wait here come again)
            *self = Self { has_own: self.has_own, last: Some(since), ping: Some(ping), ..Self::default() };
        }
        self.asked = Some(what);
    }

    /// Whatever happened until `remember` is told to nobody: what is here, what comes meanwhile, and what there was no room for.
    pub fn forget(&mut self) {
        *self = Self { asked: self.asked.take(), has_own: self.has_own, last: self.newest.or(self.last), newest: self.newest, forgets: true, ..Self::default() };
    }
    pub fn remember(&mut self) {
        self.forget();
        self.forgets = false;
    }

    pub fn came(&mut self, event: Event) {
        let seq = event.place.seq;
        self.is_there(event.place);
        if self.forgets || self.is_old(event.place) || self.cut.is_some_and(|cut| seq >= cut) {
            return;
        }
        let bytes = write(&event).len();
        self.bytes += bytes;
        if let Some((_, twice)) = self.held.insert(seq, (event, bytes)) {
            self.bytes -= twice;
        }
        // The latest have to go, whichever came last. (One alone may be as large as it is.)
        while let Some((seq, (_, bytes))) = self.held.last_key_value().map(|(seq, it)| (*seq, it))
            && (self.waits.len() + self.held.len() > WAIT_MAX || self.bytes - bytes >= WAIT_BYTES_MAX)
        {
            self.bytes -= bytes;
            self.held.pop_last();
            self.cut = Some(seq);
        }
        if self.ping.is_none() {
            self.give();
        }
    }
    fn is_there(&mut self, place: EventPlace) {
        if self.newest.is_none_or(|newest| newest.epoch != place.epoch || newest.seq < place.seq) {
            self.newest = Some(place);
        }
    }
    /// This one, and all before it, is known. (It can still come: in the answer to an earlier question.)
    fn is_old(&self, place: EventPlace) -> bool {
        self.last.is_some_and(|last| last.epoch == place.epoch && place.seq <= last.seq)
    }
    /// Nobody can say any more what came before `to`, and so before all that is here.
    pub fn missed(&mut self, missed: &Missed) {
        self.is_there(missed.to);
        if self.forgets || self.is_old(missed.to) {
            return;
        }
        self.drop_held();
        if self.waits.len() < WAIT_MAX {
            self.waits.push_back((Heard::Missed, 0));
            self.last = Some(missed.to);
        } else {
            self.cut = Some(Count::default());
        }
    }
    pub fn pong(&mut self, ping: u32) {
        if self.ping == Some(ping) {
            self.ping = None;
            self.give();
        }
    }
    fn give(&mut self) {
        for (event, bytes) in mem::take(&mut self.held).into_values() {
            self.last = Some(event.place);
            self.waits.push_back((Heard::Event(Box::new(event)), bytes));
        }
        assert!(self.waits.len() <= WAIT_MAX, "there was room");
    }
    fn drop_held(&mut self) {
        self.bytes -= mem::take(&mut self.held).into_values().map(|(_, bytes)| bytes).sum::<usize>();
    }
    pub fn take(&mut self) -> Option<Heard> {
        let (heard, bytes) = self.waits.pop_front()?;
        self.bytes -= bytes;
        Some(heard)
    }

    /// Everything that is here was given out, and there is more.
    pub fn is_behind(&self) -> bool {
        self.cut.is_some() && self.waits.is_empty() && self.ping.is_none()
    }
    /// What to ask the core for, from the last one on: on a new link, or once there is room again. It is asked once. `ping`: the
    /// one that stands behind it.
    pub fn again(&mut self, ping: u32) -> Option<EventsSubscribe> {
        self.drop_held();
        self.cut = None;
        if self.asked.is_none() && !self.has_own {
            return None;
        }
        if self.last.is_none() && self.waits.is_empty() {
            // (whether anything happened while the link was gone, nobody can say)
            self.waits.push_back((Heard::Missed, 0));
        }
        self.ping = self.last.map(|_| ping);
        // Whoever listens for nothing is still told of its own.
        let nothing = || EventsSubscribe { only: Some(vec![]), session: None, project: None, harness: None, since: None };
        Some(EventsSubscribe { since: self.last, ..self.asked.clone().unwrap_or_else(nothing) })
    }
}

#[cfg(test)]
mod tests {
    use deckhand_protocol::{
        message::{Happened, Tick},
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

    /// A core as it answers `events.subscribe`. It keeps as many as the real one.
    #[derive(Default)]
    struct Core {
        happened: u64,
    }
    impl Core {
        const KEPT: u64 = 1024;
        fn happens(&mut self, events: &mut Events, more: u64) {
            for _ in 0..more {
                self.happened += 1;
                events.came(event(1, self.happened));
            }
        }
        /// It is asked on a link that has listened already, or for a plugin. So `before` more are told before it has read that,
        /// and `after` more before it has read the ping.
        fn answers(&mut self, events: &mut Events, before: u64, after: u64, ping: u32) {
            let since = events.again(ping).unwrap().since.unwrap().seq.get();
            self.says_from(events, since, before);
            self.happens(events, after);
        }
        fn says_from(&mut self, events: &mut Events, since: u64, before: u64) {
            self.happens(events, before);
            let gone = self.happened.saturating_sub(Self::KEPT);
            if since < gone {
                events.missed(&Missed { since: place(1, since), to: place(1, gone) });
            }
            (since.max(gone) + 1..=self.happened).for_each(|seq| events.came(event(1, seq)));
        }
    }
    /// Links are lost, also in the middle of an answer, and whoever listens is slow now and then.
    #[derive(Debug, Clone)]
    enum Now {
        Happens(u64),
        IsRead(usize),
        LinkIsLost {
            before: u64,
            after: u64,
            once_more: bool,
        },
        /// The link is lost, and whoever listens says anew from where: it knows so many more by now, from somebody else.
        KnowsMore {
            more: u64,
            before: u64,
        },
        /// Whoever listens wants none of what happened until now, and more happens before the core has read that. Maybe it was just
        /// asked for some of it.
        Forgets {
            before: u64,
            was_asked: bool,
        },
    }
    fn now() -> impl Strategy<Value = Now> {
        let few = || prop_oneof![3 => 0..4u64, 1 => 0..1500u64];
        prop_oneof![
            2 => (0..1500u64).prop_map(Now::Happens),
            2 => (0..1500usize).prop_map(Now::IsRead),
            1 => (few(), few(), any::<bool>()).prop_map(|(before, after, once_more)| Now::LinkIsLost { before, after, once_more }),
            1 => (few(), few()).prop_map(|(more, before)| Now::KnowsMore { more, before }),
            1 => (few(), any::<bool>()).prop_map(|(before, was_asked)| Now::Forgets { before, was_asked }),
        ]
    }
    /// So many cases by day. A long test says more with `PROPTEST_CASES`.
    fn by_day(few: u32) -> u32 {
        match ProptestConfig::default().cases {
            256 => few,
            many => many,
        }
    }
    #[test]
    #[ignore = "the same for long: many more histories"]
    fn each_at_length() {
        let done = std::process::Command::new(std::env::current_exe().unwrap()).arg("events::tests::").env("PROPTEST_CASES", "2000").status().unwrap();
        assert!(done.success(), "{done}");
    }
    proptest! {
        #![proptest_config(ProptestConfig::with_cases(by_day(32)))]
        #[test]
        fn each_is_heard_once_and_in_its_order_or_said_to_be_missed(all in prop::collection::vec(now(), 1..12), late in (0..4u64, 0..4u64)) {
            let (mut events, mut core) = (Events::default(), Core::default());
            events.ask(EventsSubscribe { since: Some(place(1, 0)), ..listens() }, 1);
            events.pong(1);
            // (`gone`: the last thing that was read is that some are)
            let (mut ping, mut last, mut gone) = (1, 0, false);
            for now in all.into_iter().chain([Now::IsRead(usize::MAX)]) {
                match now {
                    Now::Happens(more) => core.happens(&mut events, more),
                    Now::LinkIsLost { before, after, once_more } => {
                        for _ in 0..=u32::from(once_more) {
                            ping += 1;
                            core.answers(&mut events, before, after, ping);
                        }
                        events.pong(ping);
                    }
                    Now::KnowsMore { more, before } => {
                        // (both questions are asked before the first one is answered)
                        let from = events.again(ping + 1).unwrap().since.unwrap().seq.get();
                        (last, gone) = ((last + more).min(core.happened), false);
                        events.ask(EventsSubscribe { since: Some(place(1, last)), ..listens() }, ping + 2);
                        core.says_from(&mut events, from, before);
                        events.pong(ping + 1);
                        core.says_from(&mut events, last, 0);
                        ping += 2;
                        events.pong(ping);
                    }
                    Now::Forgets { before, was_asked } => {
                        ping += 1;
                        let from = was_asked.then(|| events.again(ping).unwrap().since.unwrap().seq.get());
                        events.forget();
                        match from {
                            Some(from) => core.says_from(&mut events, from, before),
                            None => core.happens(&mut events, before),
                        }
                        events.pong(ping);
                        events.remember();
                        prop_assert_eq!(events.take(), None);
                        prop_assert!(!events.is_behind(), "nobody asks for it again");
                        (last, gone) = (core.happened, false);
                    }
                    Now::IsRead(most) => {
                        for _ in 0..most {
                            if events.is_behind() {
                                ping += 1;
                                core.answers(&mut events, late.0, late.1, ping);
                                events.pong(ping);
                            }
                            let Some(it) = events.take() else { break };
                            match seq(&it) {
                                None => gone = true,
                                Some(seq) => {
                                    prop_assert!(if gone { seq > last } else { seq == last + 1 }, "{} after {}, and that some are gone was said: {}", seq, last, gone);
                                    (last, gone) = (seq, false);
                                }
                            }
                        }
                    }
                }
                prop_assert!(events.waits.len() + events.held.len() <= WAIT_MAX);
                prop_assert_eq!(events.bytes, events.waits.iter().map(|it| it.1).chain(events.held.values().map(|it| it.1)).sum::<usize>());
            }
            // (what is said to be missed can be the last thing of all)
            prop_assert_eq!(if gone { events.last.unwrap().seq.get() } else { last }, core.happened);
        }
    }

    /// A small one that comes later doesn't slip in behind a large one that had to go.
    #[test]
    fn those_without_room_are_the_latest() {
        let mut events = Events::default();
        events.ask(EventsSubscribe { since: Some(place(1, 0)), ..listens() }, 1);
        events.bytes += WAIT_BYTES_MAX - 1; // (as if something large waited)
        for seq in [4, 1, 2, 3, 4] {
            events.came(event(1, seq));
        }
        events.bytes -= WAIT_BYTES_MAX - 1;
        events.came(event(1, 3));
        events.pong(1);
        assert_eq!(std::iter::from_fn(|| events.take()).map(|it| seq(&it)).collect::<Vec<_>>(), [Some(1)]);
        assert!(events.is_behind());
        assert_eq!(events.again(2).unwrap().since, Some(place(1, 1)));
    }

    #[test]
    fn whoever_missed_some_is_told_once() {
        let mut events = Events::default();
        assert_eq!(events.again(1), None, "nobody listens");
        events.ask(listens(), 1);
        assert_eq!((events.again(1).unwrap().since, events.take(), events.take()), (None, Some(Heard::Missed), None), "there was no place yet to ask from");
        events.came(event(1, 5));
        events.missed(&Missed { since: place(1, 5), to: place(2, 3) });
        events.came(event(2, 4));
        assert_eq!(events.again(2).unwrap().since, Some(place(2, 4)));
        assert_eq!(std::iter::from_fn(|| events.take()).map(|it| seq(&it)).collect::<Vec<_>>(), [Some(5), None, Some(4)]);
    }

    /// The link was lost at 1, so the core is asked for all since. But whoever listens knows 3 by now, and asks from there.
    #[test]
    fn the_answer_to_an_earlier_question_takes_nobody_back() {
        let mut events = Events::default();
        events.ask(EventsSubscribe { since: Some(place(1, 1)), ..listens() }, 1);
        events.pong(1);
        assert_eq!(events.again(2).unwrap().since, Some(place(1, 1)));
        events.ask(EventsSubscribe { since: Some(place(1, 3)), ..listens() }, 3);
        events.missed(&Missed { since: place(1, 1), to: place(1, 2) });
        [3, 4].into_iter().for_each(|seq| events.came(event(1, seq)));
        events.pong(2);
        assert_eq!(events.take(), None, "that was for the earlier question");
        events.came(event(1, 4));
        events.pong(3);
        assert_eq!(std::iter::from_fn(|| events.take()).map(|it| seq(&it)).collect::<Vec<_>>(), [Some(4)]);
    }

    /// Its actions, and what its programs did: it is told of them without having asked.
    #[test]
    fn a_plugin_misses_nothing_of_its_own() {
        let mut events = Events::new(true);
        events.came(event(1, 7));
        let again = events.again(1).unwrap();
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
        assert!(events.cut.is_some() && events.waits.len() < WAIT_MAX / 2, "{}", events.waits.len());
    }
}
