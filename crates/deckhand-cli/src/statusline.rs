//! `deckhand statusline`, which Claude Code runs for its status line in a tab of Deckhand's. The core hears how much of the plan is
//! used, from what comes in, and **nothing else of that.** Then the user's own status line runs as if Claude Code had started it: what
//! comes in, its output, its errors and its exit are the same.

use std::{
    env,
    io::Write,
    process::{Command, Stdio},
    time::{Duration, Instant},
};

use deckhand_client::Answer;
use deckhand_os::machine;
use deckhand_protocol::{
    agent::{Fact, LimitUse, UsageFact},
    command::agents::AgentReport,
    number::Serial,
    text::Wall,
};
use serde_json::Value;

use crate::{
    ask, edge,
    run::{DONE, FAILED},
};

pub const WORD: &str = "statusline";
/// The footer waits for it, each time. (To take back what a core doesn't answer takes a second more.)
const MOST: Duration = Duration::from_millis(1500);
/// It is set for the user's own, which can lead here again.
const DEPTH: &str = "DECKHAND_STATUSLINE_DEPTH";

pub fn run() -> u8 {
    let (began, until) = (machine::awake(), Instant::now() + MOST);
    let input = edge::input_until(until);
    if env::var_os(DEPTH).is_some_and(|depth| !depth.is_empty()) {
        return DONE;
    }
    let input = input.unwrap_or_default();
    let own = users_own(&input, began, until).filter(|own| !own.trim().is_empty());
    own.map_or(DONE, |own| shows(&own, &input))
}

/// The user's own, as the core knows it now. If that doesn't answer, the one from when the tab was started.
fn users_own(input: &[u8], began: u64, until: Instant) -> Option<String> {
    let usage = serde_json::from_slice(input).map_or(NOTHING, |input: Value| used(&input["rate_limits"]));
    let facts = if usage == NOTHING { vec![] } else { vec![Fact::Usage(usage)] };
    let report = AgentReport { facts, conversation: None, began: Serial::new(began), takes_news: None };
    let answer = edge::token().and_then(|_| ask::connect(until).ok()).and_then(|mut core| core.call(report, until).ok());
    match answer {
        // (without one, the user has none any more)
        Some(Answer::Done(done)) => done.reply.status_line.map(|own| own.into_string()),
        _ => env::var("DECKHAND_STATUSLINE_USER").ok(),
    }
}

const NOTHING: UsageFact = UsageFact { five_hour: None, seven_day: None, spend: None, spent_usd: None, limit_usd: None };
fn used(limits: &Value) -> UsageFact {
    // (Claude Code says seconds. After the year 3000 it isn't one)
    let resets = |limit: &Value| limit["resets_at"].as_f64().filter(|at| *at > 0. && *at < 32_503_680_000.).map(|at| Wall::at((at * 1000.) as i64));
    let limit = |name: &str| Some(LimitUse { percent: limits[name]["used_percentage"].as_f64()?, resets: resets(&limits[name]) });
    let dollars = |name: &str| limits["spend_limit"][name].as_f64();
    UsageFact { five_hour: limit("five_hour"), seven_day: limit("seven_day"), spend: limit("spend_limit"), spent_usd: dollars("used_usd"), limit_usd: dollars("limit_usd") }
}

/// It writes where this program would, so nothing of it goes through here.
fn shows(own: &str, input: &[u8]) -> u8 {
    let Ok(mut runs) = Command::new("/bin/sh").args(["-c", own]).env(DEPTH, "1").stdin(Stdio::piped()).spawn() else { return FAILED };
    // (it need not read it)
    let _ = runs.stdin.take().map(|mut to| to.write_all(input));
    runs.wait().ok().and_then(|ended| ended.code()).map_or(FAILED, |code| code as u8)
}
