//! Whether a job runs when it is due, and what is left of it when Deckhand ends in the middle. No program is started: what has a place
//! stays there until a test says how it ended.

use std::{collections::BTreeSet, time::Duration};

use deckhand_protocol::{
    command::{
        automation::{JobPause, JobResume, JobRun, JobSetLimits, JobStop, JobTrash, RunStatus},
        desk::ConfirmAccept,
    },
    error::ErrorCode,
    message::CoreMessage,
    policy::{Level, Reach},
    which::{OneJob, OrAll},
};
use jiff::civil::{DateTime, date};
use proptest::{prelude::*, sample::select};

use super::{
    super::{
        Jobs, charge, may_go_on, notes_are_in,
        state::{Owed, Skip, Spent},
    },
    by_day,
    desk::{HOUR, MINUTE, NO_LIMITS, NOTES, Room, answer, id, on, place},
};
use crate::{engine::testing::Ends, model::Domain as _, workspace::testing::files};

const LOOK: Duration = Duration::from_secs(11);
fn march(day: i8, hour: i8, minute: i8) -> DateTime {
    date(2026, 3, day).at(hour, minute, 0, 0)
}
fn one(job: &str) -> OrAll<OneJob> {
    OrAll::This(OneJob { job: id(job) })
}
const ALL: OrAll<OneJob> = OrAll::ALL;

#[test]
fn it_runs_once_when_it_is_due() {
    let mut room = Room::new();
    room.job("daily", "0 10 * * *", "");
    room.is(march(2, 9, 59));
    assert_eq!(room.running(), Vec::<String>::new());
    let (was, due) = (room.now(), room.row("daily").next.unwrap());
    assert!(due > was);
    room.passes(MINUTE);
    assert_eq!(room.running(), ["daily"]);
    let row = room.row("daily");
    assert_eq!(row.current.as_ref().unwrap().scheduled, Some(due));
    // at its very minute, and not at the next look
    assert!(row.current.unwrap().started.ms() - due.ms() < 1000);
    assert_eq!(row.next.unwrap().ms() - due.ms(), 86_400_000);
    room.ends("daily", RunStatus::Ok);
    room.passes(5 * MINUTE);
    assert_eq!((room.running(), room.ended("daily")), (vec![], vec![RunStatus::Ok]));
    assert_eq!(room.recent("daily"), ["2026-03-02 10:00 ok after 11s"]);
}

/// With no window open, too. Without a job that is due some time it ends after a while.
#[test]
fn a_core_stays_there_for_its_jobs() {
    for (schedule, stays) in [("0 10 * * *", true), ("manual", false)] {
        let mut room = Room::new();
        room.job("it", schedule, "");
        room.passes(Duration::from_secs(20));
        let window = room.window.clone();
        room.desk.leaves(&window);
        room.passes(HOUR);
        assert_eq!((room.desk.core.next_deadline().is_some(), room.running().len()), (stays, usize::from(stays)), "{schedule}");
    }
}

#[test]
fn every_begins_again_at_the_end() {
    let mut room = Room::new();
    room.job("often", "every 30m", "");
    room.passes(30 * MINUTE + Duration::from_secs(20));
    assert_eq!(room.running(), ["often"]);
    room.passes(10 * MINUTE);
    room.ends("often", RunStatus::Ok);
    let next = room.row("often").next.unwrap();
    assert_eq!(next.ms() - room.now().ms(), 30 * 60_000);
}

/// The first reason that holds is the one that is told: each of these has all that come after it, too.
#[test]
fn a_time_that_passes_says_the_first_reason() {
    let reasons = ["paused", "asleep", "outside hours", "limit reached", "previous run still going"];
    for (first, reason) in reasons.into_iter().enumerate() {
        let mut room = Room::new();
        room.job("it", "0 11 * * *", if first <= 2 { "hours: 20-21\n" } else { "" });
        room.passes(20 * Duration::from_secs(1));
        let run = room.runs_now("it").unwrap().run.unwrap();
        if first <= 3 {
            room.limits(JobSetLimits { day_usd: Some(1.), ..NO_LIMITS });
            room.desk.does(|cx| charge(cx, &run, Some(1.)));
        }
        if first == 0 {
            room.asks(JobPause { which: ALL }).unwrap();
            // (its run had not begun: it ends with that, and another time is still due)
        }
        room.is(march(2, if first <= 1 { 15 } else { 11 }, 0));
        let told = room.recent("it");
        assert_eq!(told[0], format!("2026-03-02 11:00 skipped ({reason})"), "{told:?}");
        assert!(room.row("it").next.unwrap() > room.now());
    }
}

#[test]
fn the_same_reason_again_is_one_line_with_a_count() {
    let mut room = Room::new();
    room.job("it", "0 11 * * *", "hours: 20-21\n");
    room.passes(Duration::from_secs(20));
    for day in 2..5 {
        room.is(march(day, 11, 0));
    }
    assert_eq!(room.recent("it"), ["2026-03-04 11:00 skipped (outside hours) ×3"]);
    room.is(march(5, 15, 0));
    room.is(march(6, 11, 0));
    assert_eq!(room.recent("it"), ["2026-03-06 11:00 skipped (outside hours)", "2026-03-05 11:00 skipped (asleep)", "2026-03-04 11:00 skipped (outside hours) ×3"]);
}

#[test]
fn it_may_start_late_by_half_of_the_time_to_the_next() {
    for (late, runs) in [(29, true), (31, false)] {
        let mut room = Room::new();
        room.job("hourly", "0 * * * *", "");
        room.passes(Duration::from_secs(20));
        room.shows(march(2, 10, late));
        room.passes(Duration::from_secs(20));
        assert_eq!(!room.running().is_empty(), runs, "{late} minutes late");
    }
}

/// It showed another year when the machine started. By a little it is set back all the time, and nothing comes twice by that.
#[test]
fn a_clock_that_was_wrong_holds_no_job_up() {
    let mut room = Room::new();
    room.is(date(2030, 1, 7).at(9, 0, 0, 0));
    room.job("daily", "0 10 * * *", "");
    room.job("often", "every 30m", "");
    room.passes(LOOK);
    room.is(march(2, 9, 59));
    room.passes(MINUTE);
    assert_eq!(room.running(), ["daily"]);
    room.ends("daily", RunStatus::Ok);
    room.is(march(2, 9, 59));
    room.passes(2 * MINUTE);
    assert_eq!((room.running(), room.ended("daily").len()), (vec![], 1));
    room.passes(30 * MINUTE);
    assert_eq!(room.running(), ["often"]);
}

#[test]
fn every_after_a_future_end_keeps_one_due_time_across_scans() {
    for restart in [false, true] {
        let mut room = Room::new();
        room.is(date(2030, 1, 7).at(9, 0, 0, 0));
        room.job("often", "every 1m", "");
        room.passes(LOOK);
        room.runs_now("often").unwrap();
        if restart {
            room.desk.restart(Ends::PowerCut);
            room.window = room.desk.window();
            room.knows();
        } else {
            room.ends("often", RunStatus::Ok);
        }
        room.is(march(2, 9, 0));
        let due = room.row("often").next.unwrap();
        room.passes(3 * LOOK);
        assert_eq!(room.row("often").next, Some(due));
        room.passes(3 * LOOK);
        assert_eq!(room.running(), ["often"]);
        assert_eq!(room.row("often").current.unwrap().scheduled, Some(due));
        assert_eq!(room.runs().len(), 2);
    }
}

/// Deckhand wasn't there, or the machine slept.
#[test]
fn what_was_due_before_this_core_is_told_as_closed() {
    let mut room = Room::new();
    room.job("daily", "0 11 * * *", "");
    room.passes(Duration::from_secs(20));
    room.shows(march(2, 15, 0));
    room.desk.restart(Ends::Killed);
    room.window = room.desk.window();
    room.knows();
    assert_eq!(room.recent("daily"), ["2026-03-02 11:00 skipped (closed)"]);
}

#[test]
fn who_waits_starts_in_the_order_of_their_times() {
    let mut room = Room::new();
    room.limits(JobSetLimits { at_once: Some(1), ..NO_LIMITS });
    room.job("a-late", "3 10 * * *", "hours: 10-10\n");
    room.job("b-early", "2 10 * * *", "hours: 10-10\n");
    room.job("c-first", "1 10 * * *", "");
    room.job("d-off", "2 10 * * *", "");
    room.job("e-other", "2 10 * * *", "");
    room.job("f-gone", "2 10 * * *", "");
    room.passes(Duration::from_secs(20));
    room.is(march(2, 10, 0));
    room.passes(5 * MINUTE);
    assert_eq!((room.running(), room.waiting().len()), (vec!["c-first".into()], 5));
    let row = room.row("b-early");
    // Its time isn't used up by that.
    assert!(row.queued && row.next.unwrap() < room.now());

    // Meanwhile one is switched off, one gets another time, and one is gone: none of these runs for what it was due.
    let off = room.says("d-off").unwrap().replace("enabled: true", "enabled: false");
    room.has("d-off", off);
    room.job("e-other", "0 23 * * *", "");
    files(&room.desk).delete(format!("{NOTES}/f-gone.md"));
    room.passes(LOOK);
    room.ends("c-first", RunStatus::Ok);
    assert_eq!((room.running(), room.waiting()), (vec!["b-early".into()], vec!["a-late".into()]));
    // A pause it is asked for.
    room.asks(JobPause { which: one("a-late") }).unwrap();
    room.ends("b-early", RunStatus::Ok);
    assert_eq!((room.running(), room.waiting()), (vec![], vec![]));
    assert_eq!(room.recent("a-late"), ["2026-03-02 10:03 skipped (paused)"]);
    assert_eq!((room.ended("d-off"), room.ended("e-other"), room.ended("f-gone")), (vec![], vec![], vec![]));
}

/// A new core asks anew whether it is too late.
#[test]
fn who_waited_is_still_due_after_a_crash() {
    let mut room = Room::new();
    room.limits(JobSetLimits { at_once: Some(1), ..NO_LIMITS });
    room.job("a", "0 10 * * *", "");
    room.job("b", "1 10 * * *", "");
    room.passes(Duration::from_secs(20));
    room.is(march(2, 10, 0));
    room.passes(2 * MINUTE);
    assert_eq!((room.running(), room.waiting()), (vec!["a".into()], vec!["b".into()]));
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    // The one that had its place has used up its time, and isn't started again.
    assert_eq!(room.ended("a"), [RunStatus::Unknown]);
    assert!(room.running().is_empty());
    room.knows();
    assert_eq!(room.running(), ["b"]);
    assert!(!room.row("a").paused);
    assert!(room.recent("a")[0].contains("wasn't started again"), "{:?}", room.recent("a"));
}

/// Each of these has nothing beside it that would have to be on the drive, too.
#[test]
fn a_power_cut_takes_back_no_skip_no_run_and_no_end() {
    let mut room = Room::new();
    room.job("skipped", "0 11 * * *", "");
    room.job("by-hand", "manual", "");
    room.passes(LOOK);
    room.asks(JobPause { which: ALL }).unwrap();
    room.is(march(2, 11, 0));
    assert_eq!(room.desk.model()[Jobs].jobs.get(&id("skipped")).unwrap().recent.len(), 1);
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    // (before it has looked, and it wouldn't be too late yet)
    room.asks(JobResume { which: ALL }).unwrap();
    room.knows();
    assert_eq!(room.running(), Vec::<String>::new());
    room.runs_now("by-hand").unwrap();
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    room.knows();
    assert_eq!(room.ended("by-hand"), [RunStatus::Unknown]);
    room.runs_now("by-hand").unwrap();
    room.ends("by-hand", RunStatus::Ok);
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    room.knows();
    assert_eq!(room.row("by-hand").last.unwrap().status, RunStatus::Ok);
}

#[test]
fn a_job_with_one_time_that_is_skipped_is_used_up() {
    let mut room = Room::new();
    room.job("once", "at 2026-03-02 10:00", "");
    room.passes(Duration::from_secs(20));
    assert!(room.row("once").next.is_some());
    room.is(march(2, 13, 0));
    assert_eq!(room.recent("once"), ["2026-03-02 10:00 skipped (asleep)"]);
    assert_eq!(room.says("once").unwrap(), on("once", "at 2026-03-02 10:00", "").replace("enabled: true", "enabled: false"));

    // Also if its note says that it is on: whoever writes that, or if it couldn't be written.
    room.job("once", "at 2026-03-02 10:00", "");
    files(&room.desk).mode(format!("{NOTES}/once.md"), 0o444);
    room.shows(march(2, 9, 0));
    room.passes(2 * HOUR);
    assert_eq!((room.running(), room.ended("once"), room.row("once").next), (vec![], vec![], None));
    // Another time is another one.
    files(&room.desk).mode(format!("{NOTES}/once.md"), 0o644);
    room.job("once", "at 2026-03-02 12:00", "");
    room.is(march(2, 12, 0));
    assert_eq!(room.running(), ["once"]);
    // It goes on, though its note is switched off now.
    room.passes(MINUTE);
    assert!(!room.row("once").enabled && room.running() == ["once"]);
}
/// Clocks go from 2:00 to 3:00 on that day.
#[test]
fn a_time_that_there_isnt_is_told() {
    let mut room = Room::new();
    room.job("never", "at 2026-03-29 02:30", "");
    room.passes(Duration::from_secs(20));
    let row = room.row("never");
    assert!(row.broken.unwrap().as_str().contains("no such time") && row.next.is_none());
    assert_eq!(room.runs_now("never").unwrap_err(), ErrorCode::NotNow);
}

#[test]
fn resuming_one_begins_now_and_resuming_all_changes_no_time() {
    let mut room = Room::new();
    room.job("a", "every 30m", "");
    room.passes(Duration::from_secs(20));
    // Three failures pause it.
    for n in 1..=3 {
        assert!(!room.row("a").paused);
        room.runs_now("a").unwrap();
        room.ends("a", RunStatus::CheckFailed);
        assert_eq!(room.desk.model()[Jobs].jobs.get(&id("a")).unwrap().failures, n);
    }
    let row = room.row("a");
    assert_eq!((row.paused, row.paused_why.unwrap().as_str()), (true, "3 failures in a row"));
    room.asks(JobPause { which: ALL }).unwrap();
    room.passes(45 * MINUTE);
    let next = room.row("a").next;
    room.asks(JobResume { which: ALL }).unwrap();
    assert!(room.row("a").paused && room.row("a").next == next);
    // What it missed isn't caught up.
    room.asks(JobResume { which: one("a") }).unwrap();
    let row = room.row("a");
    assert!(!row.paused && row.next.unwrap() > room.now() && room.running().is_empty());
    assert_eq!(room.desk.model()[Jobs].jobs.get(&id("a")).unwrap().failures, 0);
}

/// What counts as a failure, and what ends the row of them.
#[test]
fn which_ends_are_failures() {
    use RunStatus as S;
    let table = [
        (S::Failed, 2),
        (S::Timeout, 2),
        (S::Looping, 2),
        (S::Stalled, 2),
        (S::CheckFailed, 2),
        (S::OverLimit, 1),
        (S::Stopped, 1),
        (S::StoppedByPause, 1),
        (S::StoppedByUpdate, 1),
        (S::Unknown, 1),
        (S::Ok, 0),
        (S::NeedsYou, 0),
        (S::Quiet, 0),
        (S::Unchanged, 0),
    ];
    let mut room = Room::new();
    room.limits(JobSetLimits { failures: Some(100), ..NO_LIMITS });
    for (nth, (status, failures)) in table.into_iter().enumerate() {
        let job = format!("j{nth}");
        room.job(&job, "manual", "");
        room.passes(Duration::from_secs(11));
        for status in [S::Failed, status] {
            room.runs_now(&job).unwrap();
            room.ends(&job, status);
        }
        assert_eq!(room.desk.model()[Jobs].jobs.get(&id(&job)).unwrap().failures, failures, "{status:?}");
    }
}

#[test]
fn a_folder_that_is_gone_pauses_the_job_and_leaves_a_run() {
    let mut room = Room::new();
    room.job("lost", "0 10 * * *", "folder: /w/gone\n");
    room.passes(Duration::from_secs(20));
    room.is(march(2, 10, 0));
    let row = room.row("lost");
    assert_eq!((room.ended("lost"), row.paused, row.last.unwrap().status), (vec![RunStatus::FolderMissing], true, RunStatus::FolderMissing));
    assert!(room.running().is_empty() && row.next.unwrap() > room.now());
}

#[test]
fn a_run_goes_on_only_with_its_note_and_unpaused() {
    let begin = |by_hand_while: &str| {
        let mut room = Room::new();
        room.job("it", "manual", "");
        room.passes(Duration::from_secs(20));
        if by_hand_while == "paused" {
            room.asks(JobPause { which: one("it") }).unwrap();
        }
        let run = room.runs_now("it").unwrap().run.unwrap();
        // (its first step has begun)
        room.desk.does(|cx| {
            let child = Some(cx.new_child());
            let run = cx.model[Jobs].runs.change(&run).unwrap();
            (run.child, run.owes) = (child, BTreeSet::new());
        });
        (room, run)
    };
    let may = |room: &Room, run| may_go_on(room.desk.model(), run).map_err(|(status, _)| status);
    let (mut room, run) = begin("");
    assert_eq!(may(&room, &run), Ok(()));
    // What it says can be put right meanwhile.
    let text = room.says("it").unwrap();
    room.has("it", text.replace("Say so.", "Say this."));
    room.passes(Duration::from_secs(11));
    assert_eq!(may(&room, &run), Ok(()));
    room.asks(JobPause { which: one("it") }).unwrap();
    assert_eq!(may(&room, &run), Err(RunStatus::StoppedByPause));
    // Other steps, and that counts first.
    room.has("it", text.replace("## Prompt", "## Script\n```\nls\n```\n## Prompt"));
    room.passes(Duration::from_secs(11));
    assert_eq!(may(&room, &run), Err(RunStatus::Failed));

    // What the user passed by hand counts for all of its steps, and no other pause does.
    let (mut room, run) = begin("paused");
    assert_eq!(may(&room, &run), Ok(()));
    room.asks(JobPause { which: ALL }).unwrap();
    assert_eq!(may(&room, &run), Err(RunStatus::StoppedByPause));
}

#[test]
fn only_the_user_runs_one_that_is_paused_or_off_and_nobody_passes_the_rest() {
    let mut room = Room::new();
    room.job("off", "manual", "");
    let off = room.says("off").unwrap().replace("enabled: true", "enabled: false");
    room.has("off", off);
    for job in ["paused", "free", "other"] {
        room.job(job, "manual", "");
    }
    room.has("broken", "---\nid: broken\nenabled: true\nschedule: soon\n---\n## Prompt\nx\n");
    room.passes(Duration::from_secs(20));
    room.asks(JobPause { which: one("paused") }).unwrap();
    room.desk.may(1, Level::Free, Some(Reach::AllLocal));
    let mut agent = room.desk.agent(1, Level::Free);
    room.desk.may(1, Level::Free, Some(Reach::AllLocal));
    let mut by_agent = |room: &mut Room, job: &str| room.asked(&mut agent, JobRun { job: id(job) }).map(|_| ()).map_err(|why| why.code());
    assert_eq!((by_agent(&mut room, "off"), by_agent(&mut room, "paused")), (Err(ErrorCode::UserOnly), Err(ErrorCode::UserOnly)));
    assert_eq!(by_agent(&mut room, "free"), Ok(()));
    for job in ["off", "paused"] {
        assert!(room.runs_now(job).is_ok(), "{job}");
    }
    assert_eq!(room.runs_now("off").unwrap_err(), ErrorCode::NotNow);
    assert_eq!((room.runs_now("broken").unwrap_err(), room.runs_now("none").unwrap_err()), (ErrorCode::NotNow, ErrorCode::NotFound));
    room.limits(JobSetLimits { at_once: Some(3), ..NO_LIMITS });
    assert_eq!(room.runs_now("other").unwrap_err(), ErrorCode::QueueFull);
    // (and it doesn't wait for a place)
    assert_eq!(room.waiting(), Vec::<String>::new());
    let run = room.runs()[0].0.clone();
    room.limits(JobSetLimits { at_once: Some(0), month_usd: Some(1.), ..NO_LIMITS });
    room.desk.does(|cx| charge(cx, &run, Some(1.)));
    assert_eq!(room.runs_now("other").unwrap_err(), ErrorCode::NotNow);
    room.limits(JobSetLimits { month_usd: Some(0.), ..NO_LIMITS });
    room.asks(JobPause { which: ALL }).unwrap();
    assert_eq!(room.runs_now("other").unwrap_err(), ErrorCode::NotNow);
    room.asks(JobResume { which: ALL }).unwrap();
    assert!(room.runs_now("other").is_ok());
}
/// What was written a moment ago, by any program.
#[test]
fn run_now_reads_the_note_as_it_is() {
    let mut room = Room::new();
    room.job("it", "manual", "");
    room.passes(Duration::from_secs(20));
    let text = room.says("it").unwrap().replace("Say so.", "Say this.");
    room.has("it", text.clone());
    room.runs_now("it").unwrap();
    assert_eq!(room.runs()[0].1.note, super::super::hash_of(&text));
}

#[test]
fn what_runs_can_be_stopped() {
    let mut room = Room::new();
    for job in ["a", "b", "c"] {
        room.job(job, "manual", "");
    }
    room.passes(Duration::from_secs(20));
    assert_eq!(room.asks(JobStop { which: one("a") }).unwrap_err().code(), ErrorCode::NotNow);
    room.runs_now("a").unwrap();
    room.runs_now("b").unwrap();
    assert_eq!(room.asks(JobStop { which: one("a") }).unwrap().count.get(), 1);
    assert_eq!((room.running(), room.ended("a")), (vec!["b".to_string()], vec![RunStatus::Stopped]));
    room.runs_now("c").unwrap();
    // One whose program runs has to end first. Then it counts as stopped, whatever it says.
    let run = room.runs().into_iter().find(|(_, run)| run.job == id("c") && run.runs()).unwrap().0;
    room.desk.does(|cx| {
        let child = Some(cx.new_child());
        let run = cx.model[Jobs].runs.change(&run).unwrap();
        (run.child, run.owes) = (child, BTreeSet::new());
    });
    assert_eq!(room.asks(JobStop { which: ALL }).unwrap().count.get(), 2);
    assert_eq!(room.running(), ["c"]);
    room.ends("c", RunStatus::Failed);
    assert_eq!((room.ended("c"), room.desk.model()[Jobs].jobs.get(&id("c")).unwrap().failures), (vec![RunStatus::Stopped], 0));
}

#[test]
fn what_was_spent_counts_until_its_month_is_over() {
    let mut room = Room::new();
    room.job("dear", "manual", "");
    room.passes(Duration::from_secs(20));
    let run = room.runs_now("dear").unwrap().run.unwrap();
    room.desk.does(|cx| charge(cx, &run, Some(2.)));
    // (what comes late takes nothing away)
    room.desk.does(|cx| charge(cx, &run, Some(1.)));
    room.ends("dear", RunStatus::Ok);
    assert_eq!(room.row("dear").last.unwrap().cost_usd, Some(2.));
    // Its note, its run and its job go.
    files(&room.desk).delete(format!("{NOTES}/dear.md"));
    room.desk.does(|cx| {
        cx.model[Jobs].runs.remove(&run);
        cx.model[Jobs].jobs.remove(&id("dear"));
    });
    room.job("cheap", "manual", "");
    room.limits(JobSetLimits { month_usd: Some(2.), ..NO_LIMITS });
    let mut can = |at: DateTime, limits: JobSetLimits| {
        room.limits(limits);
        room.is(at);
        let can = room.runs_now("cheap").is_ok();
        if can {
            room.asks(JobStop { which: ALL }).unwrap();
        }
        can
    };
    let most = |day, week, month| JobSetLimits { day_usd: Some(day), week_usd: Some(week), month_usd: Some(month), ..NO_LIMITS };
    assert_eq!([can(march(2, 12, 0), most(2., 0., 0.)), can(march(3, 0, 1), most(2., 0., 0.))], [false, true]);
    assert_eq!([can(march(8, 23, 0), most(0., 2., 0.)), can(march(9, 0, 1), most(0., 2., 0.))], [false, true]);
    assert_eq!([can(march(31, 23, 0), most(0., 0., 2.)), can(march(31, 23, 0), most(0., 0., 2.01))], [false, true]);
    assert!(can(date(2026, 4, 1).at(0, 1, 0, 0), most(0., 0., 2.)));
    // Kept through the retention cushion (so a brief clock jump doesn't discard March), then purged once well past.
    room.is(date(2026, 4, 8).at(12, 0, 0, 0));
    assert!(room.desk.model()[Jobs].spending.get(&run).is_some());
    room.is(date(2026, 6, 5).at(12, 0, 0, 0));
    assert!(room.desk.model()[Jobs].spending.get(&run).is_none());
}
#[test]
fn nothing_that_costs_starts_while_nobody_knows_what_was_spent() {
    let mut room = Room::new();
    room.job("a", "0 10 * * *", "");
    room.job("b", "manual", "");
    room.passes(Duration::from_secs(20));
    let run = room.runs_now("b").unwrap().run.unwrap();
    room.desk.does(|cx| charge(cx, &run, None));
    room.ends("b", RunStatus::Failed);
    room.limits(JobSetLimits { month_usd: Some(100.), ..NO_LIMITS });
    assert_eq!(room.runs_now("b").unwrap_err(), ErrorCode::NotNow);
    room.is(march(2, 10, 0));
    assert_eq!((room.running(), room.recent("a")), (vec![], vec!["2026-03-02 10:00 skipped (spending unknown)".into()]));
    // Without a limit nobody has to know.
    room.limits(JobSetLimits { month_usd: Some(0.), ..NO_LIMITS });
    assert!(room.runs_now("b").is_ok());
    assert!(!room.desk.model()[Jobs].jobs.get(&id("a")).unwrap().recent.iter().any(|it| it.skipped == Some(Skip::LimitReached)));
}
/// A newer Deckhand wrote it. What it says could be more, so nothing runs by it.
#[test]
fn what_nobody_can_read_allows_less() {
    for (table, key) in [("job_rules", "null"), ("job_runs", "\"run_1\""), ("job_spending", "\"run_1\""), ("jobs", "\"a\"")] {
        let mut room = Room::new();
        room.job("a", "0 10 * * *", "");
        room.limits(JobSetLimits { month_usd: Some(100.), ..NO_LIMITS });
        room.desk.there.0.borrow_mut().store.insert((table.into(), key.into()), "{\"next\":7,\"paused\":7,\"usd\":\"much\"}".into());
        room.desk.restart(Ends::Killed);
        room.window = room.desk.window();
        room.knows();
        room.is(march(2, 10, 0));
        assert_eq!(room.running(), Vec::<String>::new(), "{table}");
        assert!(room.runs_now("a").is_err(), "{table}");
    }
}

/// Unreadable `job_runs` blocks `JobTrash`, unreadable `jobs` refuses `JobResume` with `CoreOutdated`,
/// and an unreadable `job_spending` row for a running job does not panic `state::check`.
#[test]
fn unread_rows_fail_closed_for_trash_resume_and_check() {
    // 1. Unread job_runs fails closed on JobTrash (and with at_once = 0).
    let mut room = Room::new();
    room.job("a", "manual", "");
    room.passes(LOOK);
    room.desk.there.0.borrow_mut().store.insert(("job_runs".into(), "\"run_future\"".into()), "{\"phase\":\"future\"}".into());
    room.desk.restart(Ends::Killed);
    room.window = room.desk.window();
    room.knows();
    let mut window = room.window.clone();
    room.desk.asks(&mut window, JobTrash { job: id("a") });
    let (ask, _, token) = room.desk.question(&mut window).expect("trash warning");
    room.desk.asks(&mut window, ConfirmAccept { ask, token });
    room.passes(Duration::ZERO);
    let finished: Vec<_> = room.desk.hears(&mut window).into_iter().filter(|it| matches!(it, CoreMessage::Finished(_))).collect();
    assert_eq!(answer::<JobTrash>(finished).unwrap().unwrap_err().code(), ErrorCode::CoreOutdated);
    assert!(room.says("a").is_some());

    // 2. Unread jobs row causes JobResume to return CoreOutdated instead of Ok(Done).
    let mut room = Room::new();
    room.job("a", "manual", "");
    room.passes(LOOK);
    room.desk.there.0.borrow_mut().store.insert(("jobs".into(), "\"a\"".into()), "{\"next\":7}".into());
    room.desk.restart(Ends::Killed);
    room.window = room.desk.window();
    room.knows();
    assert_eq!(room.asks(JobResume { which: one("a") }).unwrap_err().code(), ErrorCode::CoreOutdated);

    // 3. Unread job_spending row for an active running job does not panic state::check.
    let mut room = Room::new();
    room.job("a", "manual", "");
    room.passes(LOOK);
    let run = room.runs_now("a").unwrap().run.unwrap();
    room.desk.does(|cx| {
        let child = Some(cx.new_child());
        let run = cx.model[Jobs].runs.change(&run).unwrap();
        (run.child, run.owes) = (child, BTreeSet::new());
    });
    let key = serde_json::to_string(&run).unwrap();
    room.desk.there.0.borrow_mut().store.insert(("job_spending".into(), key), "{\"usd\":\"future\"}".into());
    room.desk.restart(Ends::Killed);
    // `restart` runs `check()` automatically; call it once more explicitly too.
    Jobs::check(room.desk.model());
}

/// Waiting jobs drain before newly due arrivals when a slot frees at the same time.
#[test]
fn waiting_job_is_not_jumped_by_simultaneous_new_arrival() {
    let mut room = Room::new();
    room.limits(JobSetLimits { at_once: Some(1), ..NO_LIMITS });
    room.job("a", "0 10 * * *", "");
    room.job("b", "1 10 * * *", "");
    room.job("c", "2 10 * * *", "");
    room.passes(LOOK);
    room.is(march(2, 10, 0));
    room.passes(MINUTE);
    assert_eq!((room.running(), room.waiting()), (vec!["a".into()], vec!["b".into()]));
    // Advance clock to 10:02 (so `c` is now due) right when `a` finishes.
    room.shows(march(2, 10, 2));
    room.ends("a", RunStatus::Ok);
    assert_eq!((room.running(), room.waiting()), (vec!["b".into()], vec!["c".into()]));
}

#[test]
fn queued_revision_survives_folder_changes_and_restart() {
    for action in ["rescan", "switch", "clear", "restart"] {
        for changed in [false, true] {
            let mut room = Room::new();
            room.limits(JobSetLimits { at_once: Some(1), ..NO_LIMITS });
            room.job("first", "0 10 * * *", "");
            room.job("waits", "1 10 * * *", "");
            room.passes(LOOK);
            room.is(march(2, 10, 0));
            room.passes(2 * MINUTE);
            assert_eq!((room.running(), room.waiting()), (vec!["first".into()], vec!["waits".into()]));
            let due = room.row("waits").next.unwrap();
            let folder = if action == "switch" { "/w/site" } else { NOTES };
            if action == "clear" {
                room.desk.does(|cx| notes_are_in(cx, None));
            }
            let old = room.says("waits").unwrap();
            let new = if changed { old.replace("## Prompt\n", "## Script\n```\necho hi\n```\n\n## Prompt\n") } else { old };
            files(&room.desk).put(format!("{folder}/waits.md"), new);
            if action == "restart" {
                room.desk.restart(Ends::PowerCut);
                room.window = room.desk.window();
                room.knows();
            } else {
                room.desk.does(|cx| notes_are_in(cx, Some(place(folder))));
                room.passes(LOOK);
                if room.running().contains(&"first".to_string()) {
                    room.ends("first", RunStatus::Ok);
                }
            }
            assert_eq!(room.row("waits").current.and_then(|run| run.scheduled), (!changed).then_some(due), "{action} changed={changed}");
            assert!(room.waiting().is_empty() && room.ended("waits").is_empty());
        }
    }
}

#[test]
fn dequeue_revalidates_hours_and_spending() {
    // Hours window closing while waiting skips on dequeue instead of starting outside hours.
    let mut room = Room::new();
    room.limits(JobSetLimits { at_once: Some(1), ..NO_LIMITS });
    room.job("first", "0 10 * * *", "");
    room.job("hours", "1 10 * * *", "hours: 10-10\n");
    room.passes(LOOK);
    room.is(march(2, 10, 0));
    room.passes(2 * MINUTE);
    assert_eq!((room.running(), room.waiting()), (vec!["first".into()], vec!["hours".into()]));
    room.is(march(2, 11, 30));
    room.ends("first", RunStatus::Ok);
    assert!(room.running().is_empty() && room.waiting().is_empty());
    assert_eq!(room.recent("hours"), ["2026-03-02 10:01 skipped (outside hours)"]);

    // Spending limit reached while waiting skips on dequeue instead of starting over budget.
    let mut room = Room::new();
    room.limits(JobSetLimits { at_once: Some(1), day_usd: Some(1.), ..NO_LIMITS });
    room.job("first", "0 10 * * *", "");
    room.job("budget", "1 10 * * *", "");
    room.passes(LOOK);
    room.is(march(2, 10, 0));
    room.passes(2 * MINUTE);
    assert_eq!((room.running(), room.waiting()), (vec!["first".into()], vec!["budget".into()]));
    let first_run = room.runs().into_iter().find(|(_, r)| r.runs()).unwrap().0;
    room.desk.does(|cx| charge(cx, &first_run, Some(2.)));
    room.ends("first", RunStatus::Ok);
    assert!(room.running().is_empty() && room.waiting().is_empty());
    assert_eq!(room.recent("budget"), ["2026-03-02 10:01 skipped (limit reached)"]);
}

/// When startup recovery ends an interrupted `every` run as `Unknown` before notes are scanned,
/// the subsequent scan advances `next` from the recovered end instead of keeping the stale provisional `next`.
#[test]
fn every_schedule_recalculates_from_recovered_end_after_restart() {
    let mut room = Room::new();
    room.job("often", "every 30m", "");
    room.passes(30 * MINUTE + Duration::from_secs(20));
    assert_eq!(room.running(), ["often"]);
    let provisional = room.row("often").next.unwrap();
    // Advance wall clock by 20m and power-cut; recovery ends the run at ~09:50 while note cache is empty.
    room.shows(march(2, 9, 50));
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    assert_eq!(room.ended("often"), [RunStatus::Unknown]);
    room.knows();
    let recalculated = room.row("often").next.unwrap();
    assert!(recalculated.ms() > provisional.ms() + 15 * 60_000, "provisional={provisional:?}, recalculated={recalculated:?}");
    assert_eq!(recalculated.ms() - room.now().ms(), 30 * 60_000);
}

/// A brief forward wall-clock jump corrected back to the current month does not discard monthly spending.
#[test]
fn brief_forward_clock_jump_does_not_discard_monthly_spending() {
    let mut room = Room::new();
    room.job("dear", "manual", "");
    room.passes(LOOK);
    room.limits(JobSetLimits { month_usd: Some(2.), ..NO_LIMITS });
    let run = room.runs_now("dear").unwrap().run.unwrap();
    room.desk.does(|cx| charge(cx, &run, Some(2.)));
    room.ends("dear", RunStatus::Ok);
    assert_eq!(room.runs_now("dear").unwrap_err(), ErrorCode::NotNow);
    // Clock briefly jumps to April 8, then is corrected back to March 31.
    room.is(date(2026, 4, 8).at(12, 0, 0, 0));
    room.is(march(31, 12, 0));
    assert_eq!(room.runs_now("dear").unwrap_err(), ErrorCode::NotNow);
}

/// Mid-run `admit::charge` (both known USD and `None` unknown cost) survives a power cut before `ends()`.
#[test]
fn charged_spending_and_unknown_cost_survive_power_cut() {
    let mut room = Room::new();
    room.job("a", "manual", "");
    room.job("b", "manual", "");
    room.passes(LOOK);
    let r1 = room.runs_now("a").unwrap().run.unwrap();
    room.desk.does(|cx| charge(cx, &r1, Some(1.75)));
    room.desk.restart(Ends::PowerCut);
    room.window = room.desk.window();
    assert_eq!(room.desk.model()[Jobs].spending.get(&r1).and_then(|s| s.usd), Some(1.75));
    room.knows();
    let r2 = room.runs_now("b").unwrap().run.unwrap();
    room.desk.does(|cx| charge(cx, &r2, None));
    room.desk.restart(Ends::PowerCut);
    assert_eq!(room.desk.model()[Jobs].spending.get(&r2).map(|s| s.usd), Some(None));
}

/// Manual `JobRun` respects the initial startup login-environment wait just like scheduled runs.
#[test]
fn run_now_respects_startup_login_environment_wait() {
    let mut room = Room::without_notes();
    room.job("early", "manual", "");
    room.desk.does(|cx| notes_are_in(cx, Some(place(NOTES))));
    room.passes(Duration::from_secs(5));
    assert_eq!(room.runs_now("early").unwrap_err(), ErrorCode::NotNow);
    assert!(room.running().is_empty());
    room.passes(Duration::from_secs(6));
    assert!(room.runs_now("early").is_ok());
}

/// `RunId` generation uses 64-bit entropy and checks existing `runs`/`spending` keys to avoid same-second collisions.
#[test]
fn run_id_avoids_collision_in_same_second() {
    let mut room = Room::new();
    room.job("a", "manual", "");
    room.job("b", "manual", "");
    room.passes(LOOK);
    // Pre-insert the exact next RunId that would be drawn in this UTC second into `spending`.
    let mut probe = Room::new();
    probe.job("a", "manual", "");
    probe.job("b", "manual", "");
    probe.passes(LOOK);
    let predicted = probe.runs_now("a").unwrap().run.unwrap();
    // Suffix must be full 16 hex chars (64 random bits).
    let suffix = predicted.to_string().rsplit('-').next().unwrap().to_owned();
    assert_eq!(suffix.len(), 16, "{predicted}");

    room.desk.does(|cx| {
        let at = cx.now().wall;
        cx.model[Jobs].spending.insert(predicted.clone(), Spent { at, usd: Some(9.5) });
    });
    let actual = room.runs_now("a").unwrap().run.unwrap();
    assert_ne!(actual, predicted, "must not collide with existing spending key");
    assert_eq!(room.desk.model()[Jobs].spending.get(&predicted).unwrap().usd, Some(9.5));
    let second = room.runs_now("b").unwrap().run.unwrap();
    assert_ne!(second, actual);
    assert_ne!(second, predicted);
}

/// With no folder a queued occurrence is dormant. With one again it must still be within grace.
#[test]
fn clearing_notes_folder_leaves_no_active_wait() {
    let mut room = Room::new();
    room.limits(JobSetLimits { at_once: Some(1), ..NO_LIMITS });
    room.job("a", "0 10 * * *", "");
    room.job("b", "1 10 * * *", "");
    room.passes(LOOK);
    room.is(march(2, 10, 0));
    room.passes(2 * MINUTE);
    assert_eq!((room.running(), room.waiting()), (vec!["a".into()], vec!["b".into()]));
    room.desk.does(|cx| notes_are_in(cx, None));
    room.ends("a", RunStatus::Ok);
    assert!(room.running().is_empty());
    room.desk.does(|cx| {
        assert!(!Jobs::keeps_awake(cx.model, cx.now()));
        assert!(Jobs::next(cx.model, cx.now()).is_none());
    });
    room.shows(march(2, 15, 0));
    room.knows();
    assert!(room.running().is_empty() && room.waiting().is_empty());
    assert_eq!(room.recent("b"), ["2026-03-02 10:01 skipped (closed)"]);
}

#[test]
fn nothing_starts_before_the_users_environment_is_known_or_ten_seconds_are_over() {
    let mut room = Room::without_notes();
    room.job("early", "at 2026-03-02 09:00", "");
    room.desk.does(|cx| notes_are_in(cx, Some(place(NOTES))));
    room.passes(Duration::from_secs(9));
    assert_eq!(room.running(), Vec::<String>::new());
    room.passes(Duration::from_secs(3));
    assert_eq!(room.running(), ["early"]);
}
/// Nor without a clock on the wall.
#[test]
fn nothing_is_due_where_nobody_knows_the_time() {
    let mut room = Room::without_notes();
    room.job("lost", "0 10 * * *", "");
    files(&room.desk).delete("/etc/localtime");
    room.knows();
    room.is(march(2, 10, 0));
    assert_eq!((room.running(), room.row("lost").next), (vec![], None));
}

/// The core is killed after each thing that leaves it, from before a time is due until its run has a place. Whatever is left: no time
/// runs twice, one with one time never comes back, and what is stored can be gone on with.
#[test]
fn a_kill_at_any_step_repeats_nothing() {
    let mut killed = 0;
    for steps in 0.. {
        let mut room = Room::new();
        room.job("daily", "0 10 * * *", "");
        room.job("once", "at 2026-03-02 10:00", "");
        room.passes(Duration::from_secs(20));
        room.shows(march(2, 9, 59));
        room.desk.there.0.borrow_mut().lives = Some(steps);
        room.passes(3 * MINUTE);
        let is_dead = room.desk.there.0.borrow().is_dead;
        let seen: BTreeSet<_> = if is_dead { BTreeSet::new() } else { room.runs().into_iter().map(|(id, _)| id).collect() };
        room.desk.restart(if steps % 2 == 0 { Ends::Killed } else { Ends::PowerCut });
        room.window = room.desk.window();
        room.knows();
        room.passes(3 * MINUTE);
        for job in ["daily", "once"] {
            let runs: Vec<_> = room.runs().into_iter().filter(|(_, run)| run.job == id(job)).collect();
            assert_eq!(runs.len(), 1, "killed after {steps}: {runs:?}");
        }
        assert!(room.says("once").unwrap().contains("enabled: false"), "killed after {steps}");
        if !is_dead {
            assert!(seen.len() == 2 && room.running().is_empty(), "what was running isn't started again");
            break;
        }
        killed += 1;
    }
    assert!(killed > 3, "it was killed {killed} times");
}

#[derive(Debug, Clone)]
enum Do {
    Passes(u32),
    Sleeps(u32),
    Ends(usize, RunStatus),
    Pause(Option<usize>),
    Resume(Option<usize>),
    RunNow(usize),
    Stop(usize),
    Note(usize, &'static str, bool),
    Gone(usize),
    AtOnce(u32),
    Restart,
}
fn anything() -> impl Strategy<Value = Do> {
    let job = 0..3usize;
    prop_oneof![
        6 => (1..50u32).prop_map(Do::Passes),
        2 => (1..600u32).prop_map(Do::Sleeps),
        4 => (job.clone(), select(vec![RunStatus::Ok, RunStatus::Failed, RunStatus::OverLimit])).prop_map(|(job, status)| Do::Ends(job, status)),
        1 => proptest::option::of(job.clone()).prop_map(Do::Pause),
        2 => proptest::option::of(job.clone()).prop_map(Do::Resume),
        1 => job.clone().prop_map(Do::RunNow),
        1 => job.clone().prop_map(Do::Stop),
        3 => (job.clone(), select(vec!["every 1m", "* * * * *", "*/5 * * * *", "at 2026-03-02 09:20", "manual"]), prop::bool::weighted(0.8)).prop_map(|(job, schedule, on)| Do::Note(job, schedule, on)),
        1 => job.prop_map(Do::Gone),
        2 => (0..3u32).prop_map(Do::AtOnce),
        1 => Just(Do::Restart),
    ]
}
const JOBS: [&str; 3] = ["a", "b", "c"];
proptest! {
    #![proptest_config(ProptestConfig::with_cases(by_day(12)))]
    /// Whatever somebody does, in whatever order: no time runs twice, no more than allowed get a place, and nothing starts by itself while
    /// it is paused. (`state::check` looks after each turn.)
    #[test]
    fn no_order_of_things_runs_a_time_twice(all in prop::collection::vec(anything(), 1..25)) {
        let mut room = Room::new();
        for job in JOBS {
            room.job(job, "* * * * *", "");
        }
        room.passes(Duration::from_secs(11));
        for what in all {
            let before: BTreeSet<_> = room.runs().into_iter().filter(|(_, run)| !run.waits()).map(|(id, _)| id).collect();
            let was_paused = room.list().paused;
            match &what {
                Do::Passes(steps) => room.passes(Duration::from_secs(u64::from(*steps) * 5)),
                Do::Sleeps(seconds) => room.desk.there.0.borrow_mut().wall += i64::from(*seconds) * 1000,
                Do::Ends(job, status) => if room.running().contains(&JOBS[*job].to_string()) { room.ends(JOBS[*job], *status) },
                Do::Pause(job) => drop(room.asks(JobPause { which: job.map_or(ALL, |job| one(JOBS[job])) })),
                Do::Resume(job) => drop(room.asks(JobResume { which: job.map_or(ALL, |job| one(JOBS[job])) })),
                Do::RunNow(job) => drop(room.runs_now(JOBS[*job])),
                Do::Stop(job) => drop(room.asks(JobStop { which: one(JOBS[*job]) })),
                Do::Note(job, schedule, is_on) => room.has(JOBS[*job], on(JOBS[*job], schedule, "").replace("enabled: true", &format!("enabled: {is_on}"))),
                Do::Gone(job) => if room.says(JOBS[*job]).is_some() { files(&room.desk).delete(format!("{NOTES}/{}.md", JOBS[*job])) },
                Do::AtOnce(most) => room.limits(JobSetLimits { at_once: Some(*most), ..NO_LIMITS }),
                Do::Restart => {
                    room.desk.restart(Ends::PowerCut);
                    room.window = room.desk.window();
                    room.knows();
                }
            }
            let runs = room.runs();
            let mut times = BTreeSet::new();
            for (_, run) in &runs {
                prop_assert!(run.due.is_none_or(|due| times.insert((run.job.clone(), due))), "{:?} twice: {runs:?}", run.due);
                prop_assert!(!run.runs() || run.owes.contains(&Owed::Start));
            }
            let new: Vec<_> = runs.iter().filter(|(id, run)| !run.waits() && !before.contains(id)).collect();
            prop_assert!(!was_paused || new.is_empty() || matches!(what, Do::Resume(None)), "{new:?} while all were paused");
            let most = room.desk.model()[Jobs].rules.get(&()).map_or(0, |rules| rules.limits.at_once as usize);
            prop_assert!(most == 0 || new.is_empty() || new.iter().all(|(_, run)| !run.runs()) || room.running().len() <= most, "{:?} run, and {most} may", room.running());
        }
    }
}
