//! A core that serves gives its place to a version that was chosen meanwhile. It asks and counts as one that begins does, but it goes on
//! serving until then: the other one is asked on a thread of its own, and then nothing may be in the way ([`At::Waits`]). What runs beside
//! the core, such as terminals, agents, services and job runs, never is: it goes on.
//!
//! **Up to the count nothing has happened yet, and after it there is no way back:** this core ends, and either the other one goes on in
//! this process, or whoever starts a core starts the current one.
//!
//! **Whoever launches only has it look, and it says what came of that** ([`NOT_YET`]): nobody else knows which version this process is, and
//! what is in the way.

use std::{ffi::CString, fs::File, io::Write, mem, ops::ControlFlow, path::PathBuf, sync::mpsc, time::Duration};

use deckhand_core::engine::Core;
use deckhand_holder_wire::Moment;
use deckhand_os::{machine, places, process, wake::Waker};

use super::{HEARS, Limits, Trial, becomes, can_come, turns_down, words};
use crate::{holder, io::workers::Workers, serve, versions::trial};

/// In [`places::run_v2`]: what a core says each time that it was told to look, in one line: why the version that is to run isn't there yet, or
/// nothing, since this is the one. The file is empty while it doesn't know. **An answer belongs to its question:** whoever launches puts a new
/// empty file in the place of this one before they ask, and a core opens it before it looks, and says there what comes of that look, also
/// later. So what it still says of an earlier one, nobody finds. **Two versions speak to each other with this, so it stays as it is.**
pub const NOT_YET: &str = "not-yet";
/// The last thing that it says there: nobody starts another one now.
pub const HAS_ENDED: &str = "it has ended\n";
/// The other version says what it is within this time, while this one serves on. Nobody waits for that. On a Mac the system looks through a
/// program at its first start, and this machine can have a lot to do. (At a cold start somebody waits: `super::SAYS_WITHIN`.)
const SAYS_WITHIN: Duration = Duration::from_secs(30);

/// What a core knows of the one that is to come after it.
pub struct GivesWay {
    pub(crate) limits: Limits,
    pub(crate) run: PathBuf,
    pub(crate) data: PathBuf,
    /// Its own version, as it was when it began. `None`: it isn't installed, and gives its place to nobody.
    pub(crate) this: Option<String>,
    pub(crate) holder: holder::Link,
    pub(crate) workers: Workers,
    pub(crate) waker: Waker,
    /// How many files it could open before it had that raised for itself.
    pub(crate) files: Option<u64>,
    /// The one that this core is on itself.
    pub(crate) trial: Option<Trial>,
    pub(crate) at: At,
    /// Where whoever asked last reads ([`NOT_YET`]).
    pub(crate) answers: Option<File>,
}
pub(crate) enum At {
    /// Until somebody launches: that one can't come, and why. Nothing: this is the one that is to run.
    Rests(String),
    /// The same, for that version, since this core began. So its first look asks another one, but not that one again.
    Refused(String, String),
    /// Whether that version can come at all. Whatever is chosen meanwhile waits for the answer: so there is never more than one check.
    Asks(String, mpsc::Receiver<Result<trial::About, trial::Not>>),
    /// It can, once this isn't in the way any more: something would be lost, or broken off. **The last is always [`THE_HOLDER`].** With a
    /// time: until then whatever is at work may go on. From then on it is told to end, in each round.
    Waits(String, trial::About, Option<Moment>, &'static str),
    /// It was counted, and is started with these words.
    Goes(String, Vec<CString>),
}
const AT_WORK: &str = "this one is still at work on something that mustn't be cut short, or can't store it yet. After that, that version comes by itself";
/// Before there is no way back it says that it has heard to keep what runs, whatever the user has set. So however its link ends then, nothing
/// that runs does.
const THE_HOLDER: &str = "the session holder doesn't answer yet. After that, that version comes by itself";

impl At {
    /// For [`NOT_YET`]. `None`: nobody knows yet.
    fn words(&self) -> Option<String> {
        match self {
            Self::Rests(why) | Self::Refused(_, why) => Some(why.clone()),
            Self::Asks(..) | Self::Goes(..) => None,
            Self::Waits(version, _, _, why) => Some(format!("version {version} hasn't taken over yet: {why}")),
        }
    }
}

impl GivesWay {
    /// In each round of the loop ([`crate::link::Around`]): when it is to be asked again at the latest. `Break`: it was counted, and there is
    /// no way back.
    pub(crate) fn looks(&mut self, core: &mut Core) -> ControlFlow<(), Option<Moment>> {
        let (looks, before) = (serve::IS_TO_LOOK.swap(false, std::sync::atomic::Ordering::SeqCst), self.at.words());
        if looks {
            self.answers = places::own_file(&places::run_v2(&self.run).join(NOT_YET)).ok();
        }
        let at = mem::replace(&mut self.at, At::Rests(String::new()));
        self.at = self.moves_on(at, looks, core);
        // (if that came to nothing, what the user has set counts again)
        if !matches!(self.at, At::Waits(_, _, _, THE_HOLDER) | At::Goes(..)) {
            core.learns(|setup| setup.gives_way = false);
            self.holder.forgets();
        }
        if let Some(words) = self.at.words().filter(|words| looks || before.as_ref() != Some(words)) {
            // (in place of what it said there before. An error: whoever launches hears only that it takes longer)
            let _ = self.answers.as_ref().map(|mut file| file.set_len(0).and_then(|()| file.write_all(format!("{words}\n").as_bytes())));
            if !words.is_empty() && before.as_ref() != Some(&words) {
                core.note(&words);
            }
        }
        match &self.at {
            At::Goes(..) => ControlFlow::Break(()),
            At::Waits(_, _, Some(until), _) => ControlFlow::Continue(Some(*until).filter(|until| *until > Moment(machine::awake()))),
            _ => ControlFlow::Continue(None),
        }
    }

    /// `looks`: another version may have been chosen, since somebody launches or this core begins.
    fn moves_on(&self, at: At, looks: bool, core: &mut Core) -> At {
        let (version, heard, until, looks) = match at {
            At::Asks(version, answer) => match answer.try_recv() {
                Err(mpsc::TryRecvError::Empty) => return At::Asks(version, answer),
                heard => (version, heard.unwrap_or_else(|_| Err("whoever asked it broke off".to_string().into())), None, true),
            },
            At::Waits(version, about, until, _) => (version, Ok(about), until, looks),
            At::Refused(version, why) if looks => return self.instead(core, &version).unwrap_or(At::Rests(why)),
            At::Rests(why) if looks => return self.instead(core, "").unwrap_or(At::Rests(why)),
            at => return at,
        };
        if looks && let Some(other) = self.instead(core, &version) {
            return other;
        }
        let about = match heard {
            Ok(about) => about,
            Err(not) => return self.refuses(core, &version, not),
        };
        if core.has_unsaved() {
            return At::Waits(version, about, None, "some text isn't saved yet. Once it is saved or discarded, that version comes by itself");
        }
        if core.is_at_work() || self.workers.are_in_the_way() {
            let now = Moment(machine::awake());
            let until = until.unwrap_or_else(|| now.after(self.limits.works_most));
            if until <= now {
                core.interrupts_work();
            }
            return At::Waits(version, about, Some(until), AT_WORK);
        }
        core.learns(|setup| setup.gives_way = true);
        match self.holder.handed_on().map(|link| link.map_or(Ok(()), |wire| about.speaks(wire))) {
            Err(_) => At::Waits(version, about, None, THE_HOLDER),
            Ok(Err(not)) => self.refuses(core, &version, not),
            Ok(Ok(())) => self.counts(core, version),
        }
    }

    /// What comes instead, unless it is that version that is to come.
    fn instead(&self, core: &mut Core, version: &str) -> Option<At> {
        match self.next(core) {
            Err(why) => Some(At::Rests(format!("nobody can tell which version is chosen: {why}"))),
            Ok(None) => Some(At::Rests(String::new())),
            Ok(Some((next, _))) => (next != version).then(|| self.asks(next)),
        }
    }
    /// The version that is to come, and whether it is on trial. The core hears what is chosen, too.
    fn next(&self, core: &mut Core) -> Result<Option<(String, bool)>, String> {
        let (Some(choice), Some(this)) = (places::Cores::of(&self.data).choice()?, &self.this) else { return Ok(None) };
        core.learns(|setup| (setup.is_tried, setup.failed_version) = (choice.is_tried(this), serve::failed_version(&choice, Some(this))));
        Ok(choice.comes_after(this).map(|next| (next.to_owned(), choice.on_trial() == Some(next))))
    }
    fn asks(&self, version: String) -> At {
        let (cores, its) = (places::Cores::of(&self.data), version.clone());
        // (without a thread nobody answers, and that is heard)
        let answer = holder::beside("the next version", self.waker.clone(), move || can_come(&cores, &its, SAYS_WITHIN));
        At::Asks(version, answer.unwrap_or_else(|_| mpsc::channel().1))
    }
    fn refuses(&self, core: &mut Core, version: &str, not: trial::Not) -> At {
        let why = turns_down(&self.data, version, not);
        let _ = self.next(core); // (what that has cost may be its last chance. An error: the next look says it)
        At::Rests(format!("version {version} can't take over: {why}"))
    }
    /// Nothing is in the way. If it can be counted, there is no way back.
    fn counts(&self, core: &mut Core, version: String) -> At {
        let counts = |words| match self.next(core)? {
            Some((next, true)) if next == version => trial::counts(&self.data, &version).map(|()| words),
            Some((next, false)) if next == version => Ok(words),
            _ => Err("something else was chosen just now".to_string()),
        };
        match words(&self.run, &self.data, &version).and_then(counts) {
            Err(why) => At::Rests(format!("version {version} can't take over: {why}. The next launch tries it again")),
            Ok(words) => {
                // (from here on a word to end, or to look again, is for the one that comes)
                HEARS.into_iter().for_each(process::hold_back);
                core.note(&format!("version {version} takes over"));
                self.holder.becomes(words[0].to_string_lossy().into());
                At::Goes(version, words)
            }
        }
    }

    /// This core ended as it should, and still has its lock. If it gives its place to another version, it becomes that one in here, and this
    /// never comes back. `is_through`: nothing of it does anything any more. An error: it was counted, and nobody has taken over. That is a
    /// death like any other.
    pub(crate) fn ends(self, lock: &File, is_through: bool) -> Result<(), String> {
        self.trial.iter().for_each(Trial::ends_well);
        let At::Goes(version, words) = &self.at else {
            // (that is so for whoever asks just now, too: so in the file that is there now)
            let _ = std::fs::write(places::run_v2(&self.run).join(NOT_YET), HAS_ENDED);
            return Ok(());
        };
        if !is_through {
            return Err(format!("somebody still writes something, so version {version} can't take over in this process"));
        }
        if serve::was_told_to_end() {
            // SAFETY: a system call without conditions. It waits for the next one, since this thread holds it back.
            unsafe { libc::raise(libc::SIGTERM) };
        }
        // (its link goes on whatever the holder has said to that by now: with none it would take this for a crash)
        Err(format!("version {version} was to take over, but can't be started: {}", becomes(words, lock, self.holder.link(), self.limits.answers_within, self.files)))
    }
}
