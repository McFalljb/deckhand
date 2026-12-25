//! What the people at the links do, whatever it is about: they read slowly, leave and come back, answer late or twice, change
//! their minds, and send the same again.

use deckhand_core::probe::a_script;
use deckhand_protocol::{
    command::desk::{RequestOutcome, RequestOutcomeReply},
    message::{ClientMessage, Ping},
    policy::Level,
};
use serde_json::json;

use crate::{
    lane::{Dice, Did, Does, Lane, Step},
    run::{AGENT, Is, OTHER_AGENT, Reads, Run},
};

#[derive(Default)]
pub struct People {
    /// The requests that ask about another's.
    curious: Vec<usize>,
}
impl Lane for People {
    const STEPS: &[Step<Self>] = &[
        ("comes_back", 40, Self::comes_back),
        ("leaves", 3, Self::leaves),
        ("hangs_up", 1, Self::hangs_up),
        ("reads", 4, Self::reads),
        ("has_them", 2, Self::has_them),
        ("answers", 8, Self::answers),
        ("answers_late", 1, Self::answers_late),
        ("answers_for_another", 1, Self::answers_for_another),
        ("yes", 6, Self::yes),
        ("no", 2, Self::no),
        ("cancels", 4, Self::cancels),
        ("is_curious", 1, Self::is_curious),
        ("again", 4, Self::again),
        ("second_window", 1, Self::second_window),
        ("rights", 2, Self::rights),
        ("is_revoked", 1, Self::is_revoked),
        ("floods", 1, Self::floods),
    ];
    const SOMETIMES: &[&str] = &["the core ended a link", "a slow reader was shown everything anew", "the user said yes", "the user said no", "a request was cancelled", "it still runs"];
    const WITH: &[&str] = &["scripts", "activity"];

    /// Nobody is told what became of another's request. (One that never came is nobody's.)
    fn at_rest(&mut self, run: &mut Run) {
        for n in &self.curious {
            let asked = &run.judge.book[*n];
            let Some(Ok(said)) = asked.end.as_ref().filter(|_| asked.refused().is_none()).map(|end| end.clone().read::<RequestOutcome>()) else { continue };
            assert!(matches!(said, RequestOutcomeReply::Unknown(_) | RequestOutcomeReply::NotRun(_)), "{asked} learns of another's request: {said:?}");
        }
    }
}
impl People {
    fn comes_back(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = dice.one_of((0..run.people.len()).filter(|who| run.people[*who].is != Is::Here))?;
        run.comes_back(who)
    }
    fn leaves(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = run.somebody(dice)?;
        run.leaves(who, false);
        Some(())
    }
    fn hangs_up(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = run.somebody(dice)?;
        run.leaves(who, true);
        Some(())
    }
    fn reads(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = run.somebody(dice)?;
        run.people[who].reads = dice.one_of([Reads::All, Reads::All, Reads::One, Reads::Nothing])?;
        Some(())
    }
    fn has_them(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = run.somebody(dice)?;
        run.has_them(who);
        Some(())
    }
    fn answers(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let nth = dice.one_of(0..run.calls.len())?;
        run.answers(nth, dice.below(4) != 0);
        Some(())
    }
    /// A second time, or over another link than it came.
    fn answers_late(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let call = dice.one_of(run.old_calls.clone())?;
        run.is_here(call.who).then(|| run.says_again(&call, call.who, dice.below(2) == 0))
    }
    fn answers_for_another(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let call = dice.one_of(run.calls.clone())?;
        let who = dice.one_of((0..run.people.len()).filter(|who| *who != call.who && run.is_here(*who)))?;
        run.says_again(&call, who, true);
        Some(())
    }
    fn yes(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.decides(dice, true)
    }
    fn no(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.decides(dice, false)
    }
    /// An agent asks what became of another's request.
    fn is_curious(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (who, other) = dice.one_of([(AGENT, OTHER_AGENT), (OTHER_AGENT, AGENT)])?;
        let of = dice.one_of(run.judge.book.iter().filter(|asked| asked.who == other).map(|asked| asked.id))?;
        if !run.is_here(who) {
            return None;
        }
        self.curious.push(run.next_request());
        run.asks(who, RequestOutcome { request: of }, Does::nothing("it only asks"));
        Some(())
    }
    fn cancels(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.cancels(dice)
    }
    fn again(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        run.sends_again(dice)
    }
    fn second_window(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        run.second_window()
    }
    fn rights(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (who, level) = (dice.one_of([AGENT, OTHER_AGENT])?, dice.one_of([Level::Free, Level::Free, Level::Balanced, Level::Strict])?);
        run.may_now(who, level)
    }
    fn is_revoked(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let who = dice.one_of([AGENT, OTHER_AGENT])?;
        run.is_revoked(who)
    }
    /// One link is so full that no more of it is read. Whoever asks for something then waits for one of its messages at most.
    fn floods(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let (one, other) = (run.somebody(dice)?, run.somebody(dice)?);
        if one == other {
            return None;
        }
        let ping = ClientMessage::Ping(Ping { n: 1.into() });
        let flood = run.people[one].it.clone();
        while run.desk.inbox.has_room(flood.link) {
            run.desk.puts(&flood, &ping);
        }
        let n = run.next_request();
        let link = run.people[other].it.link;
        run.puts(other, a_script(&format!("set k{n} 1")), vec![Does::row("probe", &format!("k{n}"), json!("1"))]);
        let before = std::iter::from_fn(|| run.desk.serves()).position(|of| of == link);
        assert!(before.is_some_and(|before| before <= 1), "{other} waits for {before:?} messages of {one}");
        while run.desk.serves().is_some() {}
        Some(())
    }
}
