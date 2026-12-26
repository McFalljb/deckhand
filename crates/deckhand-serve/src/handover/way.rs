//! A core that serves gives its place to a version that was chosen meanwhile. It asks and counts as one that begins does, but it goes on
//! serving until then: the other one is asked on a thread of its own, and then nothing may be in the way ([`For`]). What runs beside
//! the core, such as terminals, agents, services and job runs, never is: it goes on.
//!
//! **Up to the count nothing has happened yet, and after it there is no way back:** this core ends, and either the other one goes on in
//! this process, or whoever starts a core starts the current one.

use std::{
    ffi::CString,
    fs::{self, File},
    mem,
    path::PathBuf,
    sync::mpsc::{Receiver, TryRecvError, channel},
    thread,
};

use deckhand_core::engine::Core;
use deckhand_holder_wire::Moment;
use deckhand_os::{
    machine,
    places::{Cores, run_v2},
    process,
    wake::Waker,
};

use super::{HEARS, Limits, becomes, can_come, turns_down, words};
use crate::{
    holder,
    io::workers::Workers,
    link::Way,
    serve::{failed_version, is_to_look, was_told_to_end},
    versions::trial::{self, About, Not},
};

/// In [`run_v2`]: why the version that was chosen isn't there yet ([`At::words`]), for whoever launches. They take it away before they
/// ask.
pub const NOT_YET: &str = "not-yet";

/// What a core knows of the one that is to come after it.
pub struct GivesWay {
    pub limits: Limits,
    pub run: PathBuf,
    pub data: PathBuf,
    /// Its own version. `None`: it isn't installed, and gives its place to nobody.
    pub this: Option<String>,
    pub holder: holder::Link,
    pub workers: Workers,
    pub waker: Waker,
    /// How many files it could open before it had that raised for itself.
    pub files: Option<u64>,
    pub at: At,
}
pub enum At {
    /// Until somebody launches. This is the one that is to run, or that one can't come: why.
    Rests(Option<String>),
    /// Whether that version can come at all.
    Asks(String, Receiver<Result<About, Not>>),
    /// It can, once this isn't in the way any more.
    Waits(String, About, For),
    /// It was counted, and is started with these words.
    Goes(String, Vec<CString>),
}
/// Something would be lost, or broken off.
pub enum For {
    Text,
    /// Since when, and whether they were told to end by now.
    Work(Moment, bool),
    Holder(String),
}

impl At {
    fn words(&self) -> Option<String> {
        let (version, why) = match self {
            Self::Rests(why) => return why.clone(),
            Self::Asks(..) | Self::Goes(..) => return None,
            Self::Waits(version, _, For::Text) => (version, "some text isn't saved yet. Once it is saved or discarded, that version comes by itself"),
            Self::Waits(version, _, For::Work(..)) => (version, "this one is still at work on something that mustn't be cut short. After that, that version comes by itself"),
            Self::Waits(version, _, For::Holder(why)) => (version, &**why),
        };
        Some(format!("version {version} hasn't taken over yet: {why}"))
    }
}

impl GivesWay {
    /// In each round of the loop ([`crate::link::Around`]).
    pub fn looks(&mut self, core: &mut Core) -> Way {
        let (looks, before) = (is_to_look(), self.at.words());
        let at = mem::replace(&mut self.at, At::Rests(None));
        self.at = self.moves_on(at, looks, core);
        let why = self.at.words();
        if looks || why != before {
            let place = run_v2(&self.run).join(NOT_YET);
            // (an error: whoever launches hears only that it takes longer)
            let _ = why.as_ref().map_or_else(|| fs::remove_file(&place), |why| fs::write(&place, why));
        }
        why.iter().filter(|why| Some(*why) != before.as_ref()).for_each(|why| core.note(why));
        match &self.at {
            At::Waits(_, _, For::Work(since, false)) => Way::Stays(Some(since.after(self.limits.works_most))),
            At::Goes(..) => Way::Goes,
            _ => Way::Stays(None),
        }
    }

    /// `looks`: another version may have been chosen, since somebody launches or this core begins.
    fn moves_on(&self, at: At, looks: bool, core: &mut Core) -> At {
        let at = match (looks.then(|| self.next(core)), at) {
            (None, at) => at,
            (Some(Err(why)), _) => return At::Rests(Some(format!("nobody can tell which version is chosen: {why}"))),
            (Some(Ok(None)), _) => return At::Rests(None),
            (Some(Ok(Some((next, _)))), At::Asks(version, answer)) if version == next => At::Asks(version, answer),
            (Some(Ok(Some((next, _)))), At::Waits(version, about, what)) if version == next => At::Waits(version, about, what),
            (Some(Ok(Some((next, _)))), _) => self.asks(next),
        };
        let (version, about, since) = match at {
            At::Asks(version, answer) => match answer.try_recv() {
                Ok(Ok(about)) => (version, about, None),
                Ok(Err(not)) => return self.refuses(core, &version, not),
                Err(TryRecvError::Empty) => return At::Asks(version, answer),
                Err(TryRecvError::Disconnected) => return self.refuses(core, &version, "whoever asked it broke off".to_string().into()),
            },
            At::Waits(version, about, For::Work(since, are_told)) => (version, about, Some((since, are_told))),
            At::Waits(version, about, _) => (version, about, None),
            at => return at,
        };
        if core.has_unsaved() {
            return At::Waits(version, about, For::Text);
        }
        if core.is_at_work() || self.workers.are_in_the_way() {
            let now = Moment(machine::awake());
            let (since, are_told) = since.unwrap_or((now, false));
            let is_long = since.after(self.limits.works_most) <= now;
            if is_long && !are_told {
                core.interrupts_work();
            }
            return At::Waits(version, about, For::Work(since, is_long));
        }
        match self.holder.handed_on().map(|link| link.map_or(Ok(()), |(_, wire)| about.speaks(wire))) {
            Err(why) => At::Waits(version, about, For::Holder(why)),
            Ok(Err(not)) => self.refuses(core, &version, not),
            Ok(Ok(())) => self.counts(core, version),
        }
    }

    /// The version that is to come, and whether it is on trial. The core hears what is chosen, too.
    fn next(&self, core: &mut Core) -> Result<Option<(String, bool)>, String> {
        let (Some(choice), Some(this)) = (Cores::of(&self.data).choice()?, &self.this) else { return Ok(None) };
        core.knows_of_versions(choice.is_tried(this), failed_version(&choice, Some(this)));
        Ok(choice.comes_after(this).map(|next| (next.to_owned(), choice.on_trial() == Some(next))))
    }
    fn asks(&self, version: String) -> At {
        let (tell, answer) = channel();
        let (cores, its, within, waker) = (Cores::of(&self.data), version.clone(), self.limits.says_within, self.waker.clone());
        let asks = move || {
            let _ = tell.send(can_come(&cores, &its, within)); // (an error: this core has something else to do by now)
            waker.wake();
        };
        // (without a thread nobody answers, and that is heard)
        let _ = thread::Builder::new().name("the next version".into()).spawn(asks);
        At::Asks(version, answer)
    }
    fn refuses(&self, core: &mut Core, version: &str, not: Not) -> At {
        let why = turns_down(&self.data, version, not);
        let _ = self.next(core); // (what that has cost may be its last chance. An error: the next look says it)
        At::Rests(Some(format!("version {version} can't take over: {why}")))
    }
    /// Nothing is in the way. If it can be counted, there is no way back.
    fn counts(&self, core: &mut Core, version: String) -> At {
        let counts = |words| match self.next(core)? {
            Some((next, true)) if next == version => trial::counts(&self.data, &version).map(|()| words),
            Some((next, false)) if next == version => Ok(words),
            _ => Err("something else was chosen just now".to_string()),
        };
        match words(&self.run, &self.data, &version).and_then(counts) {
            Err(why) => At::Rests(Some(format!("version {version} can't take over: {why}. The next launch tries it again"))),
            Ok(words) => {
                // (from here on a word to end, or to look again, is for the one that comes)
                HEARS.into_iter().for_each(process::hold_back);
                core.note(&format!("version {version} takes over"));
                self.holder.becomes(words[0].to_string_lossy().into());
                At::Goes(version, words)
            }
        }
    }

    /// For the end of this core ([`crate::link::Parts::ends`]). An error: it was counted, and nobody has taken over. That is a death like
    /// any other.
    pub fn ends(&self, lock: &File, is_through: bool) -> Result<(), String> {
        let At::Goes(version, words) = &self.at else { return Ok(()) };
        if !is_through {
            return Err(format!("somebody still writes something, so version {version} can't take over in this process"));
        }
        if was_told_to_end() {
            // SAFETY: a system call without conditions. It waits for the next one, since this thread holds it back.
            unsafe { libc::raise(libc::SIGTERM) };
        }
        let link = self.holder.handed_on().ok().flatten().map(|(link, _)| link);
        Err(format!("version {version} was to take over, but can't be started: {}", becomes(words, lock, link, self.limits.answers_within, self.files)))
    }
}
