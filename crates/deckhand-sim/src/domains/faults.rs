//! What goes wrong with everything alike: the core, the drive, the workers and the clock.

use std::{collections::BTreeSet, time::Duration};

use deckhand_core::{
    engine::{
        io::Pool,
        testing::{Ends, What},
    },
    limits::workers,
    probe,
};
use deckhand_protocol::error::{ErrorCode, Refusal};

use crate::{
    lane::{Dice, Did, Lane, Step},
    run::Run,
};

#[derive(Default)]
pub struct Faults {
    crowds: u32,
    /// Its work, as far as that hasn't left.
    crowd: BTreeSet<String>,
    /// Work that nobody asked for has taken every worker, and maybe all the room in the queue, too.
    is_crowded: bool,
}
impl Lane for Faults {
    const STEPS: &[Step<Self>] = &[
        ("works", 30, Self::works),
        ("later", 10, Self::later),
        ("killed", 3, Self::killed),
        ("power_cut", 1, Self::power_cut),
        ("copies", 1, Self::copies),
        ("put_back", 1, Self::put_back),
        ("disk_full", 2, Self::disk_full),
        ("has_room", 12, Self::has_room),
        ("crowd", 4, Self::crowd),
        ("crowd_ends", 12, Self::crowd_ends),
        ("clock_is_set", 1, Self::clock_is_set),
    ];
    /// Where the core was killed, and what somebody is told who comes back and asks what became of it.
    const SOMETIMES: &[&str] = &[
        "killed at a commit",
        "killed at a mark",
        "killed at a message",
        "killed at a start",
        "killed between two turns",
        "it never ran",
        "nobody knows",
        "a worker hung, and was cancelled",
        "a job was through before it heard of its cancel",
        "somebody was away for too long",
        "nothing could be stored for an hour",
        "the core ended, since nobody needed it, and another one was started",
    ];
    const WITH: &[&str] = &["scripts"];

    fn claims(&mut self, _: &Run, left: &What) -> bool {
        matches!(left, What::Job(job) if self.crowd.remove(job))
    }
    fn heals(&mut self, run: &mut Run) {
        self.crowd_ends(run, &mut Dice(0));
    }
}
impl Faults {
    fn works(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (slot, _) = dice.one_of(run.jobs())?;
        let (is_cancelled, through) = (run.desk.there.0.borrow().cancelled.contains(&slot), dice.below(2) == 0);
        if is_cancelled && through {
            run.reached("a job was through before it heard of its cancel");
        }
        run.works(slot, through);
        Some(())
    }
    /// Jobs and calls run out of their time, and whoever is away for an hour is forgotten.
    fn later(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let ms = dice.one_of([1, 1_000, 4_999, 5_000, 10_000, 20_000, 60_000, 3_599_999, 3_600_000])?;
        let is_full = run.desk.there.0.borrow().trouble.is_some();
        run.later(Duration::from_millis(ms));
        if is_full && ms == 3_600_000 {
            run.reached("nothing could be stored for an hour");
        }
        if !run.desk.there.0.borrow().cancelled.is_empty() {
            run.reached("a worker hung, and was cancelled");
        }
        Some(())
    }
    /// After so many more things have left the core: in the middle of a turn, wherever that is.
    fn killed(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let they_hear = dice.below(2) == 0;
        match dice.below(16) {
            12.. => run.dies_now(Ends::Killed, they_hear),
            many => run.dies(Ends::Killed, many, they_hear),
        }
        Some(())
    }
    fn power_cut(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.dies(Ends::PowerCut, dice.below(12), dice.below(2) == 0);
        Some(())
    }
    fn copies(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let mut world = run.desk.there.0.borrow_mut();
        world.copy = Some(world.store.clone());
        Some(())
    }
    /// Somebody puts the last copy of the store in its place.
    fn put_back(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.desk.there.0.borrow().copy.as_ref()?;
        run.dies_now(Ends::PutBack, dice.below(2) == 0);
        Some(())
    }
    /// (What lasts has a step of its own that ends it, and that comes more often: else most of a run would go by like that.)
    fn disk_full(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        run.desk.there.0.borrow_mut().trouble = Some(Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        run.trouble(ErrorCode::DiskFull);
        Some(())
    }
    fn has_room(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        run.desk.there.0.borrow_mut().trouble.take()?;
        run.no_trouble(ErrorCode::DiskFull);
        Some(())
    }
    fn crowd(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        if self.is_crowded {
            return None;
        }
        (self.is_crowded, self.crowds) = (true, self.crowds + 1);
        // (or only the workers: then others wait for one)
        let most = if dice.below(2) == 0 { workers(Pool::Programs).0 } else { usize::MAX };
        if most == usize::MAX {
            run.trouble(ErrorCode::QueueFull);
        }
        let name = |nth| format!("crowd{}.{nth}", self.crowds);
        let mut many = 0;
        run.does(|cx| {
            while many < most && probe::begin(cx, &name(many), "").is_ok() {
                many += 1;
            }
        });
        self.crowd.extend((0..many).map(|nth| format!("Acts({:?})", name(nth))));
        Some(())
    }
    fn crowd_ends(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        while let Some((slot, _)) = run.jobs().into_iter().find(|(_, job)| job.starts_with("Acts(\"crowd")) {
            run.works(slot, true);
        }
        // (else what others asked for is before the rest of it)
        if !self.is_crowded || run.has_no_worker() {
            return None;
        }
        self.is_crowded = false;
        run.no_trouble(ErrorCode::QueueFull);
        Some(())
    }
    /// Forwards or back, by up to a day.
    fn clock_is_set(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.desk.there.0.borrow_mut().wall += dice.below(48 * 3_600_000) as i64 - 24 * 3_600_000;
        Some(())
    }
}
