//! Reading a job's note: flat frontmatter, a title, and its steps, each under a heading of its own. Nothing here guesses: whatever
//! isn't understood is said, and such a job doesn't run. Which line begins a step is what `tests/job-notes/cases.json` says, for
//! the window's form as well.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_files::parsers::frontmatter::{self, BlankFirst, Split, Value};
use deckhand_protocol::{
    command::automation::{JobAccess, JobNote, JobNotify, StepKind},
    id::{JobId, RunId},
    text::{Line, Sha256},
};
use jiff::{civil::DateTime, tz::TimeZone};

use super::{Secrets, clock, hash_of};

const ID_BYTES_MAX: usize = 64;
pub(super) const STEPS_MAX: usize = 12;
const STEP_NAME_BYTES_MAX: usize = 32;
const MODEL_BYTES_MAX: usize = 256;
/// Sessions that one run opens.
const SESSIONS_MAX: u32 = 20;
/// Whoever runs more often than this hears that it costs.
const OFTEN_SECONDS: u32 = 30 * 60;
pub(super) const RECENT: &str = "Recent runs";

/// Every key that a note may have: those of any note, and then a job's.
const KEYS: &str = "type project date status summary tags aliases updated_by id enabled schedule hours folder for_project access worktree notify touches model max_cost timeout max_turns \
    script_timeout script_env run_agent max_sessions handoff_model";
pub(super) fn is_key(key: &str) -> bool {
    KEYS.split(' ').any(|it| it == key)
}
const LISTS: [&str; 4] = ["tags", "aliases", "touches", "script_env"];
/// What a prompt says in braces that isn't a step's name.
const TAKEN: [&str; 7] = ["prev", "out", "script_output", "key", "folder", "title", "item_file"];

/// A job as its note has it. A limit that isn't there is the one that holds for all jobs.
#[derive(Debug, Clone, PartialEq)]
pub struct Note {
    pub id: Option<JobId>,
    pub enabled: bool,
    /// `None`: it can't be read, and `broken` says so.
    pub schedule: Option<Schedule>,
    schedule_text: String,
    /// The first and the last hour of the day in which it starts by itself. The first can be the later one: over midnight.
    pub hours: Option<(u8, u8)>,
    /// Where it runs, as it is written: `~`, `~/…` or a whole path.
    pub folder: String,
    /// Whose it is, as it is written. For showing it, and never for what it may.
    pub for_project: String,
    pub access: JobAccess,
    pub notify: JobNotify,
    pub touches: Vec<String>,
    pub model: String,
    pub handoff_model: String,
    pub run_usd: Option<f64>,
    pub run_seconds: Option<u32>,
    pub run_turns: Option<u32>,
    pub script_seconds: Option<u32>,
    pub sessions: Option<u32>,
    /// Which of Deckhand's own variables its scripts get. Only their names are in a note.
    pub script_env: Vec<String>,
    /// Its agent runs also when its script found nothing new.
    pub runs_unchanged: bool,
    /// In the order in which they run.
    pub steps: Vec<Step>,
    /// At most one Script, Prompt and Handoff, and none has a name: then they run in this order wherever they are written, and
    /// their prompts know only `{script_output}`.
    pub is_plain: bool,
    title: String,
    broken: Option<String>,
    warnings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub kind: StepKind,
    /// Empty: it has none.
    pub name: String,
    /// A Script's command, and else the whole section.
    pub text: String,
}

/// What of a note may leave the core.
#[derive(Debug, Clone, PartialEq)]
pub struct Told {
    pub name: Line,
    pub schedule: Line,
    pub note: JobNote,
    pub broken: Option<Line>,
    pub warnings: Vec<Line>,
}

// ---- when

/// In local time, as people read it. When that is next is for `cron` to say.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Schedule {
    Manual,
    /// Seconds, from the end of the last run.
    Every(u32),
    /// Once. Whether there is such a minute depends on the time zone.
    At(DateTime),
    Cron(Cron),
}
/// A bit for each value that fits.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Cron {
    pub minutes: u64,
    pub hours: u64,
    pub days: u64,
    pub months: u64,
    /// Sunday is 0.
    pub weekdays: u64,
    /// Its field is `*`. If neither is, a day that fits one of them is enough.
    pub any_day: bool,
    pub any_weekday: bool,
}

impl Schedule {
    pub fn read(text: &str) -> Result<Self, String> {
        let text = text.trim();
        if text == "manual" {
            return Ok(Self::Manual);
        }
        if let Some(every) = text.strip_prefix("every ") {
            return duration(every.trim()).filter(|seconds| *seconds >= 60).map(Self::Every).ok_or_else(|| "`every` takes m, h or d, and at least 1m: every 30m".into());
        }
        if let Some(at) = text.strip_prefix("at ") {
            let at = at.trim();
            let time = DateTime::strptime("%Y-%m-%d %H:%M", at).ok().filter(|_| at.len() == 16);
            return time.map(Self::At).ok_or_else(|| "`at` takes a date and a local time: at 2027-01-31 09:00".into());
        }
        let fields: Vec<_> = text.split_whitespace().collect();
        let [minutes, hours, days, months, weekdays] = fields[..] else {
            return Err("write `manual`, `every 30m`, `at 2027-01-31 09:00`, or cron's five fields: 0 7 * * 1-5".into());
        };
        let read = |what: &str, field: &str, low, high| bits(field, low, high).ok_or_else(|| format!("cron's {what} isn't right"));
        let sundays = read("weekday", weekdays, 0, 7)?;
        Ok(Self::Cron(Cron {
            minutes: read("minute", minutes, 0, 59)?,
            hours: read("hour", hours, 0, 23)?,
            days: read("day of the month", days, 1, 31)?,
            months: read("month", months, 1, 12)?,
            weekdays: (sundays | sundays >> 7) & 0x7f,
            any_day: days == "*",
            any_weekday: weekdays == "*",
        }))
    }
    fn is_often(&self) -> bool {
        match self {
            Self::Manual | Self::At(_) => false,
            Self::Every(seconds) => *seconds < OFTEN_SECONDS,
            Self::Cron(cron) => {
                let minutes: Vec<u32> = (0..60).filter(|minute| cron.minutes >> minute & 1 == 1).collect();
                let goes_on = cron.hours & (cron.hours << 1 | cron.hours >> 23) != 0;
                let next_hour = minutes.first().filter(|_| goes_on).map(|first| first + 60);
                !minutes.iter().copied().chain(next_hour).is_sorted_by(|a, b| b - a >= OFTEN_SECONDS / 60)
            }
        }
    }
}

/// `*`, `a`, `a-b`, each with `/n` or without, and several with commas.
fn bits(field: &str, low: u32, high: u32) -> Option<u64> {
    field.split(',').try_fold(0, |all, part| {
        let (range, step) = part.split_once('/').map_or((part, None), |(range, step)| (range, Some(step)));
        let (first, last) = match range.split_once('-') {
            _ if range == "*" => (low, high),
            Some((first, last)) => (number(first)?, number(last)?),
            None => (number(range)?, if step.is_some() { high } else { number(range)? }),
        };
        let step = step.map_or(Some(1), number).filter(|step| *step > 0)?;
        let fits = low <= first && first <= last && last <= high;
        fits.then(|| (first..=last).step_by(step as usize).fold(all, |all, value| all | 1 << value))
    })
}

fn number(text: &str) -> Option<u32> {
    text.bytes().all(|c| c.is_ascii_digit()).then(|| text.parse().ok())?
}
/// `90s`, `20m`, `1h` or `2d`, in seconds.
fn duration(text: &str) -> Option<u32> {
    let units = [('s', 1), ('m', 60), ('h', 3_600), ('d', 86_400)];
    units.iter().find_map(|(unit, seconds)| number(text.strip_suffix(*unit)?)?.checked_mul(*seconds)).filter(|seconds| *seconds > 0)
}

// ---- the parts of a note

/// The keys, or why they can't be read; and the text after them, which is all of it without any.
pub(super) fn parts(text: &str) -> (Result<BTreeMap<String, Value>, String>, &str) {
    match frontmatter::split(text, BlankFirst::Block) {
        Split::Closed { front, body, .. } => (frontmatter::parse_flat(front).map(BTreeMap::from_iter).map_err(|why| why.to_string()), body),
        Split::None | Split::Unclosed { .. } => (Err("it doesn't begin with frontmatter: its keys between two lines of ---".into()), text),
    }
}

/// A step where it is written, in the lines of a note's body.
#[derive(Debug)]
pub(super) struct Section {
    pub kind: StepKind,
    pub name: String,
    /// It says `## Check`, which means Script.
    pub is_check: bool,
    /// The line of its heading, and the one after its last.
    pub head: usize,
    pub end: usize,
    pub text: String,
}
#[derive(Debug, Default)]
pub(super) struct Sections {
    pub steps: Vec<Section>,
    pub recent: Option<usize>,
    /// The runs that Deckhand writes down stand between two steps.
    pub is_split: bool,
}
impl Sections {
    /// Both words for one thing, and nobody can say which of them is meant.
    pub fn has_both_words(&self) -> bool {
        [true, false].iter().all(|is_check| self.steps.iter().any(|step| step.kind == StepKind::Script && step.is_check == *is_check))
    }
    pub fn is_plain(&self) -> bool {
        is_plain(self.steps.iter().map(|step| (step.kind, &*step.name)))
    }
}

enum Begins {
    Step { kind: StepKind, name: String, is_check: bool },
    Recent,
}
/// What a line begins. Every other heading belongs to the step above it: a prompt may ask for its own.
fn begins(line: &str) -> Option<Begins> {
    // (one letter for one, as the window has it)
    let small = |text: &str| text.chars().filter_map(|c| c.to_lowercase().next()).collect::<String>();
    let said = line.trim_end_matches('\r').strip_prefix("## ")?.trim();
    if small(said).replace('ſ', "s").eq_ignore_ascii_case(RECENT) {
        return Some(Begins::Recent);
    }
    let (word, name) = said.split_once(':').map_or((said, None), |(word, name)| (word, Some(name.trim())));
    let word = small(word.trim());
    let kind = match &*word {
        "script" | "check" => StepKind::Script,
        "prompt" => StepKind::Prompt,
        "follow-up" => StepKind::FollowUp,
        "handoff" => StepKind::Handoff,
        _ => return None,
    };
    name.is_none_or(is_step_name).then(|| Begins::Step { kind, name: name.unwrap_or_default().into(), is_check: word == "check" })
}
/// An output is a file of its step's name, or of its number: so a name isn't one.
fn is_step_name(name: &str) -> bool {
    let fits = name.bytes().all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'));
    fits && name.len() <= STEP_NAME_BYTES_MAX && name.bytes().any(|c| !c.is_ascii_digit())
}

pub(super) fn sections(lines: &[&str]) -> Sections {
    let mut found = Sections::default();
    let mut is_open = false;
    for (at, begins) in lines.iter().enumerate().filter_map(|(at, line)| Some((at, begins(line)?))) {
        if is_open && let Some(last) = found.steps.last_mut() {
            last.end = at;
        }
        is_open = matches!(begins, Begins::Step { .. });
        match begins {
            Begins::Recent => _ = found.recent.get_or_insert(at),
            Begins::Step { kind, name, is_check } => {
                found.is_split |= found.recent.is_some() && !found.steps.is_empty();
                found.steps.push(Section { kind, name, is_check, head: at, end: lines.len(), text: String::new() });
            }
        }
    }
    for step in &mut found.steps {
        let inside = &lines[step.head + 1..step.end];
        let inside = if step.kind == StepKind::Script { fences(inside).map_or(&[][..], |(open, close)| &inside[open + 1..close]) } else { inside };
        step.text = inside.iter().map(|line| line.trim_end_matches('\r')).collect::<Vec<_>>().join("\n").trim().into();
    }
    found
}
/// The first two lines of ``` : a Script's command is between them.
pub(super) fn fences(lines: &[&str]) -> Option<(usize, usize)> {
    let mut fences = lines.iter().enumerate().filter(|(_, line)| line.trim().starts_with("```")).map(|(at, _)| at);
    fences.next().zip(fences.next())
}
/// Its title is a line before its first section: `# …` in a script is a comment.
pub(super) fn title_at(lines: &[&str]) -> Option<usize> {
    lines.iter().position(|line| line.starts_with("# ") || line.starts_with("## ")).filter(|at| lines[*at].starts_with("# "))
}
pub(super) fn is_plain<'a>(steps: impl IntoIterator<Item = (StepKind, &'a str)>) -> bool {
    let mut seen = BTreeSet::from([StepKind::FollowUp]);
    steps.into_iter().all(|(kind, name)| name.is_empty() && seen.insert(kind))
}

/// What runs, in the order in which it does.
fn read_steps(found: &Sections, wrong: &mut Wrong, warnings: &mut Vec<String>) -> (Vec<Step>, bool) {
    use StepKind::{FollowUp, Handoff, Prompt, Script};
    wrong.unless(!found.has_both_words(), "it has a ## Script and a ## Check, which means the same: name both Script");
    let mut steps: Vec<&Section> = found.steps.iter().collect();
    let names: Vec<_> = steps.iter().map(|step| step.name.to_ascii_lowercase()).collect();
    for (at, name) in names.iter().enumerate().filter(|(_, name)| !name.is_empty()) {
        wrong.unless(!TAKEN.contains(&&**name), "a step can't be named like something else that a prompt says in braces, such as {prev}");
        wrong.unless(!names[..at].contains(name), "two of its steps have the same name");
    }
    let is_plain = found.is_plain();
    if is_plain {
        let written = |kind| found.steps.iter().position(|step| step.kind == kind && !step.text.is_empty());
        if steps.iter().any(|step| step.kind == Script && step.text.is_empty()) {
            warnings.push("Its ## Script has no command between two lines of ```, so none runs.".into());
        }
        if written(Prompt).is_some_and(|prompt| written(Script).is_some_and(|script| script > prompt)) {
            warnings.push("Its ## Script runs before its ## Prompt. Name a step, and they run as they are written.".into());
        }
        steps.retain(|step| step.kind == Handoff || !step.text.is_empty());
        steps.sort_by_key(|step| step.kind);
    }
    wrong.unless(steps.len() <= STEPS_MAX, "it has more than 12 steps");
    for (at, step) in steps.iter().enumerate() {
        let is_ahead = |said: &str| !said.is_empty() && steps[at..].iter().any(|step| step.name.eq_ignore_ascii_case(said));
        let mut braces = step.text.match_indices('{').filter_map(|(open, _)| step.text[open + 1..].split_once('}'));
        let why = match step.kind {
            _ if step.text.is_empty() => "has nothing in it (a Script needs a command between two lines of ```)",
            FollowUp if !steps[..at].iter().any(|step| step.kind == Prompt) => "goes on with a Prompt, and there is none above it",
            Handoff if at + 1 < steps.len() => "is a Handoff, which has to be the last one",
            Handoff if at == 0 => "hands over what the step above it lists, and there is none",
            // (what a script has in braces is its own)
            kind if kind != Script && braces.any(|(said, _)| is_ahead(said)) => "names itself or a later step in braces, which hasn't run by then",
            _ => continue,
        };
        wrong.say(format!("its step {} {why}", at + 1));
    }
    (steps.into_iter().map(|step| Step { kind: step.kind, name: step.name.clone(), text: step.text.clone() }).collect(), is_plain)
}

fn job_id(text: &str) -> Option<JobId> {
    let fits = text.len() <= ID_BYTES_MAX && !text.starts_with(['-', '_']) && text.bytes().all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || matches!(c, b'-' | b'_'));
    JobId::named(text).ok().filter(|_| fits)
}
/// `provider/model`. Never something that a program would take for a switch.
fn is_model(text: &str) -> bool {
    let is_two = text.split_once('/').is_some_and(|(provider, model)| !provider.is_empty() && !model.is_empty());
    is_two && text.len() <= MODEL_BYTES_MAX && !text.starts_with('-') && !text.contains(|c: char| c <= ' ' || c == '\x7f')
}
fn is_variable(name: &str) -> bool {
    !name.is_empty() && !name.starts_with(|c: char| c.is_ascii_digit()) && name.bytes().all(|c| c.is_ascii_alphanumeric() || c == b'_')
}

// ---- the note

/// What is wrong with a note, the first of it first.
#[derive(Default)]
struct Wrong(Vec<String>);
impl Wrong {
    fn say(&mut self, why: impl Into<String>) {
        self.0.push(why.into());
    }
    fn unless(&mut self, is_right: bool, why: &str) {
        if !is_right {
            self.say(why);
        }
    }
    /// What a value means. One that isn't there means nothing, and that isn't wrong.
    fn read<T>(&mut self, value: &str, why: &str, read: impl FnOnce(&str) -> Option<T>) -> Option<T> {
        let meant = (!value.is_empty()).then(|| read(value))?;
        self.unless(meant.is_some(), why);
        meant
    }
}

impl Note {
    /// `file`: the name of its file, without `.md`. It is the job's if the note says none.
    pub fn read(text: &str, file: &str) -> Self {
        let mut wrong = Wrong::default();
        let mut warnings = vec![];
        let (front, body) = parts(text);
        let front = front.unwrap_or_else(|why| {
            wrong.say(why);
            BTreeMap::new()
        });
        for (key, value) in &front {
            if !is_key(key) {
                wrong.say(format!("`{key}` is no setting of a job: check how it is spelled"));
            } else if matches!(value, Value::List(_)) && !LISTS.contains(&&**key) {
                wrong.say(format!("`{key}` takes one value, not a list"));
            }
        }
        let one = |key: &str| if let Some(Value::Text(text)) = front.get(key) { text.as_str() } else { "" };
        let all = |key: &str| match front.get(key) {
            Some(Value::List(all)) => all.clone(),
            Some(Value::Text(one)) if !one.is_empty() => vec![one.clone()],
            _ => vec![],
        };

        let id = wrong.read(one("id"), "`id`: use a-z, 0-9, - and _, at most 64 of them", job_id);
        wrong.unless(!one("id").is_empty(), "it has no `id`: a short one that never changes, like 7f3a2c");
        let is_yes = |value: &str| ["true", "false"].contains(&value).then_some(value == "true");
        let enabled = wrong.read(one("enabled"), "`enabled`: true or false", is_yes);
        let schedule_text = one("schedule");
        let schedule = Schedule::read(schedule_text).map_err(|why| wrong.say(format!("`schedule`: {why}"))).ok();
        if schedule.as_ref().is_some_and(Schedule::is_often) {
            warnings.push("It runs more often than every 30 minutes, which costs.".into());
        }
        let hours = wrong.read(one("hours"), "`hours`: the first and the last, in local time: 07-22", |hours| {
            let (first, last) = hours.split_once('-')?;
            let hour = |text| number(text).filter(|hour| *hour < 24).map(|hour| hour as u8);
            hour(first).zip(hour(last))
        });
        let is_folder = |folder: &str| folder == "~" || folder.starts_with("~/") || folder.starts_with('/');
        wrong.unless(one("folder").is_empty() || is_folder(one("folder")), "`folder`: a whole path, or one that begins with ~/");
        let folder = if one("folder").is_empty() { "~" } else { one("folder") };
        let access = wrong.read(one("access"), "`access`: read or full", |access| match access {
            "read" => Some(JobAccess::Read),
            "full" => Some(JobAccess::Full),
            "workspace" => Some(JobAccess::Workspace),
            _ => None,
        });
        wrong.unless(access != Some(JobAccess::Workspace), "`access: workspace` isn't possible yet: use read or full");
        let worktree = wrong.read(one("worktree"), "`worktree`: true or false", is_yes);
        wrong.unless(worktree != Some(true), "`worktree: true` isn't possible yet");
        let notify = wrong.read(one("notify"), "`notify`: always, attention or never", |notify| match notify {
            "always" => Some(JobNotify::Always),
            "attention" => Some(JobNotify::Attention),
            "never" => Some(JobNotify::Never),
            _ => None,
        });
        let above_0 = |text: &str| number(text).filter(|number| *number > 0);
        let run_usd = wrong.read(one("max_cost"), "`max_cost`: dollars, like 0.50", |cost| cost.strip_prefix('$').unwrap_or(cost).parse().ok().filter(|usd: &f64| *usd > 0. && usd.is_finite()));
        let run_seconds = wrong.read(one("timeout"), "`timeout`: a time like 20m, 90s or 1h", duration);
        let run_turns = wrong.read(one("max_turns"), "`max_turns`: a number above 0", above_0);
        let script_seconds = wrong.read(one("script_timeout"), "`script_timeout`: a time like 5m, 90s or 1h", duration);
        let sessions = wrong.read(one("max_sessions"), "`max_sessions`: a number from 1 to 20", |text| above_0(text).filter(|sessions| *sessions <= SESSIONS_MAX));
        let runs_unchanged = wrong.read(one("run_agent"), "`run_agent`: changed or always", |when| ["changed", "always"].contains(&when).then_some(when == "always"));
        for model in ["model", "handoff_model"] {
            wrong.unless(one(model).is_empty() || is_model(one(model)), &format!("`{model}`: provider/model, and maybe :thinking after it"));
        }
        // (what isn't a name could be the value itself: it isn't repeated)
        let script_env = all("script_env");
        wrong.unless(script_env.iter().all(|name| is_variable(name)), "`script_env`: only names of variables, without their values");
        wrong.unless(!script_env.iter().any(|name| name.starts_with("DECKHAND_")), "`script_env`: no script gets Deckhand's own variables");

        let lines: Vec<&str> = body.split('\n').collect();
        let (steps, is_plain) = read_steps(&sections(&lines), &mut wrong, &mut warnings);
        let has = |kind| steps.iter().any(|step| step.kind == kind);
        if let [.., lists, Step { kind: StepKind::Handoff, .. }] = &steps[..] {
            let lists_them = lists.kind == StepKind::Script || access == Some(JobAccess::Full);
            wrong.unless(lists_them, "a Handoff after a Prompt needs `access: full`: a job that only reads can't write down what to hand over");
        }
        wrong.unless(has(StepKind::Prompt) || has(StepKind::Script), "it has nothing to do: write a ## Prompt or a ## Script");
        let is_set = |key: &str| !one(key).is_empty() || !all(key).is_empty();
        if !has(StepKind::Script) && ["script_timeout", "script_env", "run_agent"].into_iter().any(is_set) {
            warnings.push("`script_timeout`, `script_env` and `run_agent` do nothing without a ## Script that has a command.".into());
        }
        if !has(StepKind::Handoff) && ["max_sessions", "handoff_model"].into_iter().any(is_set) {
            warnings.push("`max_sessions` and `handoff_model` do nothing without a ## Handoff.".into());
        }

        let title = title_at(&lines).map(|at| lines[at][2..].trim());
        let title = [title.unwrap_or_default(), one("summary"), file].into_iter().find(|name| !name.is_empty()).unwrap_or_default().into();
        Self {
            id,
            enabled: enabled == Some(true),
            schedule,
            schedule_text: schedule_text.into(),
            hours,
            folder: folder.into(),
            for_project: one("for_project").trim().into(),
            access: access.unwrap_or(JobAccess::Read),
            notify: notify.unwrap_or(JobNotify::Always),
            touches: all("touches"),
            model: one("model").into(),
            handoff_model: one("handoff_model").into(),
            run_usd,
            run_seconds,
            run_turns,
            script_seconds,
            sessions,
            script_env,
            runs_unchanged: runs_unchanged == Some(true),
            steps,
            is_plain,
            title,
            broken: wrong.0.into_iter().next(),
            warnings,
        }
    }

    /// Only `every` depends on the last run. Keep the stored schedule hash for all other times.
    pub(super) fn when(&self, last: Option<&RunId>) -> Sha256 {
        match (&self.schedule, last) {
            (Some(Schedule::Every(_)), Some(last)) => hash_of(&format!("{}\0{last}", self.schedule_text)),
            _ => hash_of(&self.schedule_text),
        }
    }
    /// The same where this is the local time: clocks there can go past the minute that it names.
    pub(super) fn here(mut self, zone: Option<&TimeZone>) -> Self {
        if let (Some(Schedule::At(minute)), Some(zone)) = (&self.schedule, zone)
            && clock::moment(zone, *minute).is_none()
        {
            self.broken.get_or_insert("`schedule`: clocks go past this minute on that day, so there is no such time here".into());
        }
        self
    }
    /// Something in it isn't understood, so it doesn't run.
    pub fn is_broken(&self) -> bool {
        self.broken.is_some()
    }
    /// Never for anybody without `Secrets`: a key or a value can be in it.
    pub(super) fn why_broken(&self) -> Option<&str> {
        self.broken.as_deref()
    }
    /// `secrets`: the values that its scripts get.
    pub fn told(&self, secrets: &Secrets) -> Told {
        let prompt = self.steps.iter().find(|step| step.kind != StepKind::Script).map(|step| secrets.line(&step.text).cut(240));
        Told {
            name: secrets.line(&self.title).cut(120),
            schedule: secrets.line(&self.schedule_text),
            note: JobNote {
                access: self.access,
                notify: self.notify,
                steps: self.steps.len() as u32,
                model: (!self.model.is_empty()).then(|| secrets.line(&self.model)),
                run_seconds: self.run_seconds,
                run_turns: self.run_turns,
                prompt,
            },
            broken: self.broken.as_deref().map(|why| secrets.line(why)),
            warnings: self.warnings.iter().map(|warning| secrets.line(warning)).collect(),
        }
    }
}
