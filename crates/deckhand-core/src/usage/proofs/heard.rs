//! What a tab's status line says, beside what is read in the background.

use super::*;

const WEEK_AND_SPEND: fn() -> Value = || json!({ "seven_day": { "percent": 20.0, "resets": NOON + 100_000_000 }, "spent_usd": 12.5, "limit_usd": 50.0 });

#[test]
fn a_tab_says_how_much_is_used_and_its_repeats_make_it_no_newer() {
    let mut world = World::new(&["claude", "claude-work"]);
    world.runs(1, "claude-work");
    world.tells(1, (40.0, 3600), WEEK_AND_SPEND());
    let row = world.row("claude-work");
    assert_eq!((row.credits.as_ref().map(Line::as_str), row.at), (Some("spend $12.50 of $50.00"), Some(Wall::at(NOON))));
    assert_eq!(world.limits("claude-work"), ["5h 40", "wk 20"]);
    assert_eq!(world.row("claude").at, None, "it is another account's");
    // It draws its line again. So does another tab, and that one says it for the first time.
    world.later(MINUTE);
    world.tells(1, (40.0, 3600), WEEK_AND_SPEND());
    assert_eq!(world.row("claude-work").at, Some(Wall::at(NOON)));
    world.tells(1, (41.0, 3600), json!({}));
    assert_eq!(world.row("claude-work").at, Some(Wall::at(NOON + 60_000)));
}

/// The one that is idle still shows an older share of the same five hours.
#[test]
fn within_one_window_a_share_never_goes_down() {
    let mut world = World::new(&["claude"]);
    world.runs(1, "claude");
    world.runs(2, "claude");
    world.tells(1, (40.0, 3600), json!({}));
    for (said, resets, shown) in [(30.0, 3600, "5h 40"), (30.0, 3660, "5h 40"), (50.0, 3600, "5h 50"), (10.0, 3661, "5h 10"), (3.0, 3661 + 18_000, "5h 3")] {
        world.tells(2, (said, resets), json!({}));
        assert_eq!(world.limits("claude"), [shown], "{said} until {resets}");
        // (the other one draws its line again)
        world.tells(1, (40.0, 3600), json!({}));
        assert_eq!(world.limits("claude"), [shown]);
    }
}

#[test]
fn while_a_tab_says_it_nobody_asks_in_the_background() {
    let mut world = World::shown(&["claude"]);
    world.prints("claude", &claude(&json!({ "five_hour": { "utilization": 1.0 } })));
    world.runs(1, "claude");
    world.tells(1, (40.0, 7200), json!({}));
    world.later(4 * MINUTE);
    assert!(world.asked().is_empty());
    world.tells(1, (41.0, 7200), json!({}));
    world.later(5 * MINUTE - Duration::from_secs(1));
    assert!(world.asked().is_empty(), "that is fresh for five minutes more");
    // It only repeats itself: so it is asked.
    world.tells(1, (41.0, 7200), json!({}));
    world.later(Duration::from_secs(1));
    world.answers("claude");
    // By hand it is asked however fresh that is.
    world.tells(1, (42.0, 7200), json!({}));
    world.refreshes();
    world.later(Duration::ZERO);
    assert_eq!(world.asked(), ["claude"]);
}

/// A background read brings the models, and a status line that was heard since it began is newer in all else.
#[test]
fn what_a_tab_said_meanwhile_is_newer_than_the_answer() {
    let mut world = World::shown(&["claude"]);
    let resets = |seconds: i64| jiff::Timestamp::from_millisecond(NOON + seconds * 1000).unwrap().to_string();
    let limits = json!({ "five_hour": { "utilization": 10.0, "resets_at": resets(3600) }, "seven_day_opus": { "utilization": 60.0, "resets_at": resets(600) } });
    world.prints("claude", &claude(&limits));
    world.runs(1, "claude");
    world.later(Duration::ZERO);
    world.tells(1, (100.0, 3600), json!({ "spend": { "percent": 25.0 } }));
    world.later(Duration::from_secs(20));
    world.answers("claude");
    assert_eq!(world.limits("claude"), ["5h 100", "Opus 60"]);
    let row = world.row("claude");
    assert_eq!((row.at, row.credits.as_ref().map(Line::as_str), row.plan.as_ref().map(Line::as_str)), (Some(Wall::at(NOON)), Some("spend 25%"), Some("max")));
    assert!(row.limit_reached && world.is_reached("claude"));
    // What comes from the tab leaves the model's limit there, with its own age: that one has begun anew since.
    world.shows(true, true);
    world.later(11 * MINUTE);
    world.tells(1, (100.0, 3601), json!({}));
    assert_eq!(world.limits("claude"), ["5h 100", "Opus ?"]);
    // The next read says all of it anew.
    world.shows(false, true);
    world.later(5 * MINUTE);
    world.answers("claude");
    assert_eq!(world.limits("claude"), ["5h 10", "Opus 60"]);
    assert!(!world.is_reached("claude"));
}

/// Without it nothing that a tab says counts, and what it said before is still true.
#[test]
fn a_status_line_that_is_off_isnt_heard() {
    let mut world = World::new(&["claude"]);
    world.runs(1, "claude");
    world.tells(1, (40.0, 3600), json!({}));
    assert_eq!(world.sets("claude", Some(false), None), Heard::Done);
    world.tells(1, (50.0, 3600), json!({}));
    assert_eq!(world.limits("claude"), ["5h 40"]);
    assert_eq!(world.sets("claude", Some(true), None), Heard::Done);
    world.tells(1, (60.0, 3600), json!({}));
    assert_eq!(world.limits("claude"), ["5h 60"]);
}

/// Codex has no status line. An agent of an account that nobody knows, and one of a harness without limits, say nothing here.
#[test]
fn only_a_harness_with_a_status_line_is_heard() {
    let mut world = World::new(&["codex"]);
    world.runs(1, "codex");
    world.runs(2, "claude-work");
    world.runs(3, "pi");
    (1..=3).for_each(|n| world.tells(n, (40.0, 3600), json!({})));
    assert!(world.desk.model()[Usage].known.is_empty());
}

#[test]
fn a_limit_is_reached_only_if_the_harness_says_so_and_until_it_begins_anew() {
    let mut world = World::shown(&["codex"]);
    let round = |world: &mut World, limits: Value| world.reads("codex", &codex("codex", "a", limits));
    round(&mut world, json!({ "primary": limit(100.0, 3600, 300) }));
    assert!(!world.is_reached("codex"), "red isn't used up");
    round(&mut world, json!({ "primary": limit(100.0, 3600, 300), "secondary": limit(100.0, 7200, 10_080), "rateLimitReachedType": "primary" }));
    assert!(world.is_reached("codex") && world.row("codex").limit_reached);
    world.shows(true, false);
    world.later(Duration::from_secs(7200 - 300 - 1));
    assert!(world.is_reached("codex"));
    world.later(Duration::from_secs(1));
    assert!(!world.is_reached("codex") && !world.row("codex").limit_reached, "both began anew");
}

/// An agent of this account was refused: nobody starts another one there. (Of Claude Code it can be one model alone.)
#[test]
fn an_agent_that_was_refused_says_it_for_its_account() {
    let mut world = World::shown(&["codex", "claude"]);
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(80.0, 3600, 300) })));
    world.prints("claude", &claude(&json!({ "five_hour": { "utilization": 80.0 } })));
    world.later(Duration::ZERO);
    world.answers("codex");
    world.answers("claude");
    world.runs(1, "codex");
    world.runs(2, "claude");
    world.shows(true, false);
    (1..=2).for_each(|n| world.hears(n, json!({ "fact": "quota_exhausted", "resets": NOON + 1_800_000 })));
    assert_eq!([world.is_reached("codex"), world.is_reached("claude")], [true, false]);
    world.later(30 * MINUTE);
    assert!(!world.is_reached("codex"));
}

/// `Fact::QuotaExhausted` is recorded even when Usage was never polled (or background polling is off).
#[test]
fn an_agent_that_was_refused_is_recorded_even_before_any_read() {
    let mut world = World::new(&["codex"]);
    world.runs(1, "codex");
    world.hears(1, json!({ "fact": "quota_exhausted", "resets": NOON + 1_800_000 }));
    assert!(world.is_reached("codex"));
    let row = world.row("codex");
    assert_eq!((row.state, row.at, row.limit_reached), (UsageState::NotRead(deckhand_protocol::view::NothingMore {}), None, true));

    // Persists across restart before reset, and clears when it expires.
    world.restarts(&["codex"]);
    assert!(world.is_reached("codex") && world.row("codex").limit_reached);
    world.later(30 * MINUTE);
    assert!(!world.is_reached("codex") && !world.row("codex").limit_reached);
}

/// `Fact::QuotaExhausted` on an older home of a merged Codex account is not masked by another home's newer read.
#[test]
fn a_refusal_on_an_older_home_of_a_merged_account_still_reaches_both() {
    let mut world = World::shown(&["codex", "codex-work"]);
    world.reads("codex", &codex("codex", "account-7f3", json!({ "primary": limit(5.0, 9 * 3600, 300) })));
    world.later(Duration::from_secs(1));
    world.reads("codex-work", &codex("codex-work", "account-7f3", json!({ "primary": limit(9.0, 9 * 3600, 300) })));
    world.shows(true, false);

    // Agent runs on the older-read home (`codex`) and hits quota exhaustion.
    world.runs(1, "codex");
    world.hears(1, json!({ "fact": "quota_exhausted", "resets": NOON + 1_800_000 }));
    assert!(world.is_reached("codex"));
    assert!(world.is_reached("codex-work"));
    assert!(world.row("codex").limit_reached);

    world.later(30 * MINUTE);
    assert!(!world.is_reached("codex") && !world.is_reached("codex-work") && !world.row("codex").limit_reached);
}

/// An already-expired `known.reached` is cleared at `Usage::start` before the first deadline runs.
#[test]
fn a_reached_limit_that_expired_while_stopped_is_clear_at_start() {
    let mut world = World::shown(&["codex"]);
    world.reads("codex", &codex("codex", "a", json!({ "primary": limit(100.0, 600, 300), "rateLimitReachedType": "primary" })));
    assert!(world.is_reached("codex") && world.row("codex").limit_reached);

    // Advance wall clock past reset and restart without running `Event::Deadline`.
    world.desk.there.0.borrow_mut().wall += 20 * 60_000;
    world.restarts(&["codex"]);
    assert!(!world.is_reached("codex"));
    assert!(!world.row("codex").limit_reached);
}

/// A fresh unrestricted read on one merged Codex home clears the shared refusal on its sibling too, so removing the first home never resurrects it.
#[test]
fn a_fresh_read_on_a_merged_home_clears_its_siblings_refusal() {
    let mut world = World::shown(&["codex", "codex-work"]);
    world.reads("codex", &codex("codex", "shared", json!({ "primary": limit(20.0, 600, 300) })));
    world.reads("codex-work", &codex("codex-work", "shared", json!({ "primary": limit(25.0, 600, 300) })));
    world.runs(1, "codex");
    world.hears(1, json!({ "fact": "quota_exhausted", "resets": NOON + 1_800_000 }));
    assert!(world.is_reached("codex") && world.is_reached("codex-work"));

    world.later(MINUTE);
    world.desk.asks(&mut world.window, UsageRefresh {});
    world.reads("codex", &codex("codex", "shared", json!({ "primary": limit(30.0, 600, 300) })));
    assert!(!world.is_reached("codex") && !world.is_reached("codex-work"));

    // Removing the first home must not resurrect a stale refusal on the remaining sibling.
    world.has(&["codex-work"]);
    assert!(!world.is_reached("codex-work") && !world.row("codex-work").limit_reached);
}

/// A Codex poll started before `quota_exhausted` cannot erase the newer refusal when its older unrestricted answer arrives later.
#[test]
fn a_poll_started_before_quota_exhausted_does_not_erase_it() {
    let mut world = World::shown(&["codex"]);
    world.runs(1, "codex");
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(10.0, 600, 300) })));
    world.later(Duration::ZERO);
    assert_eq!(world.asked(), ["codex"]);

    world.hears(1, json!({ "fact": "quota_exhausted", "resets": NOON + 1_800_000 }));
    assert!(world.is_reached("codex"));

    world.answers("codex");
    assert!(world.is_reached("codex") && world.row("codex").limit_reached);
}
