//! When a job is due, by clocks that change twice a year. A second way to say it, minute by minute, is what the first is held to.

use std::{collections::BTreeSet, time::Duration};

use deckhand_protocol::text::Wall;
use jiff::{
    civil::{DateTime, datetime},
    tz::TimeZone,
};
use proptest::prelude::*;

use super::{
    super::{
        Schedule,
        clock::{is_in, local, moment, periods},
    },
    by_day,
};

const BERLIN: &str = "CET-1CEST,M3.5.0,M10.5.0/3";
/// And New York, Lord Howe (which changes by half an hour), St. John's, and where clocks never change.
const ZONES: [&str; 5] = [BERLIN, "EST5EDT,M3.2.0,M11.1.0", "<+1030>-10:30<+11>-11,M10.1.0,M4.1.0", "NST3:30NDT,M3.2.0,M11.1.0", "UTC0"];
fn zone(rule: &str) -> TimeZone {
    TimeZone::posix(rule).unwrap()
}
fn schedule(text: &str) -> Schedule {
    Schedule::read(text).unwrap()
}
fn at(zone: &TimeZone, shows: DateTime) -> Wall {
    moment(zone, shows).unwrap_or_else(|| panic!("there is no {shows}"))
}
/// What clocks show each time that it is due, from there on.
fn next(text: &str, zone: &TimeZone, from: DateTime, times: usize) -> Vec<String> {
    let (schedule, first) = (schedule(text), schedule(text).next(zone, at(zone, from), None));
    let all = std::iter::successors(first, |last| schedule.next(zone, *last, None));
    all.take(times).map(|at| local(zone, at).strftime("%a %d.%m. %H:%M").to_string()).collect()
}

#[test]
fn days_of_a_cron_line() {
    let berlin = zone(BERLIN);
    let from = datetime(2026, 3, 1, 0, 0, 0, 0); // a Sunday
    let first = |text: &str| next(text, &berlin, from, 3);
    // 0 and 7 are both Sunday
    assert_eq!(first("0 7 * * 0"), ["Sun 01.03. 07:00", "Sun 08.03. 07:00", "Sun 15.03. 07:00"]);
    assert_eq!(first("0 7 * * 7"), first("0 7 * * 0"));
    assert_eq!(first("0 7 * * 5-7"), ["Sun 01.03. 07:00", "Fri 06.03. 07:00", "Sat 07.03. 07:00"]);
    // either of two that are limited, and the only one of one
    assert_eq!(first("0 7 3 * 1"), ["Mon 02.03. 07:00", "Tue 03.03. 07:00", "Mon 09.03. 07:00"]);
    assert_eq!(first("0 7 3 * *"), ["Tue 03.03. 07:00", "Fri 03.04. 07:00", "Sun 03.05. 07:00"]);
    // (`*/2` limits, though it begins with `*`)
    assert_eq!(first("0 7 */10 * 1"), ["Sun 01.03. 07:00", "Mon 02.03. 07:00", "Mon 09.03. 07:00"]);
    assert_eq!(next("0 0 29 2 *", &berlin, from, 2), ["Tue 29.02. 00:00", "Sun 29.02. 00:00"]);
    assert_eq!(first("0 0 31 2 *"), Vec::<String>::new());
    // strictly after now
    assert_eq!(next("0 7 * * *", &berlin, datetime(2026, 3, 1, 7, 0, 0, 0), 1), ["Mon 02.03. 07:00"]);
    assert_eq!(next("0 7 * * *", &berlin, datetime(2026, 3, 1, 6, 59, 59, 0), 1), ["Sun 01.03. 07:00"]);
}

#[test]
fn a_minute_that_clocks_leave_out_is_left_out_and_one_that_comes_twice_runs_once() {
    let berlin = zone(BERLIN);
    assert_eq!(next("30 2 * * *", &berlin, datetime(2026, 3, 27, 12, 0, 0, 0), 3), ["Sat 28.03. 02:30", "Mon 30.03. 02:30", "Tue 31.03. 02:30"]);
    assert_eq!(next("30 2 * * *", &berlin, datetime(2026, 10, 24, 12, 0, 0, 0), 2), ["Sun 25.10. 02:30", "Mon 26.10. 02:30"]);
    // (each hour: 2:00 comes twice, and counts the first time)
    assert_eq!(next("0 * * * *", &berlin, datetime(2026, 10, 25, 1, 30, 0, 0), 3), ["Sun 25.10. 02:00", "Sun 25.10. 03:00", "Sun 25.10. 04:00"]);
    // From within the second time, the first isn't found again.
    let second = Wall::at(at(&berlin, datetime(2026, 10, 25, 2, 10, 0, 0)).ms() + 3_600_000);
    assert_eq!(local(&berlin, second), datetime(2026, 10, 25, 2, 10, 0, 0));
    assert_eq!(local(&berlin, schedule("*/30 * * * *").next(&berlin, second, None).unwrap()), datetime(2026, 10, 25, 3, 0, 0, 0));
    // A time that there isn't is none.
    assert_eq!(schedule("at 2026-03-29 02:30").next(&berlin, Wall::at(0), None), None);
    assert!(schedule("at 2026-03-29 02:30").next(&TimeZone::UTC, Wall::at(0), None).is_some());
}

/// Every minute of the year, as clocks show it: due is each that fits, the first time that it is shown.
#[test]
#[ignore = "the same for long: five zone-years minute by minute"]
fn a_year_in_five_zones_minute_by_minute() {
    for (name, text) in ZONES.into_iter().zip(["30 2 * * *", "15 1,2 * * 0", "*/45 1-2 * * *", "1 0 1 * 1", "0 */6 * * 1-5"]) {
        let (zone, schedule) = (zone(name), schedule(text));
        let Schedule::Cron(cron) = &schedule else { unreachable!() };
        let begins = at(&zone, datetime(2026, 1, 1, 0, 0, 0, 0)).ms();
        let has = |set: u64, value: i8| set >> value & 1 == 1;
        let (mut shown, mut expected) = (BTreeSet::new(), vec![]);
        for minute in 1..365 * 24 * 60 {
            let now = Wall::at(begins + minute * 60_000);
            let shows = local(&zone, now);
            if !has(cron.minutes, shows.minute()) || !has(cron.hours, shows.hour()) {
                continue;
            }
            let (day, weekday) = (has(cron.days, shows.day()), has(cron.weekdays, shows.date().weekday().to_sunday_zero_offset()));
            let fits = if cron.any_day || cron.any_weekday { day && weekday } else { day || weekday };
            if fits && has(cron.months, shows.month()) && shown.insert(shows) {
                expected.push(now);
            }
        }
        let until = *expected.last().unwrap();
        let found: Vec<_> = std::iter::successors(schedule.next(&zone, Wall::at(begins), None), |last| schedule.next(&zone, *last, None)).take_while(|at| *at <= until).collect();
        assert_eq!(found, expected, "{text} in {name}");
        assert!(found.iter().all(|at| schedule.has(&zone, *at)) && !schedule.has(&zone, Wall::at(until.ms() + 60_000)));
    }
}

/// Fast default-tier oracle over DST spring-forward / fall-back windows (including Lord Howe's 30m shift), leap years, and year boundaries.
#[test]
fn dst_transitions_leap_year_and_year_boundaries_in_five_zones() {
    let windows = [
        (ZONES[0], "30 2 * * *", datetime(2026, 3, 28, 0, 0, 0, 0), 72 * 60),
        (ZONES[0], "30 2 * * *", datetime(2026, 10, 24, 0, 0, 0, 0), 72 * 60),
        (ZONES[1], "15 1,2 * * *", datetime(2026, 3, 7, 0, 0, 0, 0), 72 * 60),
        (ZONES[1], "15 1,2 * * *", datetime(2026, 10, 31, 0, 0, 0, 0), 72 * 60),
        (ZONES[2], "*/30 1-2 * * *", datetime(2026, 4, 4, 0, 0, 0, 0), 72 * 60),
        (ZONES[2], "*/30 1-2 * * *", datetime(2026, 10, 3, 0, 0, 0, 0), 72 * 60),
        (ZONES[3], "0 0-3 * * *", datetime(2026, 3, 7, 0, 0, 0, 0), 72 * 60),
        (ZONES[3], "0 0-3 * * *", datetime(2026, 10, 31, 0, 0, 0, 0), 72 * 60),
        (ZONES[4], "0 0 29 2 *", datetime(2028, 2, 28, 0, 0, 0, 0), 72 * 60),
        (ZONES[0], "0 0 1 1 *", datetime(2026, 12, 31, 0, 0, 0, 0), 72 * 60),
    ];
    let has = |set: u64, value: i8| set >> value & 1 == 1;
    for (name, text, start, minutes) in windows {
        let (zone, schedule) = (zone(name), schedule(text));
        let Schedule::Cron(cron) = &schedule else { unreachable!() };
        let begins = at(&zone, start).ms();
        let (mut shown, mut expected) = (BTreeSet::new(), vec![]);
        for minute in 1..=minutes {
            let now = Wall::at(begins + minute * 60_000);
            let shows = local(&zone, now);
            if !has(cron.minutes, shows.minute()) || !has(cron.hours, shows.hour()) {
                continue;
            }
            let (day, weekday) = (has(cron.days, shows.day()), has(cron.weekdays, shows.date().weekday().to_sunday_zero_offset()));
            let fits = if cron.any_day || cron.any_weekday { day && weekday } else { day || weekday };
            if fits && has(cron.months, shows.month()) && shown.insert(shows) {
                expected.push(now);
            }
        }
        assert!(!expected.is_empty(), "{text} in {name} from {start}");
        let until = *expected.last().unwrap();
        let found: Vec<_> = std::iter::successors(schedule.next(&zone, Wall::at(begins), None), |last| schedule.next(&zone, *last, None)).take_while(|at| *at <= until).collect();
        assert_eq!(found, expected, "{text} in {name} from {start}");
        assert!(found.iter().all(|at| schedule.has(&zone, *at)));
    }
}

#[test]
fn every_counts_from_the_last_end() {
    let (utc, now) = (TimeZone::UTC, Wall::at(1_000_000_000));
    let next = |ended: Option<i64>| schedule("every 30m").next(&utc, now, ended.map(|ago| Wall::at(now.ms() - ago * 60_000))).unwrap().ms() - now.ms();
    let minutes = 60_000;
    assert_eq!(next(None), 30 * minutes);
    assert_eq!(next(Some(10)), 20 * minutes);
    // what was missed isn't caught up
    assert_eq!(next(Some(30)), 30 * minutes);
    assert_eq!(next(Some(100)), 20 * minutes);
    // the clock was set back since
    assert_eq!(next(Some(-500)), 30 * minutes);
    assert_eq!(schedule("manual").next(&utc, now, None), None);
}

#[test]
fn how_late_it_may_start() {
    let berlin = zone(BERLIN);
    let due = at(&berlin, datetime(2026, 3, 2, 7, 0, 0, 0));
    for (text, minutes) in [("every 1m", 2), ("every 30m", 15), ("every 2d", 120), ("*/2 * * * *", 2), ("*/20 * * * *", 10), ("0 * * * *", 30), ("0 7 * * *", 120), ("at 2026-03-02 07:00", 120)] {
        assert_eq!(schedule(text).grace(&berlin, due), Duration::from_secs(minutes * 60), "{text}");
    }
}

#[test]
fn hours_have_both_ends_and_go_over_midnight() {
    let on = |hours, hour, minute| is_in(hours, datetime(2026, 3, 2, hour, minute, 0, 0));
    assert_eq!([on(Some((9, 17)), 8, 59), on(Some((9, 17)), 9, 0), on(Some((9, 17)), 17, 59), on(Some((9, 17)), 18, 0)], [false, true, true, false]);
    assert_eq!([on(Some((22, 6)), 21, 59), on(Some((22, 6)), 22, 0), on(Some((22, 6)), 6, 59), on(Some((22, 6)), 7, 0)], [false, true, true, false]);
    assert!(on(None, 3, 0) && on(Some((5, 5)), 5, 30) && !on(Some((5, 5)), 6, 0));
}

#[test]
fn a_week_begins_on_monday() {
    let berlin = zone(BERLIN);
    let began = |day| periods(&berlin, at(&berlin, datetime(2026, 3, day, 15, 0, 0, 0))).map(|at| local(&berlin, at).strftime("%d.%m. %H:%M").to_string());
    assert_eq!(began(1), ["01.03. 00:00", "23.02. 00:00", "01.03. 00:00"]);
    assert_eq!(began(2), ["02.03. 00:00", "02.03. 00:00", "01.03. 00:00"]);
    // (clocks changed on the 29th)
    assert_eq!(began(31), ["31.03. 00:00", "30.03. 00:00", "01.03. 00:00"]);
}

#[test]
fn a_schedule_as_one_reads_it() {
    for (text, words) in [
        ("manual", "Only when you run it"),
        ("every 30m", "Every 30 minutes"),
        ("every 1d", "Every day"),
        ("every 90s", "Every 90 seconds"),
        ("at 2027-01-31 09:00", "Once, on 31 January 2027 at 9:00"),
        ("0 9 * * *", "Every day at 9:00"),
        ("5 9 * * 1-5", "Weekdays at 9:05"),
        ("0 9 * * 6,7", "Weekends at 9:00"),
        ("0 9 * * 0,3", "Wednesdays and Sundays at 9:00"),
        ("30 8 * * 1,3,5", "Mondays, Wednesdays and Fridays at 8:30"),
        ("0 9 * * 0-7", "Every day at 9:00"),
        ("* * * * *", "Every minute"),
        ("*/5 * * * *", "Every 5 minutes"),
        ("0 */6 * * *", "Every 6 hours"),
        ("5 */6 * * *", "Every 6 hours at :05"),
        ("0 * * * *", "Every hour"),
        ("7 * * * *", "Every hour at :07"),
        ("0 9 1 * *", "On day 1 of each month at 9:00"),
    ] {
        assert_eq!(schedule(text).words().as_deref(), Some(words), "{text}");
    }
    for text in ["*/7 * * * *", "*/15 9 * * *", "0 */5 * * *", "0 9 1 * 1", "0 9 * 2 *", "0 9,17 * * *", "0 9 1,15 * *"] {
        assert_eq!(schedule(text).words(), None, "{text}");
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(by_day(32)))]
    /// Whatever the time, the next one is later, fits, and nothing between them does.
    #[test]
    fn it_goes_strictly_forward(which in 0..ZONES.len(), from in 1_700_000_000i64..1_900_000_000, minute in 0u32..60, hour in 0u32..24, days in 0u32..3) {
        let zone = zone(ZONES[which]);
        let text = format!("{minute} {hour} {} * {}", ["*", "1-7", "*/3"][days as usize], ["*", "1", "*"][days as usize]);
        let schedule = schedule(&text);
        let now = Wall::at(from * 1000);
        let next = schedule.next(&zone, now, None).unwrap();
        prop_assert!(next > now && schedule.has(&zone, next));
        let between = Wall::at(now.ms() + (next.ms() - now.ms()) / 2);
        prop_assert_eq!(schedule.next(&zone, between, None), Some(next));
        let shows = local(&zone, next);
        prop_assert_eq!((shows.minute() as u32, shows.hour() as u32, shows.second()), (minute, hour, 0));
    }
}
