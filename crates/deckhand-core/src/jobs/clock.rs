//! When a job is due. All of it goes by the minutes that a clock on the wall shows, one after the other: one that clocks go past is left
//! out, and one that they show twice counts the first time.

use std::time::Duration;

use deckhand_protocol::text::Wall;
use jiff::{
    Timestamp, ToSpan as _,
    civil::{Date, DateTime},
    tz::{AmbiguousOffset, TimeZone},
};

use super::note::{Cron, Schedule};

const GRACE_MIN: Duration = Duration::from_secs(2 * 60);
const GRACE_MAX: Duration = Duration::from_secs(2 * 60 * 60);
/// The 29th of February can be eight years away.
const CRON_DAYS_MAX: usize = 8 * 366;

/// None of it if `earlier` is the later one.
pub(super) fn between(earlier: Wall, later: Wall) -> Duration {
    Duration::from_millis(u64::try_from(later.ms() - earlier.ms()).unwrap_or(0))
}

/// What a clock there shows then.
pub(super) fn local(zone: &TimeZone, at: Wall) -> DateTime {
    let furthest = if at.ms() < 0 { Timestamp::MIN } else { Timestamp::MAX };
    zone.to_datetime(Timestamp::from_millisecond(at.ms()).unwrap_or(furthest))
}
/// When a clock there shows this for the first time. `None`: it never does.
pub(super) fn moment(zone: &TimeZone, shows: DateTime) -> Option<Wall> {
    let at = zone.to_ambiguous_timestamp(shows);
    if let AmbiguousOffset::Gap { .. } = at.offset() {
        return None;
    }
    at.earlier().ok().map(|at| Wall::at(at.as_millisecond()))
}
/// When this day began, this week (on Monday) and this month.
pub(super) fn periods(zone: &TimeZone, now: Wall) -> [Wall; 3] {
    let today = local(zone, now).date();
    let monday = today.saturating_sub(i64::from(today.weekday().to_monday_zero_offset()).days());
    let began = |day: Date| zone.to_ambiguous_timestamp(day.at(0, 0, 0, 0)).compatible().map_or(now, |at| Wall::at(at.as_millisecond()));
    [today, monday, today.first_of_month()].map(began)
}
/// Whether it may start in this hour. Both ends count, and from the later to the earlier one it is over midnight.
pub(super) fn is_in(hours: Option<(u8, u8)>, now: DateTime) -> bool {
    let hour = now.hour() as u8;
    hours.is_none_or(|(first, last)| if first <= last { (first..=last).contains(&hour) } else { hour >= first || hour <= last })
}

impl Cron {
    fn has_day(&self, day: Date) -> bool {
        let (fits_day, fits_weekday) = (has(self.days, day.day()), has(self.weekdays, day.weekday().to_sunday_zero_offset()));
        let fits = match (self.any_day, self.any_weekday) {
            (true, _) => fits_weekday,
            (_, true) => fits_day,
            _ => fits_day || fits_weekday,
        };
        fits && has(self.months, day.month())
    }
    /// The next one of its minutes after what a clock shows now, and never one that was shown before.
    fn next(&self, zone: &TimeZone, now: Wall) -> Option<Wall> {
        let shows = local(zone, now);
        let days = std::iter::successors(Some(shows.date()), |day| day.tomorrow().ok()).take(CRON_DAYS_MAX);
        let minutes = |day: Date| all_of(self.hours).flat_map(move |hour| all_of(self.minutes).map(move |minute| day.at(hour, minute, 0, 0)));
        let mut ahead = days.filter(|day| self.has_day(*day)).flat_map(minutes).filter(|minute| *minute > shows);
        ahead.find_map(|minute| moment(zone, minute).filter(|at| *at > now))
    }
}
fn has(set: u64, value: i8) -> bool {
    set >> value & 1 == 1
}
fn all_of(set: u64) -> impl Iterator<Item = i8> {
    (0..64).filter(move |value| has(set, *value))
}

impl Schedule {
    /// `ended`: the end of its last run. The time of an `at` can be past.
    pub(super) fn next(&self, zone: &TimeZone, now: Wall, ended: Option<Wall>) -> Option<Wall> {
        match self {
            Self::Manual => None,
            Self::Every(seconds) => {
                // (a clock that was set back since doesn't hold it up)
                let (from, every) = (ended.map_or(now, |ended| ended.min(now)), i64::from(*seconds) * 1000);
                let missed = (now.ms() - from.ms()) / every;
                Some(Wall::at(from.ms() + (missed + 1) * every))
            }
            Self::At(minute) => moment(zone, *minute),
            Self::Cron(cron) => cron.next(zone, now),
        }
    }
    /// Whether that is a time of its here: clocks can show another one than when it was worked out.
    pub(super) fn has(&self, zone: &TimeZone, at: Wall) -> bool {
        match self {
            Self::Manual => false,
            Self::Every(_) => true,
            Self::At(minute) => moment(zone, *minute) == Some(at),
            Self::Cron(cron) => cron.next(zone, Wall::at(at.ms() - 1)) == Some(at),
        }
    }
    /// How late it may still start: half of the time until its next one.
    pub(super) fn grace(&self, zone: &TimeZone, due: Wall) -> Duration {
        let next = match self {
            Self::Manual | Self::At(_) => None,
            Self::Every(seconds) => Some(Duration::from_secs((*seconds).into())),
            Self::Cron(cron) => cron.next(zone, due).map(|next| between(due, next)),
        };
        next.map_or(GRACE_MAX, |next| (next / 2).clamp(GRACE_MIN, GRACE_MAX))
    }
    /// As one reads it. `None`: it is best read as it is written.
    pub(super) fn words(&self) -> Option<String> {
        match self {
            Self::Manual => Some("Only when you run it".into()),
            Self::Every(seconds) => {
                let (much, unit) =
                    [(86_400, "day"), (3_600, "hour"), (60, "minute")].into_iter().find(|(unit, _)| seconds % unit == 0).map_or((*seconds, "second"), |(unit, name)| (seconds / unit, name));
                Some(if much == 1 { format!("Every {unit}") } else { format!("Every {much} {unit}s") })
            }
            Self::At(minute) => Some(format!("Once, on {}", minute.strftime("%-d %B %Y at %-H:%M"))),
            Self::Cron(cron) => cron.words(),
        }
    }
}
impl Cron {
    fn words(&self) -> Option<String> {
        const NAMES: [&str; 7] = ["Sundays", "Mondays", "Tuesdays", "Wednesdays", "Thursdays", "Fridays", "Saturdays"];
        let one = |set: u64| (set.count_ones() == 1).then_some(set.trailing_zeros());
        let is_daily = self.any_day && self.weekdays == 0x7f;
        if self.months != 0x1ffe {
            return None;
        }
        // (each so many of them, from 0 on and as often in every hour or day)
        let each = |set: u64, of: u32| (1..of).find(|n| of.is_multiple_of(*n) && set == (0..of).step_by(*n as usize).fold(0, |all, it| all | 1 << it));
        let many = |n: u32, unit: &str| if n == 1 { format!("Every {unit}") } else { format!("Every {n} {unit}s") };
        if let (true, Some(1), Some(minutes)) = (is_daily, each(self.hours, 24), each(self.minutes, 60)) {
            return Some(many(minutes, "minute"));
        }
        let minute = one(self.minutes)?;
        if let (true, Some(hours)) = (is_daily, each(self.hours, 24)) {
            return Some(many(hours, "hour") + &if minute == 0 { String::new() } else { format!(" at :{minute:02}") });
        }
        let hour = one(self.hours)?;
        let days = match self.weekdays {
            _ if is_daily => "Every day".into(),
            _ if self.any_weekday => format!("On day {} of each month", one(self.days)?),
            _ if !self.any_day => return None,
            0b011_1110 => "Weekdays".into(),
            0b100_0001 => "Weekends".into(),
            // (from Monday on)
            some => {
                let days: Vec<_> = (1..=7).map(|day| day % 7).filter(|day| has(some, *day)).map(|day| NAMES[day as usize]).collect();
                let (last, others) = days.split_last()?;
                if others.is_empty() { (*last).into() } else { format!("{} and {last}", others.join(", ")) }
            }
        };
        Some(format!("{days} at {hour}:{minute:02}"))
    }
}
