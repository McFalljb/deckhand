//! The session holder's link, and the programs that it starts for a script (`deckhand_core::probe`): the holder loses frames
//! with its link, turns a start away, fails, or is gone and another one has come. What becomes of them in a domain is `launch`'s.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_core::{
    engine::testing::{self, Ends, What as Left, holder::Asked},
    launch,
    probe::{self, AGENT, a_script},
};
use deckhand_holder_wire::{ChildKey, message::Code, record};
use deckhand_protocol::{error::ErrorCode, policy::Level};
use serde_json::Value;

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::Run,
};

#[derive(Default)]
pub struct Children {
    /// What each request's program is called.
    names: BTreeMap<usize, String>,
    /// Which store it is: another one after somebody has put an older one back.
    store: Option<Value>,
    /// What ran then, and that one lacks.
    lost: BTreeSet<ChildKey>,
}
impl Lane for Children {
    const STEPS: &[Step<Self>] = &[
        ("asks", 12, Self::asks),
        ("killed", 1, Self::killed),
        ("attaches", 6, Self::attaches),
        ("cut", 2, Self::cut),
        ("dies", 1, Self::dies),
        ("full", 1, Self::full),
        ("reads", 10, Self::reads),
        ("starts", 8, Self::starts),
        ("fails", 1, Self::fails),
        ("turns_away", 1, Self::turns_away),
        ("ends", 3, Self::ends),
        ("closes", 5, Self::closes),
    ];
    const SOMETIMES: &[&str] = &["killed at a frame for the holder", "a start never came there", "the holder was gone", "nobody wants a program that isn't known yet"];

    /// The core ends a program that the holder ran once: whatever became of the holder, nobody else's is ended.
    fn claims(&mut self, run: &Run, left: &Left) -> bool {
        run.desk.there.0.borrow().holder.ran.iter().any(|it| *left == Left::Job(format!("End({:?})", it.id())))
    }
    /// No program runs of which nothing is written down.
    fn always(&mut self, run: &mut Run) {
        let written: BTreeSet<_> = ["starts", "to_end"].iter().flat_map(|table| run.rows(table).into_keys()).collect();
        let running: Vec<_> = run.desk.there.0.borrow().holder.ran.iter().filter(|it| it.runs).map(|it| it.key).collect();
        let mut unwritten = running.into_iter().filter(|child| !written.contains(&child.get().to_string()));
        let store = run.rows("store").into_values().next().map(|row| row["epoch"].clone());
        if store != self.store {
            self.store = store;
            self.lost = unwritten.collect();
        } else if let Some(child) = unwritten.find(|child| !self.lost.contains(child)) {
            panic!("a program runs of which nothing is written down: {child:?}");
        }
    }
    fn heals(&mut self, run: &mut Run) {
        run.desk.there.0.borrow_mut().holder.full = false;
        while run.desk.there.0.borrow().holder.linked && self.reads(run, &mut Dice(0)).is_some() {}
        while self.starts(run, &mut Dice(0)).is_some() {}
        run.look();
        self.attaches(run, &mut Dice(0));
    }
    /// Whoever is told that it never ran is told the truth, and each program was asked for.
    fn at_rest(&mut self, run: &mut Run) {
        let ran: Vec<_> = run.desk.there.0.borrow().holder.ran.iter().map(|it| it.launch.argv.last().expect("a program").clone()).collect();
        for (n, name) in &self.names {
            // (whoever said no themselves doesn't send it again)
            let never_ran = run.judge.book[*n].refused().is_some_and(|code| !matches!(code, ErrorCode::Interrupted | ErrorCode::Cancelled | ErrorCode::Declined));
            assert!(!never_ran || !ran.contains(name), "{} never ran, they say, and the holder ran it", run.judge.book[*n]);
        }
        assert!(ran.iter().all(|name| self.names.values().any(|asked| asked == name)), "the holder ran a program that nobody asked for: {ran:?}");
    }
}
impl Children {
    fn is_linked(run: &Run) -> bool {
        run.desk.there.0.borrow().holder.linked
    }
    /// What each core has to hear before it starts anything, and that this agent may be started.
    fn may_start(run: &mut Run) {
        run.does(|cx| launch::users_environment(cx, [].into()));
        run.does(|cx| testing::may(cx, AGENT, Level::Free, None));
    }
    fn asks(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        Self::may_start(run);
        self.asks_for_one(run, dice)
    }
    fn asks_for_one(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (who, n) = (run.somebody(dice)?, run.next_request());
        let name = format!("child.{}", n + 1);
        let asked = run.asks(who, a_script(&format!("start {name}")), vec![Does::runs(name.clone())]);
        // (what it says of a start that the holder didn't do)
        asked.in_own_words([ErrorCode::Busy, ErrorCode::QueueFull, ErrorCode::NotFound, ErrorCode::Interrupted]);
        asked.because(ErrorCode::Timeout);
        // (a full disk doesn't let its agent be given anything, and an older store hasn't got it)
        asked.because(ErrorCode::GivenLess);
        self.names.insert(n, name);
        Some(())
    }
    /// The core ends while it tells the holder, or about then.
    fn killed(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.somebody(dice).filter(|_| Self::is_linked(run))?;
        Self::may_start(run);
        run.dies(Ends::Killed, dice.below(6), dice.below(2) == 0);
        self.asks_for_one(run, dice)
    }
    fn attaches(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        (!Self::is_linked(run)).then(|| run.desk.attaches())
    }
    /// Of what was on its way, some arrives.
    fn cut(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let unread = run.desk.there.0.borrow().holder.unread();
        if !Self::is_linked(run) {
            return None;
        }
        if unread > 0 {
            run.reached("a start never came there");
        }
        run.desk.cuts(dice.below(1 + unread as u64) as usize);
        Some(())
    }
    /// It ends with all that it has. The next one is another.
    fn dies(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if Self::is_linked(run) {
            run.desk.cuts(0);
        }
        run.desk.there.0.borrow_mut().holder.dies();
        run.reached("the holder was gone");
        Some(())
    }
    fn full(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if !Self::is_linked(run) {
            return None;
        }
        let was_full = std::mem::replace(&mut run.desk.there.0.borrow_mut().holder.full, true);
        if was_full {
            run.desk.there.0.borrow_mut().holder.full = false;
            run.desk.turn(deckhand_core::engine::Event::Holder(deckhand_core::engine::io::FromHolder::Room));
        }
        Some(())
    }
    fn reads(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        if run.desk.there.0.borrow().holder.unread() == 0 {
            return None;
        }
        run.desk.holder(|holder| holder.reads().expect("there is one"));
        Some(())
    }
    fn starts(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let key = dice.one_of(run.desk.there.0.borrow().holder.starting())?;
        run.holder_says(|holder| holder.starts(key));
        Some(())
    }
    fn fails(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let key = dice.one_of(run.desk.there.0.borrow().holder.starting())?;
        run.holder_says(|holder| holder.fails(key, record::Step::Program, 2));
        Some(())
    }
    fn turns_away(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let is_a_start = matches!(run.desk.there.0.borrow().holder.on_its_way().first(), Some(Asked::Spawn(_)));
        if !is_a_start {
            return None;
        }
        run.holder_says(|holder| holder.turns_away(Code::NoRoom));
        Some(())
    }
    fn ends(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let key = dice.one_of(run.desk.there.0.borrow().holder.running())?;
        let code = (dice.below(4) != 0).then_some(0);
        run.holder_says(|holder| holder.ends(key, code));
        Some(())
    }
    /// Its tab closes, however far its start is.
    fn closes(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let row = dice.one_of(run.rows("probe").into_keys().filter(|row| row.contains("child.")))?;
        let row: String = serde_json::from_str(&row).expect("a name");
        let was: ChildKey = ChildKey::new(run.rows("probe")[&crate::lane::json(&row)].as_str()?.parse().ok()?)?;
        if run.desk.there.0.borrow().holder.starting().contains(&was) {
            run.reached("nobody wants a program that isn't known yet");
        }
        run.does(|cx| _ = probe::closes(cx, &row));
        Some(())
    }
}
