//! What becomes of the version that is on trial ([`Choice::trial`]): how often it was started, whether it has worked, and what it
//! says of itself before that.
//!
//! All of it stands in the choice, and each change is one step there. So it doesn't matter who starts a core, or what was killed.
//! Whoever changes it needs the lock of an install, and never waits for it.

use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

use deckhand_files::program::{GRACE, RunError, RunLimits, run};
use deckhand_holder_wire::Versions;
use deckhand_os::places::{self, CHANCES, Choice, Cores, Trial};
use serde::Deserialize;

use super::{STILL_AT_IT, alone, check_folder, choose};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    /// It is about to be started. That counts as a start that came to nothing, until something else is known of it.
    Starts,
    /// It ended as it was told to before it had worked. So that start counts no more.
    StartedForNothing,
    /// It can't work here, so nobody starts it.
    CantWork,
    /// It is the current one from now on.
    Works,
}

/// Does this step for the version that is on trial. `false`: it isn't any more, or has no chance left. An error: nothing was
/// written. **What can be read then is what counts,** and not how writing went: the disk may have refused only the last of it.
pub fn does(data: &Path, version: &str, step: Step) -> Result<bool, String> {
    let cores = Cores::of(data);
    let _alone = alone(&cores, Instant::now())?.ok_or(STILL_AT_IT)?;
    let Some(after) = cores.choice()?.and_then(|choice| after(&choice, version, step)) else { return Ok(false) };
    let written = choose(&cores, &after);
    if cores.choice()?.as_ref() == Some(&after) {
        return Ok(true);
    }
    Err(format!("{}: {}", cores.folder().display(), written.map_or_else(|e| e.to_string(), |()| "somebody else has changed what is chosen".into())))
}

/// Counts that it is about to be started. An error: it isn't started.
pub fn counts(data: &Path, version: &str) -> Result<(), String> {
    if does(data, version, Step::Starts)? { Ok(()) } else { Err("something else was chosen just now".into()) }
}

fn after(before: &Choice, version: &str, step: Step) -> Option<Choice> {
    // (the user may have turned away from it while it ran)
    let Trial { tries, .. } = before.trial.as_ref().filter(|trial| trial.version == version && before.turned_away.as_deref() != Some(version))?;
    let with = |tries| Some(Choice { trial: Some(Trial { version: version.into(), tries }), ..before.clone() });
    match step {
        Step::Starts if *tries < CHANCES => with(tries + 1),
        Step::Starts => None,
        Step::StartedForNothing => with(tries.saturating_sub(1)),
        Step::CantWork => with(CHANCES),
        Step::Works => Some(Choice { current: version.into(), previous: Some(before.current.clone()), turned_away: None, trial: None }),
    }
}

/// What a version says of itself (`deckhand-core-serve check`). Whatever else it says is for others.
#[derive(Debug, Deserialize)]
pub struct About {
    pub holder_wire: Versions,
    /// The newest step of the store that it knows. It brings a store there, and refuses one that is further.
    pub store: usize,
    /// It can take the place of a core that has the lock: `serve --goes-on`.
    #[serde(default)]
    goes_on: bool,
}
impl About {
    /// Whether it can go on with a holder that speaks this version of the wire.
    pub fn speaks(&self, wire: u32) -> Result<(), Not> {
        let is_shared = self.holder_wire.shared(Versions { oldest: wire, newest: wire }).is_some();
        if is_shared { Ok(()) } else { Err(Not::ever(format!("it can't speak with the session holder that is there (version {wire} of its language)"))) }
    }
}
/// Why a version isn't started now, and what that costs it. `None`: nothing, since it can't be known now whether it could be.
#[derive(Debug)]
pub struct Not {
    pub why: String,
    pub costs: Option<Step>,
}
impl Not {
    /// It can't work here.
    pub fn ever(why: String) -> Self {
        Self { why, costs: Some(Step::CantWork) }
    }
}
impl From<String> for Not {
    fn from(why: String) -> Self {
        Self { why, costs: None }
    }
}

/// Whether this version is there as it was installed, and what it says of itself, within this time.
pub fn ask(cores: &Cores, version: &str, within: Duration) -> Result<About, Not> {
    check_folder(&cores.folder().join(version), version)?;
    // (its program doesn't do what it should: that is no better than a start that came to nothing)
    let fails = |why| Not { why: format!("its `check` {why}"), costs: Some(Step::Starts) };
    let mut command = Command::new(cores.program(version, places::CORE));
    command.arg("check");
    let said = run(command, &[], RunLimits { time: within, grace: GRACE, output: 1 << 16 }, &|| false).map_err(|e| match e {
        RunError::TimedOut | RunError::Stopped => format!("its `check` takes longer than {within:?}").into(),
        e => fails(format!("fails: {e}")),
    })?;
    if said.code != 0 {
        return Err(fails(format!("fails ({}): {}", said.code, said.errors.trim())));
    }
    let about: About = serde_json::from_slice(&said.bytes).map_err(|e| fails(format!("says something odd: {e}")))?;
    if about.goes_on { Ok(about) } else { Err(Not::ever("it can't take the place of a core that runs".into())) }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::versions::{after_install, after_use_previous};

    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Act {
        /// How many of the two that worked are damaged by then: none, the current one, both.
        Install(&'static str, u8),
        /// What they say that they want to leave: nothing, or one of them.
        UsePrevious(Option<&'static str>),
        /// A core of the current version begins, and gives its place away if it can. Not, if nobody can write that down.
        Starts,
        Refuses,
        /// The one on trial ends like this.
        Dies,
        IsToldToEnd,
        /// Or it goes on.
        Works,
    }

    /// What is chosen, which one runs on trial, and what has happened, written down beside it.
    #[derive(Clone, Debug)]
    struct State {
        choice: Choice,
        runs: Option<String>,
        /// Those that have worked, or were installed when there was no other one.
        good: BTreeSet<String>,
        /// So often the one on trial has died since it was chosen.
        deaths: u8,
        /// It was found out before a start that it can't work.
        cant_work: bool,
    }
    const ALL: [&str; 3] = ["1-a", "2-b", "3-c"];

    impl State {
        fn key(&self) -> impl Ord + use<> {
            let links = self.choice.links().map(|(name, version)| (name, version.map(str::to_owned)));
            (links, self.runs.clone(), self.good.clone(), self.deaths, self.cant_work)
        }
        /// One step, and all that is promised of it. `None`: that can't be here.
        fn after(&self, act: Act) -> Option<Self> {
            let (before, mut now) = (&self.choice, self.clone());
            let does = |version: &str, step| after(before, version, step).unwrap_or(before.clone());
            match act {
                Act::Install(version, damaged) => {
                    let is_whole = |it: &str| damaged == 0 || damaged == 1 && it != before.current;
                    now.choice = after_install(&is_whole, Some(before), version, &mut vec![]);
                    let stays = [Some(&*before.current), before.on_trial(), before.has_failed(), before.turned_away.as_deref()].contains(&Some(version));
                    assert!(damaged > 0 || (now.choice == *before) == stays, "only one that is new here is chosen, and it is");
                    if now.choice.current == version && before.current != version {
                        assert!(damaged > 0, "nobody is current without having worked, if there is one that has");
                        now.good.insert(version.into());
                    }
                    assert!(damaged == 0 || version == before.current || is_whole(&now.choice.current) || now.choice.current == version, "what is damaged isn't started");
                }
                Act::UsePrevious(from) => {
                    let after = after_use_previous(before, from).ok();
                    assert!(from.is_some() || after.as_ref().map(|after| after.on_trial().unwrap_or(&after.current)) == before.leads_back_to(), "that one is offered");
                    now.choice = after?;
                    if from.is_some() {
                        assert!(after_use_previous(&now.choice, from).is_err(), "two who ask at once don't undo each other");
                    }
                    let away = from.or(before.on_trial()).filter(|_| from == before.trial.as_ref().map(|trial| &*trial.version) || from.is_none() && before.on_trial().is_some());
                    assert!(away.is_none_or(|away| now.choice.turned_away.as_deref() == Some(away) && now.choice.on_trial().is_none()), "it isn't started any more");
                }
                Act::Starts if self.runs.is_none() => {
                    let version = before.on_trial()?;
                    now.choice = does(version, Step::Starts);
                    assert!(now.choice != *before, "it is counted first of all");
                    now.runs = Some(version.into());
                }
                Act::Refuses if self.runs.is_none() => (now.choice, now.cant_work) = (does(before.on_trial()?, Step::CantWork), true),
                Act::Dies | Act::IsToldToEnd | Act::Works => {
                    let version = now.runs.take()?;
                    match act {
                        Act::Dies => now.deaths = CHANCES.min(self.deaths + u8::from(before.trial.as_ref().is_some_and(|trial| trial.version == version))),
                        Act::IsToldToEnd => now.choice = does(&version, Step::StartedForNothing),
                        _ => {
                            now.choice = does(&version, Step::Works);
                            let was_wanted = before.trial.as_ref().is_some_and(|trial| trial.version == version) && before.turned_away.as_ref() != Some(&version);
                            assert_eq!(now.choice.current == version, was_wanted || before.current == version);
                            now.good.extend(was_wanted.then_some(version));
                        }
                    }
                }
                Act::Starts | Act::Refuses => return None,
            }
            // (chosen anew, or again)
            let of = |choice: &Choice| choice.trial.as_ref().map(|trial| trial.version.clone());
            if of(&now.choice) != of(before) || now.choice.on_trial().is_some() && before.on_trial().is_none() && act != Act::IsToldToEnd {
                (now.deaths, now.cant_work) = (0, false);
            }
            now.check();
            Some(now)
        }
        fn check(&self) {
            let Self { choice, runs, good, deaths, cant_work } = self;
            choice.check();
            assert!([Some(&choice.current), choice.previous.as_ref()].into_iter().flatten().all(|version| good.contains(version)), "each has worked here");
            if let Some(trial) = choice.trial.as_ref().filter(|trial| !cant_work && choice.turned_away.as_ref() != Some(&trial.version)) {
                assert!(trial.tries <= deaths + u8::from(runs.as_ref() == Some(&trial.version)), "it has lost chances only by its deaths");
            }
        }
    }

    /// From one install on, every order of everything that can happen, however long.
    #[test]
    fn whatever_happens_the_current_version_is_one_that_worked() {
        let acts: Vec<_> = ALL
            .into_iter()
            .flat_map(|version| [Act::Install(version, 0), Act::Install(version, 1), Act::Install(version, 2), Act::UsePrevious(Some(version))])
            .chain([Act::UsePrevious(None), Act::Starts, Act::Refuses, Act::Dies, Act::IsToldToEnd, Act::Works])
            .collect();
        let first = after_install(&|_| true, None, ALL[0], &mut vec![]);
        let mut all = vec![State { choice: first, runs: None, good: [ALL[0].into()].into(), deaths: 0, cant_work: false }];
        let mut known = BTreeSet::from([all[0].key()]);
        let (mut n, mut failed, mut worked) = (0, 0, 0);
        while let Some(state) = all.get(n).cloned() {
            for act in &acts {
                let Some(next) = state.after(*act) else { continue };
                failed += usize::from(next.choice.has_failed().is_some() && *act == Act::Dies);
                worked += usize::from(next.choice.current != state.choice.current && *act == Act::Works);
                if known.insert(next.key()) {
                    all.push(next);
                }
            }
            // whatever it is: a few starts later the current one serves, though all others die
            let mut now = state;
            for _ in 0..=CHANCES {
                now = now.after(Act::Dies).unwrap_or(now);
                now = now.after(Act::Starts).unwrap_or(now);
            }
            assert!(now.runs.is_none(), "{now:?}");
            n += 1;
        }
        println!("{} states, {failed} that failed and {worked} that worked", all.len());
        assert!(all.len() > 500 && failed > 20 && worked > 20);
    }
}
