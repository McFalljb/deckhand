//! When to dial again after a lost link, and when to stop trying.

use std::time::{Duration, Instant};

use crate::Waits;

/// It begins with the first try, and counts those that worked for a while, too.
const MINUTE: Duration = Duration::from_secs(60);
/// A core that is there and doesn't get as far as showing something has so long. It may only be slow.
const GIVES_UP: Duration = Duration::from_secs(60);
/// One try counts for no more than this: a machine can sleep in the middle of one.
const TRY_MOST: Duration = Duration::from_secs(20);

#[derive(Debug)]
pub struct Redial {
    first: Duration,
    tries: u32,
    minute: Option<(Instant, u32)>,
    /// How long it waited last. 0: nothing was lost since a link worked.
    wait: Duration,
    /// How long all has taken since then.
    spent: Duration,
}

impl Redial {
    pub fn new(waits: &Waits) -> Self {
        Self { first: waits.again, tries: waits.tries, minute: None, wait: Duration::ZERO, spent: Duration::ZERO }
    }
    /// A link works.
    pub fn works(&mut self) {
        (self.wait, self.spent) = (Duration::ZERO, Duration::ZERO);
    }
    /// How long to wait after a link was lost, or never came to work. `took`: since there was a core. `None`: it is enough.
    pub fn next(&mut self, now: Instant, took: Duration) -> Option<Duration> {
        let (_, tries) = self.minute.get_or_insert((now, 0));
        *tries += 1;
        if let Some(minute) = &mut self.minute
            && now.saturating_duration_since(minute.0) >= MINUTE
        {
            *minute = (now, 1);
        }
        if !self.wait.is_zero() {
            self.spent += self.wait + took.min(TRY_MOST);
        }
        self.wait = (self.wait * 2).clamp(self.first, 16 * self.first);
        let is_enough = self.minute.is_some_and(|(_, tries)| tries > self.tries) || self.spent >= GIVES_UP;
        (!is_enough).then_some(self.wait)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn waits(redial: &mut Redial, now: &mut Instant, took: u64) -> Option<u128> {
        *now += Duration::from_secs(took);
        let wait = redial.next(*now, Duration::from_secs(took))?;
        *now += wait;
        Some(wait.as_millis())
    }

    #[test]
    fn it_waits_longer_each_time_and_tries_six_times_a_minute() {
        let (mut redial, mut now) = (Redial::new(&Waits::default()), Instant::now());
        let all: Vec<_> = (0..7).map(|_| waits(&mut redial, &mut now, 0)).collect();
        assert_eq!(all, [Some(250), Some(500), Some(1000), Some(2000), Some(4000), Some(4000), None]);
        // A core that comes up and dies at once doesn't get more of them by that.
        let (mut redial, mut now) = (Redial::new(&Waits::default()), Instant::now());
        for n in 0..7 {
            redial.works();
            assert_eq!(waits(&mut redial, &mut now, 1), (n < 6).then_some(250), "{n}");
        }
        redial.works();
        now += MINUTE;
        assert_eq!(waits(&mut redial, &mut now, 0), Some(250), "another minute");
    }

    #[test]
    fn a_slow_core_has_a_minute_and_sleep_doesnt_count() {
        let (mut redial, mut now) = (Redial::new(&Waits::default()), Instant::now());
        let tries = std::iter::from_fn(|| waits(&mut redial, &mut now, 15)).count();
        assert_eq!(tries, 4, "each time the views didn't come in 15 s");
        let (mut redial, mut now) = (Redial::new(&Waits::default()), Instant::now());
        assert!(waits(&mut redial, &mut now, 100_000).is_some(), "it had worked until then");
        assert!(waits(&mut redial, &mut now, 100_000).is_some());
    }
}
