//! What goes wrong with everything alike: the core, the drive, the workers and the links.

use deckhand_core::engine::testing::Ends;
use deckhand_protocol::error::{ErrorCode, Refusal};

use crate::{
    lane::{Dice, Did, Lane, Step},
    run::Run,
};

#[derive(Default)]
pub struct Faults;
impl Lane for Faults {
    const NAME: &str = "faults";
    const STEPS: &[Step<Self>] = &[("works", 30, Self::works), ("killed", 2, Self::killed), ("power_cut", 1, Self::power_cut), ("disk_full", 2, Self::disk_full)];
    /// What somebody is told who comes back and asks what became of it.
    const SOMETIMES: &[&str] = &["it was done", "it never ran", "nobody knows"];
}
impl Faults {
    fn works(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let jobs: Vec<_> = run.desk.there.0.borrow().jobs.values().map(|job| format!("{job:?}")).collect();
        let job = dice.one_of(jobs)?;
        run.desk.works(&job);
        Some(())
    }
    /// After so many more things have left the core: in the middle of a turn, wherever that is.
    fn killed(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.dies(Ends::Killed, dice.below(12));
        Some(())
    }
    fn power_cut(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.dies(Ends::PowerCut, dice.below(12));
        Some(())
    }
    /// Or there is room again.
    fn disk_full(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let trouble = &mut run.desk.there.0.borrow_mut().trouble;
        *trouble = trouble.is_none().then(|| Refusal::new(ErrorCode::DiskFull, "The disk is full."));
        Some(())
    }
}
