//! A core with notes in a made-up folder, and a clock that somebody else moves.

use std::time::Duration;

use deckhand_protocol::{
    command::{
        Command, CommandArgs,
        automation::{JobList, JobListReply, JobReply, JobRow, JobRun, JobSetLimits, RunStatus},
    },
    error::{ErrorCode, Refusal},
    id::{JobId, RunId},
    message::{CoreMessage, Final, Finally, Finished, ResultMessage, Said},
    text::Wall,
};
use jiff::civil::{DateTime, date};

use super::super::{
    Jobs, notes_are_in,
    state::{Phase, Run},
};
use crate::{
    engine::testing::{ALL, Cast, Desk, HOME, Someone, setup},
    launch,
    model::place::Place,
    workspace::testing::files,
};

pub const NOTES: &str = "/home/ada/notes/jobs";
pub const MINUTE: Duration = Duration::from_secs(60);
pub const HOUR: Duration = Duration::from_secs(3600);

/// What a file of a time zone is, with nothing in it but its rule.
pub fn tzif(rule: &str) -> Vec<u8> {
    let mut all = vec![];
    for _ in 0..2 {
        all.extend(b"TZif2");
        all.extend([0; 15]);
        // no leap second, no change, one kind of time with a name of four bytes
        for count in [0u32, 0, 0, 0, 1, 4] {
            all.extend(count.to_be_bytes());
        }
        all.extend([0; 6]);
        all.extend(b"UTC\0");
    }
    all.extend(format!("\n{rule}\n").bytes());
    all
}
pub fn place(path: &str) -> Place {
    Place::new(path).unwrap()
}
pub fn id(job: &str) -> JobId {
    JobId::named(job).unwrap()
}

/// In Berlin, on Monday the 2nd of March 2026 at 9:00.
pub struct Room {
    pub desk: Desk,
    pub window: Someone,
}
impl Room {
    pub fn new() -> Self {
        let mut it = Self::without_notes();
        it.knows();
        it
    }
    pub fn with_pi() -> Self {
        static PI: Cast = Cast {
            domains: &crate::tables::WITH_PI,
            at_first: |desk| {
                crate::docs::testing::finds_copies(desk);
                if desk.is_at_work("Discover(") {
                    desk.works("Discover(");
                    desk.turns = 0;
                }
            },
            ..ALL
        };
        let mut it = Self::from_desk(Desk::of(setup(), &PI));
        it.knows();
        it
    }
    pub fn without_notes() -> Self {
        Self::from_desk(Desk::new())
    }
    fn from_desk(mut desk: Desk) -> Self {
        files(&desk).put("/etc/localtime", tzif("CET-1CEST,M3.5.0,M10.5.0/3"));
        files(&desk).folder(NOTES);
        files(&desk).folder("/w/site");
        let window = desk.window();
        let mut it = Self { desk, window };
        it.shows(date(2026, 3, 2).at(9, 0, 0, 0));
        it
    }
    /// Whoever sets the user's folders says so, and the login shell its variables.
    pub fn knows(&mut self) {
        self.desk.does(|cx| {
            launch::users_environment(cx, [("PATH", "/bin"), ("HOME", HOME), ("GH_TOKEN", super::SECRET)].map(|(name, is)| (name.into(), is.into())).into());
            notes_are_in(cx, Some(place(NOTES)));
        });
        self.passes(Duration::ZERO);
    }

    // ---- time
    pub fn now(&self) -> Wall {
        let world = self.desk.there.0.borrow();
        Wall::at(world.now as i64 + world.wall)
    }
    /// The clock on the wall says this. The other one doesn't move: so it is, too, when a machine has slept.
    pub fn shows(&mut self, local: DateTime) {
        let hours = if (date(2026, 3, 29)..date(2026, 10, 25)).contains(&local.date()) { 2 } else { 1 };
        let wall = local.duration_since(DateTime::constant(1970, 1, 1, 0, 0, 0, 0)).as_millis() as i64 - hours * 3_600_000;
        let mut world = self.desk.there.0.borrow_mut();
        world.wall = wall - world.now as i64;
    }
    /// It goes on, and what workers have to do for the jobs they do at once.
    pub fn passes(&mut self, by: Duration) {
        let ms = |desk: &Desk| desk.there.0.borrow().now;
        let end = ms(&self.desk) + by.as_millis() as u64;
        self.works();
        while let Some(next) = self.desk.core.next_deadline().map(|at| at.0.div_ceil(1_000_000)).filter(|at| *at <= end) {
            let more = next.saturating_sub(ms(&self.desk));
            self.desk.later(Duration::from_millis(more));
            self.works();
        }
        let more = end.saturating_sub(ms(&self.desk));
        self.desk.later(Duration::from_millis(more));
        self.works();
    }
    /// The machine sleeps until then, and a moment goes by.
    pub fn is(&mut self, local: DateTime) {
        self.shows(local);
        self.passes(Duration::from_secs(11));
    }
    pub fn works(&mut self) {
        while let Some(job) =
            ["Look {", "GatherGive", "StageGive", "VerifyDelivery", "PrepareStep", "CheckReport", "note ", "WriteReport", "RemoveRunDirs", "WriteStepOutput", "ReadStepOutput", "WriteItemFiles"]
                .into_iter()
                .find(|job| self.desk.is_at_work(job))
        {
            self.desk.works(job);
        }
    }

    // ---- notes
    pub fn has(&mut self, name: &str, text: impl Into<Vec<u8>>) {
        files(&self.desk).put(format!("{NOTES}/{name}.md"), text);
    }
    /// A note of this name and id, that only asks an agent, and is on.
    pub fn job(&mut self, name: &str, schedule: &str, more: &str) -> JobId {
        self.has(name, on(name, schedule, more));
        id(name)
    }
    pub fn says(&self, name: &str) -> Option<String> {
        files(&self.desk).get(format!("{NOTES}/{name}.md")).map(|text| String::from_utf8(text).unwrap())
    }

    // ---- what comes of it
    pub fn row(&mut self, job: &str) -> JobRow {
        let list = self.asks(JobList { unread_only: None, job: Some(id(job)) }).unwrap();
        list.jobs.into_iter().next().unwrap()
    }
    pub fn list(&mut self) -> JobListReply {
        self.asks(JobList { unread_only: None, job: None }).unwrap()
    }
    pub fn runs(&self) -> Vec<(RunId, Run)> {
        self.desk.model()[Jobs].runs.iter().map(|(id, run)| (id.clone(), run.clone())).collect()
    }
    /// Which jobs have a place now.
    pub fn running(&self) -> Vec<String> {
        let mut all: Vec<_> = self.runs().into_iter().filter(|(_, run)| run.runs()).map(|(_, run)| run.job.to_string()).collect();
        all.sort();
        all
    }
    pub fn waiting(&self) -> Vec<String> {
        self.runs().into_iter().filter(|(_, run)| run.waits()).map(|(_, run)| run.job.to_string()).collect()
    }
    /// How each run of a job ended.
    pub fn ended(&self, job: &str) -> Vec<RunStatus> {
        self.runs().into_iter().filter(|(_, run)| run.job == id(job)).filter_map(|(_, run)| if let Phase::Ended(end) = run.phase { Some(end.status) } else { None }).collect()
    }
    pub fn recent(&mut self, job: &str) -> Vec<String> {
        self.row(job).recent.unwrap_or_default().iter().map(ToString::to_string).collect()
    }
    /// Its run ends like this.
    pub fn ends(&mut self, job: &str, status: RunStatus) {
        let (run, _) = self.runs().into_iter().find(|(_, run)| run.runs() && run.job == id(job)).unwrap_or_else(|| panic!("{job} doesn't run"));
        self.desk.does(|cx| super::super::ends(cx, &run, status, ""));
        self.passes(Duration::ZERO);
    }

    // ---- commands
    /// The user, at the window.
    pub fn asks<C: CommandArgs + Into<Command>>(&mut self, command: C) -> Result<C::Reply, Refusal> {
        let mut window = self.window.clone();
        let came = self.asked(&mut window, command);
        self.window = window;
        came
    }
    /// Somebody who isn't asked anything for it.
    pub fn asked<C: CommandArgs + Into<Command>>(&mut self, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
        self.desk.asks(who, command);
        self.passes(Duration::ZERO);
        let said = self.desk.hears(who);
        answer::<C>(said.clone()).unwrap_or_else(|| panic!("no answer: {said:?}"))
    }
    /// The same for one that isn't about jobs: all workers go on.
    pub fn asked_of_all<C: CommandArgs + Into<Command>>(&mut self, who: &mut Someone, command: C) -> Result<C::Reply, Refusal> {
        self.desk.asks(who, command);
        for _ in 0..50 {
            let slot = self.desk.there.0.borrow().jobs.keys().next().copied();
            let Some(slot) = slot else { break };
            self.desk.works_in(slot, false);
        }
        answer::<C>(self.desk.hears_until(who, is_final)).expect("an answer")
    }
    pub fn runs_now(&mut self, job: &str) -> Result<JobReply, ErrorCode> {
        self.asks(JobRun { job: id(job) }).map_err(|why| why.code())
    }
    pub fn limits(&mut self, limits: JobSetLimits) {
        self.asks(limits).unwrap();
    }
}
fn is_final(message: &CoreMessage) -> bool {
    matches!(message, CoreMessage::Result(ResultMessage { result: Said::Final(_), .. }) | CoreMessage::Finished(_))
}
/// To change some of them.
pub const NO_LIMITS: JobSetLimits =
    JobSetLimits { run_usd: None, run_seconds: None, run_turns: None, day_usd: None, week_usd: None, month_usd: None, at_once: None, same_call: None, silent_seconds: None, failures: None };
/// The end of a command among these.
pub fn answer<C: CommandArgs>(said: Vec<CoreMessage>) -> Option<Result<C::Reply, Refusal>> {
    let ends = |message| match message {
        CoreMessage::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | CoreMessage::Finished(Finished { answer, .. }) => Some(answer),
        _ => None,
    };
    said.into_iter().filter_map(ends).next_back().map(|answer: Final| answer.read::<C>())
}
pub fn on(id: &str, schedule: &str, more: &str) -> String {
    format!("---\nid: {id}\nenabled: true\nschedule: {schedule}\n{more}---\n# {id}\n\n## Prompt\nSay so.\n")
}
