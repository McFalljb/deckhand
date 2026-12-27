//! Scheduled work: cron, steps, limits, the watchdog.
//!
//! A job is its note, and here is what one means and how it is changed. All of it works on texts: `Note` reads one, `set`, `save`,
//! `Form` and `Places` write another, and `judge` says what a change gives it, whoever writes it and by which way. No text of a
//! note, and of what its scripts say, leaves the core but through `Secrets`.

mod edit;
mod form;
mod note;
mod owner;
#[cfg(test)]
mod tests;

use std::fmt;

use deckhand_files::secrets;
use deckhand_protocol::{
    caller::Caller,
    command::automation::JobText,
    text::{Line, Sha256, Text, unseen},
    view::{AttentionView, JobsView, SettingsView},
};
use sha2::Digest as _;

pub use self::{
    edit::{Grew, Judged, judge, save, set, with_runs},
    form::{Form, Listed, create, file_name},
    note::{Cron, Note, Schedule, Step, Told},
    owner::{Places, Project, Unknown, Whose},
};
use crate::{
    engine::command::stubs,
    model::{Domain, rows::state},
    views::See,
};

state! {
    pub struct Jobs {}
}
#[derive(Debug)]
pub enum News {}
impl Domain for Jobs {}

pub fn jobs(_: &See<'_>) -> Option<JobsView> {
    None
}

pub fn in_attention(_: &See<'_>, _: &mut AttentionView) {}
pub fn in_settings(_: &See<'_>, _: &mut SettingsView) {}

/// A note as `job.list` of one job tells it: every byte, secrets that somebody wrote into it included. So it is for the user at
/// this machine's window, who can save it, and for nobody else.
pub fn text_for(caller: &Caller, note: &str) -> Option<JobText> {
    let Caller::UserHere {} = caller else { return None };
    Text::new(note).ok().map(|text| JobText { text, hash: hash_of(note) })
}
/// Which text a note was, line ends included. `job.save` says by it what it was made from.
pub fn hash_of(note: &str) -> Sha256 {
    Sha256(sha2::Sha256::digest(note).into())
}

/// What a job's scripts get of Deckhand's environment (`script_env`). A value is hidden whole, and each line of it alone.
#[derive(Default)]
pub struct Secrets(Vec<String>);
/// A shorter one is in every other word.
const SECRET_BYTES_MIN: usize = 4;

impl Secrets {
    pub fn new<'a>(values: impl IntoIterator<Item = &'a str>) -> Self {
        let parts = |value: &str| {
            let value = as_seen(value);
            let lines = value.split(['\r', '\n']).flat_map(|line| [line, line.trim()]);
            std::iter::once(&*value).chain(lines).filter(|part| part.len() >= SECRET_BYTES_MIN).map(String::from).collect::<Vec<_>>()
        };
        Self(values.into_iter().flat_map(parts).collect())
    }
    /// The whole text without them, and without what else looks like a secret. Cut it afterwards, never before.
    pub fn hide(&self, text: &str) -> String {
        let text = as_seen(text);
        let starts = |secret: &str| text.char_indices().map(|(at, _)| at).filter(|at| text[*at..].starts_with(secret)).collect::<Vec<_>>();
        let mut found: Vec<_> = self.0.iter().flat_map(|secret| starts(secret).into_iter().map(|at| (at, at + secret.len()))).collect();
        found.sort_unstable();
        let (mut out, mut shown) = (String::new(), 0);
        for (start, end) in found {
            if start >= shown {
                out += &text[shown..start];
                // (in two parts, so that nobody who looks for what was hidden finds this)
                out += concat!("[REDA", "CTED]");
            }
            shown = shown.max(end);
        }
        secrets::hidden(&(out + &text[shown..])).into_owned()
    }
    pub fn line(&self, text: &str) -> Line {
        Line::cleaned(&self.hide(text))
    }
}
impl fmt::Debug for Secrets {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Secrets({})", self.0.len())
    }
}
/// Without what nobody sees: a secret with such a character in it would be one again as soon as somebody takes that away.
fn as_seen(text: &str) -> String {
    secrets::plain(text).chars().filter(|c| c.is_control() || !unseen(*c)).collect()
}

stubs! {
    Jobs;
    automation: JobList JobRuns JobReport JobFollowUp JobRun JobStop JobPause JobResume JobSave JobCreate JobMarkRead JobSetEnabled JobTrash JobSetOwner JobOpen
        JobSetPiPath JobSetLimits;
    desk: ViewJobForm;
}
