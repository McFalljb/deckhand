//! A version that was just chosen is on trial until it is known whether it works here. Each of its cores reads that at its start,
//! first of all, and counts itself. After [`CHANCES`] of them that came to nothing, the next one takes the version before it
//! again. All of this stands in the choice ([`Choice::trial`]), so it doesn't matter who starts a core, or what was killed.
//!
//! **Only a core that has the core's lock comes here,** so there are never two that count. It needs the lock of an install, too,
//! and never waits for it. A start that nobody could count is a chance more, never one less.

use std::path::Path;
use std::time::Instant;

use deckhand_os::places::{CHANCES, Choice, Cores, Trial};

use super::{alone, check, choose};
use crate::io::logs;

/// What a core that starts is to do.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Begins {
    /// Its version isn't on trial.
    Plainly,
    /// `is_counted`: this start stands in the choice as one that hasn't gone well.
    OnTrial { is_counted: bool },
    /// Its version has used up its chances, and isn't the current one any more.
    GivesWay,
}

/// How a core on trial went.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Went {
    Well,
    /// It ended as it was told to before anybody could know. So it is as if it had never started.
    Nowhere,
}

/// Whether a core of this version has anything to do here: [`begins`]. If that can't be read, it says why.
pub fn concerns(data: &Path, version: &str) -> bool {
    Cores::of(data).choice().map_or(true, |choice| choice.is_some_and(|choice| !matches!(starts(&choice, version), Start::Plainly)))
}

/// For a core of this version, once it has the core's lock. An error: nothing was counted.
pub fn begins(data: &Path, version: &str) -> Result<Begins, String> {
    let cores = Cores::of(data);
    let look = || Ok::<_, String>(cores.choice()?.map_or(Start::Plainly, |choice| starts(&choice, version)));
    match look()? {
        Start::Plainly => return Ok(Begins::Plainly),
        Start::IsOver => return Ok(Begins::GivesWay),
        Start::Tries(_) | Start::GoesBack(_) => {}
    }
    let Some(_alone) = alone(&cores, Instant::now())? else { return Ok(Begins::OnTrial { is_counted: false }) };
    let write = |choice: &Choice| choose(&cores, choice).map_err(|e| format!("{}: {e}", cores.folder().display()));
    match look()? {
        Start::Plainly => Ok(Begins::Plainly),
        Start::IsOver => Ok(Begins::GivesWay),
        Start::Tries(counted) => write(&counted).map(|()| Begins::OnTrial { is_counted: true }),
        Start::GoesBack(back) => {
            if let Err(why) = check(&cores, &back.current) {
                logs::say(&format!("version {version} hasn't worked here, but there is no other one to go back to: {why}"));
                write(&Choice { current: version.into(), previous: Some(back.current), turned_away: None, trial: None })?;
                return Ok(Begins::Plainly);
            }
            write(&back)?;
            Ok(Begins::GivesWay)
        }
    }
}

/// `false`: an install is at work, and nothing was written down.
pub fn went(data: &Path, version: &str, how: Went) -> Result<bool, String> {
    let cores = Cores::of(data);
    let Some(_alone) = alone(&cores, Instant::now())? else { return Ok(false) };
    if let Some(after) = cores.choice()?.and_then(|choice| after(&choice, version, how)) {
        choose(&cores, &after).map_err(|e| format!("{}: {e}", cores.folder().display()))?;
    }
    Ok(true)
}

// ---- the same without a disk: what follows from what is written down

enum Start {
    Plainly,
    /// This is written down first.
    Tries(Choice),
    /// The version before it is the current one again.
    GoesBack(Choice),
    /// That was done already.
    IsOver,
}

fn starts(choice: &Choice, version: &str) -> Start {
    let Some(trial) = choice.trial.as_ref().filter(|trial| trial.version == version) else { return Start::Plainly };
    if !choice.is_on_trial() {
        return Start::IsOver;
    }
    if trial.tries < CHANCES {
        return Start::Tries(Choice { trial: Some(Trial { tries: trial.tries + 1, ..trial.clone() }), ..choice.clone() });
    }
    let its = Some(version.to_owned());
    // (nobody writes a trial without one to go back to)
    choice.previous.clone().map_or(Start::Plainly, |previous| Start::GoesBack(Choice { current: previous, previous: its.clone(), turned_away: its, trial: choice.trial.clone() }))
}

/// `None`: it isn't on trial any more, since something else was chosen meanwhile.
fn after(choice: &Choice, version: &str, how: Went) -> Option<Choice> {
    let trial = choice.trial.as_ref().filter(|trial| trial.version == version && choice.is_on_trial())?;
    let tries = trial.tries.saturating_sub(1);
    let trial = (how == Went::Nowhere).then(|| Trial { tries, ..trial.clone() });
    Some(Choice { trial, ..choice.clone() })
}

/// For a version that is about to be the current one: its trial, if there is one to go back to. While another one is on trial,
/// the one before that is the last that worked, so it needs none.
pub(super) fn of_a_new_one(before: &Choice, version: &str, previous: Option<&str>) -> Option<Trial> {
    let works = before.is_on_trial() && before.previous.as_deref() == Some(version);
    (previous.is_some() && !works).then(|| Trial { version: version.into(), tries: 0 })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::versions::{after_install, after_use_previous};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Act {
        Install(&'static str),
        UsePrevious,
        /// Whoever starts a core starts the current one, and it ends like this.
        Runs(End),
        /// Somebody has looked which one is current, and starts it only now. It dies at once.
        StartsLate(&'static str),
    }
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum End {
        Dies,
        /// While an install is at work, so nobody can count it.
        DiesUncounted,
        Went(Went),
    }

    /// What has happened, written down beside it.
    #[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
    struct Seen {
        /// The last version that was the current one and not on trial: it has worked, or there was no other one.
        good: String,
        /// So often the current one has died since it was chosen, or since it has worked.
        deaths: u8,
    }

    const ALL: [&str; 3] = ["1-a", "2-b", "3-c"];
    type State = (Choice, Seen);

    /// One step, and all that is promised of it.
    fn step((choice, seen): &State, act: Act) -> State {
        let (mut after_it, mut seen_then) = (choice.clone(), seen.clone());
        match act {
            Act::Install(version) => {
                after_it = after_install(&|_| true, Some(choice), version, &mut vec![]);
                if version == choice.current && choice.is_on_trial() {
                    assert_eq!((&after_it.previous, &after_it.trial), (&choice.previous, &choice.trial), "it says nothing of how that one went");
                }
                if choice.has_failed() == Some(version) {
                    assert_eq!(after_it, *choice, "nobody has to see it fail again");
                }
            }
            Act::UsePrevious => after_it = choice.previous.as_ref().map_or(choice.clone(), |previous| after_use_previous(choice, previous)),
            Act::StartsLate(version) if version != choice.current => {
                let start = starts(choice, version);
                assert_eq!(matches!(start, Start::IsOver), choice.has_failed() == Some(version), "one that didn't work doesn't serve");
                assert!(matches!(start, Start::IsOver | Start::Plainly), "whoever isn't the current one changes nothing");
            }
            Act::Runs(_) | Act::StartsLate(_) => {
                let how = if let Act::Runs(how) = act { how } else { End::Dies };
                match starts(choice, &choice.current) {
                    Start::Plainly => assert!(!choice.is_on_trial()),
                    Start::IsOver => panic!("the current one serves"),
                    _ if how == End::DiesUncounted => {}
                    Start::Tries(counted) => {
                        assert!(seen.deaths < CHANCES, "it had its chances");
                        after_it = counted;
                        match how {
                            End::Went(how) => after_it = after(&after_it, &choice.current, how).unwrap(),
                            _ => seen_then.deaths += 1,
                        }
                    }
                    Start::GoesBack(back) => {
                        assert_eq!(seen.deaths, CHANCES, "not before it had its chances");
                        assert_eq!((&back.current, back.has_failed(), back.turned_away.as_ref()), (&seen.good, Some(&*choice.current), Some(&choice.current)));
                        after_it = back;
                    }
                }
                let goes_back = after_it.current != choice.current;
                assert!(goes_back == (choice.is_on_trial() && seen.deaths == CHANCES && how != End::DiesUncounted), "only so");
            }
        }
        after_it.check();
        if after_it.current != choice.current || !after_it.is_on_trial() {
            seen_then.deaths = 0;
        }
        if after_it.is_on_trial() {
            assert_eq!(after_it.previous.as_ref(), Some(&seen.good), "the way back leads to the last one that worked");
        } else {
            seen_then.good = after_it.current.clone();
        }
        (after_it, seen_then)
    }

    /// From one install on, every order of everything that can happen, however long.
    #[test]
    fn whatever_happens_the_way_back_leads_to_the_last_version_that_worked() {
        let first = Choice { current: ALL[0].into(), previous: None, turned_away: None, trial: None };
        let acts = ALL
            .into_iter()
            .flat_map(|version| [Act::Install(version), Act::StartsLate(version)])
            .chain([Act::UsePrevious])
            .chain([End::Dies, End::DiesUncounted, End::Went(Went::Well), End::Went(Went::Nowhere)].map(Act::Runs));
        let acts: Vec<_> = acts.collect();
        let key = |(choice, seen): &State| (choice.links().map(|(name, version)| (name, version.map(str::to_owned))), seen.clone());
        let mut all = vec![(first, Seen { good: ALL[0].into(), deaths: 0 })];
        let mut known = BTreeSet::from([key(&all[0])]);
        let (mut n, mut went_back) = (0, 0);
        while let Some(state) = all.get(n).cloned() {
            for act in &acts {
                let next = step(&state, *act);
                went_back += usize::from(next.0.has_failed().is_some() && state.0.is_on_trial());
                if known.insert(key(&next)) {
                    all.push(next);
                }
            }
            // whatever it is: a few starts later one serves that isn't on trial, though all others die
            let mut now = state;
            for _ in 0..=CHANCES {
                now = step(&now, Act::Runs(End::Dies));
            }
            assert!(!now.0.is_on_trial(), "{now:?}");
            n += 1;
        }
        println!("{} states, and {went_back} ways back", all.len());
        assert!(all.len() > 50 && went_back > 5);
    }
}
