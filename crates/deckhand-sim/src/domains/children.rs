//! The session holder's link, and the programs that it starts for a script (`deckhand_core::probe`): the holder loses frames
//! with its link, turns a start away, fails, or is gone and another one has come. What becomes of them in a domain is `launch`'s.

use std::collections::BTreeMap;

use deckhand_core::{
    engine::testing::{self, Ends, What, holder::Asked},
    launch,
    probe::{AGENT, a_script},
};
use deckhand_holder_wire::{message::Code, record};
use deckhand_protocol::{error::ErrorCode, policy::Level};

use crate::{
    book::End,
    lane::{Dice, Did, Does, Lane, Step},
    run::Run,
};

#[derive(Default)]
pub struct Children {
    /// What each request's program is called.
    names: BTreeMap<usize, String>,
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
    ];
    const SOMETIMES: &[&str] = &["killed at a frame for the holder", "a start never came there", "the holder was gone"];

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
            let end = run.book[*n].end().and_then(End::code);
            let never_ran = end.is_some_and(|code| !matches!(code, ErrorCode::Interrupted | ErrorCode::Cancelled | ErrorCode::Declined));
            assert!(!never_ran || !ran.contains(name), "{} never ran, they say, and the holder ran it", run.book[*n]);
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
        asked.says.extend([ErrorCode::Busy, ErrorCode::QueueFull, ErrorCode::NotFound, ErrorCode::Interrupted]);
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
        // (what still runs is nobody's child, and the core ends it itself)
        let left: Vec<_> = run.desk.there.0.borrow().holder.ran.iter().filter(|it| it.runs).map(|it| format!("End({:?})", it.id())).collect();
        left.into_iter().for_each(|end| run.expects(Does::acts(What::Job(end))));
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
}
