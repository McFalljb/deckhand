//! When an account is asked, and what becomes of the answer.

use super::*;

fn read(world: &mut World, account: &str) -> (bool, Option<Wall>) {
    let row = world.row(account);
    (row.state == UsageState::Read(deckhand_protocol::view::NothingMore {}), row.at)
}

#[test]
fn nobody_is_asked_unless_this_machines_window_shows_it() {
    let mut world = World::new(&["claude"]);
    world.later(10 * MINUTE);
    assert!(world.asked().is_empty(), "nobody has said that they see anything");
    for (hidden, usage) in [(true, true), (false, false), (true, false)] {
        world.shows(hidden, usage);
        world.later(10 * MINUTE);
        assert!(world.asked().is_empty(), "hidden: {hidden}, usage: {usage}");
    }
    // Somebody elsewhere looks at it.
    let browser = world.desk.browser();
    world.desk.says(&browser, &facts(false, true));
    world.later(10 * MINUTE);
    assert!(world.asked().is_empty(), "a browser starts no program here");
    world.shows(false, true);
    world.later(Duration::ZERO);
    assert_eq!(world.asked(), ["claude"]);
}

/// A window that is gone shows nothing.
#[test]
fn nobody_is_asked_for_a_window_that_went() {
    let mut world = World::shown(&["codex"]);
    world.prints("codex", &codex("codex", "a", json!({})));
    world.later(Duration::ZERO);
    world.answers("codex");
    let other = world.desk.browser();
    world.desk.leaves(&world.window);
    world.later(10 * MINUTE);
    assert!(world.asked().is_empty());
    assert!(world.desk.model()[Usage].windows.is_empty());
    world.desk.leaves(&other);
}

#[test]
fn accounts_are_asked_one_after_the_other_every_five_minutes() {
    let mut world = World::shown(&["claude", "claude-work", "codex"]);
    world.prints("claude", &claude(&json!({ "five_hour": { "utilization": 40.0 } })));
    world.prints("claude-work", &claude(&json!({ "five_hour": { "utilization": 70.0 } })));
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(5.0, 60, 300) })));
    world.later(Duration::ZERO);
    for name in ["claude", "claude-work", "codex"] {
        assert!(world.row(name).refreshing);
        world.answers(name);
        assert!(!world.row(name).refreshing);
    }
    assert!(world.asked().is_empty());
    assert_eq!([world.limits("claude"), world.limits("claude-work"), world.limits("codex")], [["5h 40"], ["5h 70"], ["5h 5"]]);
    world.later(5 * MINUTE - Duration::from_secs(1));
    assert!(world.asked().is_empty(), "too soon");
    world.later(Duration::from_secs(1));
    assert_eq!(world.asked(), ["claude"]);
    // Hidden, the round ends with the one that is asked already.
    world.shows(true, true);
    world.answers("claude");
    assert!(world.asked().is_empty());
}

#[test]
fn a_turn_brings_codex_forward_and_never_twice_within_a_minute() {
    let mut world = World::shown(&["codex", "claude"]);
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(5.0, 60, 300) })));
    world.prints("claude", &claude(&json!({})));
    world.runs(1, "codex");
    world.runs(2, "claude");
    world.later(Duration::ZERO);
    world.answers("codex");
    world.answers("claude");
    let turn = |world: &mut World, n: u64, how: &str| {
        world.hears(n, json!({ "fact": "turn_began" }));
        world.hears(n, json!({ "fact": "turn_ended", "how": how }));
    };
    // Right after the read: it is a minute later, and not half of one.
    turn(&mut world, 1, "finished");
    turn(&mut world, 2, "finished");
    world.later(Duration::from_secs(59));
    assert!(world.asked().is_empty(), "twice within a minute");
    world.later(Duration::from_secs(1));
    world.answers("codex");
    // Later it is half a minute. A turn that failed counts, too, and another one doesn't put it off.
    world.later(2 * MINUTE);
    turn(&mut world, 1, "failed");
    world.later(Duration::from_secs(20));
    turn(&mut world, 1, "finished");
    assert!(world.asked().is_empty());
    world.later(Duration::from_secs(10));
    world.answers("codex");
}

#[test]
fn by_hand_everything_is_read_whatever_is_shown_but_nothing_that_is_off() {
    let mut world = World::new(&["claude", "codex"]);
    world.prints("claude", &claude(&json!({ "five_hour": { "utilization": 40.0 } })));
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(5.0, 60, 300) })));
    world.refreshes();
    world.later(Duration::ZERO);
    assert!(world.row("codex").refreshing, "it is wanted");
    world.answers("claude");
    world.answers("codex");
    let rows = world.has_refreshed();
    assert_eq!(rows.iter().map(|row| (row.at.is_some(), row.refreshing)).collect::<Vec<_>>(), [(true, false); 2]);
    // One that is off isn't asked, also by hand.
    assert_eq!(world.sets("claude", None, Some(false)), Heard::Done);
    world.refreshes();
    world.later(Duration::ZERO);
    world.answers("codex");
    world.has_refreshed();
    assert_eq!(world.sets("codex", None, Some(false)), Heard::Done);
    world.refreshes();
    assert!(matches!(world.desk.answer(&mut world.window), Heard::Refused(why) if why == ErrorCode::NotNow));
}

/// Whoever waits hears an end, also if what they waited for is withdrawn.
#[test]
fn a_read_by_hand_ends_with_what_it_was_for() {
    let mut world = World::new(&["claude"]);
    world.prints("claude", &claude(&json!({ "five_hour": { "utilization": 40.0 } })));
    world.refreshes();
    world.later(Duration::ZERO);
    world.has(&[]);
    world.answers("claude");
    assert!(world.has_refreshed().is_empty());
}

#[test]
fn each_source_is_switched_by_itself_and_stays_so() {
    let mut world = World::shown(&["claude", "codex"]);
    let shown = |world: &mut World| {
        world.desk.hears(&mut world.script);
        let rows = world.script.views.views().settings.as_ref().unwrap().usage_sources.clone();
        rows.iter().map(|row| (row.harness.to_string(), row.status_line, row.background)).collect::<Vec<_>>()
    };
    let is = |claude: (bool, bool), codex: bool| [("claude".to_string(), claude.0, claude.1), ("codex".to_string(), false, codex)];
    assert_eq!(shown(&mut world), is((true, true), true), "both are on at first");
    assert_eq!(world.sets("claude", Some(false), None), Heard::Done);
    assert_eq!(shown(&mut world), is((false, true), true), "what isn't said stays");
    assert_eq!(world.view().rows.len(), 2);
    assert_eq!(world.sets("claude", None, Some(false)), Heard::Done);
    assert_eq!(world.view().rows.len(), 1, "nothing can be known of an account that has neither");
    assert_eq!(world.sets("claude", Some(true), None), Heard::Done);
    assert_eq!(shown(&mut world), is((true, false), true));
    for (harness, status_line, background) in [("codex", Some(true), None), ("pi", None, Some(true)), ("gemini", Some(false), None)] {
        assert!(matches!(world.sets(harness, status_line, background), Heard::Refused(why) if why == ErrorCode::Unsupported), "{harness}");
    }
    world.restarts(&["claude", "codex"]);
    assert_eq!(shown(&mut world), is((true, false), true));
}

#[test]
fn an_answer_that_comes_too_late_counts_for_nothing() {
    // The account is replaced by another one with that name, or its source is switched off.
    for how in ["replaced", "gone", "off"] {
        let mut world = World::shown(&["claude-work"]);
        world.prints("claude-work", &claude(&json!({ "five_hour": { "utilization": 40.0 } })));
        world.later(Duration::ZERO);
        match how {
            "replaced" => {
                let other = Account { home: at("/home/ada/.other"), ..account("claude-work") };
                world.desk.does(|cx| accounts_are(cx, vec![other]));
            }
            "gone" => {
                world.has(&[]);
                world.has(&["claude-work"]);
            }
            _ => assert_eq!(world.sets("claude", None, Some(false)), Heard::Done),
        }
        world.desk.works("Asks(claude-work)");
        assert_eq!(read(&mut world, "claude-work"), (false, None), "{how}");
    }
}

/// What was known of an account is nothing that is known of the next one there.
#[test]
fn what_is_known_goes_with_its_account() {
    let mut world = World::shown(&["codex", "codex-work"]);
    for name in ["codex", "codex-work"] {
        world.prints(name, &codex(name, name, json!({ "primary": limit(5.0, 60, 300) })));
        world.later(Duration::ZERO);
        world.desk.works("Asks");
    }
    world.has(&["codex-work", "codex"]);
    assert!(read(&mut world, "codex").0 && read(&mut world, "codex-work").0, "another order changes nothing");
    world.has(&["codex"]);
    world.has(&["codex", "codex-work"]);
    assert_eq!([read(&mut world, "codex").0, read(&mut world, "codex-work").0], [true, false]);
}

#[test]
fn an_error_keeps_the_numbers_and_only_the_harness_can_clear_them() {
    let mut world = World::shown(&["codex"]);
    let first = codex("codex", "a", json!({}))[0].clone();
    let error = |message: &str| vec![first.clone(), json!({ "id": 2, "error": { "message": message } })];
    world.reads("codex", &error("the server of ada@example.com is down"));
    let row = world.row("codex");
    assert_eq!((row.state, row.at, row.problem), (UsageState::NotRead(deckhand_protocol::view::NothingMore {}), None, Some(line("the server of … is down"))));
    world.reads("codex", &codex("codex", "a", json!({ "planType": "pro", "primary": limit(5.0, 3600, 300) })));
    let good = world.row("codex");
    assert_eq!((good.problem.clone(), good.plan.clone()), (None, Some(line("pro"))));
    world.reads("codex", &error("no network"));
    let bad = world.row("codex");
    assert_eq!((bad.problem.clone(), bad.at, bad.limits.clone()), (Some(line("no network")), good.at, good.limits.clone()));
    // The two sentences that say that there are none.
    for (message, kind) in [("ChatGPT authentication required to read rate limits", "no_limits"), ("codex account authentication required to read rate limits", "signed_out")] {
        world.reads("codex", &codex("codex", "a", json!({ "planType": "pro", "primary": limit(5.0, 3600, 300) })));
        world.reads("codex", &error(message));
        let row = serde_json::to_value(world.row("codex")).unwrap();
        assert_eq!((&row["state"]["kind"], row.get("limits"), row.get("plan"), row.get("problem")), (&json!(kind), None, None, None), "{row}");
    }
}

#[test]
fn the_same_account_in_two_folders_is_one_row() {
    let mut world = World::shown(&["codex", "codex-work", "codex-other"]);
    world.later(Duration::ZERO);
    for (name, who, percent) in [("codex", "account-7f3", 5.0), ("codex-work", "account-7f3", 9.0), ("codex-other", "account-1b2", 1.0)] {
        world.reads(name, &codex(name, who, json!({ "primary": limit(percent, 9 * 3600, 300) })));
        world.later(Duration::from_secs(1));
    }
    let view = world.view();
    let names = |view: &UsageView| view.rows.iter().map(|row| row.account.as_ref().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(names(&view), ["codex", "codex-other"], "the first one's name");
    assert_eq!(world.limits("codex"), ["5h 9"], "and the newest numbers");
    // Which one that is stands nowhere, and what the store has nobody is shown.
    let hash = world.desk.model()[Usage].known.iter().find_map(|(_, known)| known.account.clone()).unwrap();
    let store = format!("{:?}", world.desk.there.0.borrow().store);
    assert!(!store.contains("account-7f3") && store.contains(&hash));
    assert!(!serde_json::to_string(&view).unwrap().contains(&hash));
    let accounts = ["codex", "codex-work", "codex-other"];
    world.restarts(&accounts);
    assert_eq!(names(&world.view()), names(&view));
    // A missing or damaged salt: then nobody can say that two are one.
    let mut store = world.desk.there.0.borrow().store.clone();
    let key = ("usage_salt".into(), "null".into());
    store.remove(&key);
    for bad in [None, Some("[1]"), Some(r#""short""#)] {
        let mut damaged = store.clone();
        if let Some(bad) = bad {
            damaged.insert(key.clone(), bad.into());
        }
        world.desk.there.0.borrow_mut().store = damaged;
        world.restarts(&accounts);
        assert_eq!(names(&world.view()), accounts, "{bad:?}");
    }
}

/// What was read before counts, with its age, whatever the clock says since.
#[test]
fn a_new_core_goes_on_with_what_was_known() {
    for (clock, waits) in [(0, 4 * MINUTE), (-3_600_000, 5 * MINUTE)] {
        let mut world = World::shown(&["codex"]);
        world.prints("codex", &codex("codex", "a", json!({ "primary": limit(5.0, 9 * 3600, 300) })));
        world.later(Duration::ZERO);
        world.answers("codex");
        world.later(MINUTE);
        world.desk.there.0.borrow_mut().wall += clock;
        world.restarts(&["codex"]);
        world.shows(false, true);
        let now = world.desk.there.0.borrow().now as i64 + world.desk.there.0.borrow().wall;
        assert!(world.row("codex").at.unwrap().ms() <= now, "it was read later than now");
        assert_eq!(world.limits("codex"), ["5h 5"]);
        world.later(waits - Duration::from_secs(1));
        assert!(world.asked().is_empty(), "too soon");
        world.later(Duration::from_secs(1));
        assert_eq!(world.asked(), ["codex"]);
    }
}

/// Nobody elsewhere learns where something is on this machine, or what went wrong there.
#[test]
fn elsewhere_nobody_is_told_what_a_program_here_said() {
    let mut world = World::shown(&["codex"]);
    let first = codex("codex", "a", json!({}))[0].clone();
    world.prints("codex", &[first, json!({ "id": 2, "error": { "message": "can't read the secret plans" } })]);
    world.later(Duration::ZERO);
    world.answers("codex");
    assert_eq!(world.row("codex").problem, Some(line("can't read the secret plans")));
    let mut browser = world.desk.browser();
    let view = seen_by(&mut world.desk, &mut browser);
    let problem = view.rows[0].problem.as_ref().expect("that there is one is said").to_string();
    assert!(!problem.contains("secret plans"), "{problem}");
}

/// An unreadable stored row in `usage_accounts` or `usage_sources` never deadlocks polling or rolls back hooks.
#[test]
fn an_unreadable_stored_row_never_blocks_the_rest_or_hooks() {
    // Unreadable `usage_accounts` row for claude, healthy codex.
    let mut world = World::shown(&["claude", "codex"]);
    world.prints("claude", &claude(&json!({ "five_hour": { "utilization": 40.0 } })));
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(5.0, 3600, 300) })));
    world.later(Duration::ZERO);
    world.answers("claude");
    world.answers("codex");

    // Replace claude's row with a future schema and add an unreadable key.
    let claude_key = serde_json::to_string(&account("claude").of).unwrap();
    {
        let mut store = world.desk.there.0.borrow_mut();
        store.store.insert(("usage_accounts".into(), claude_key), r#"{"is":{"kind":"from_the_future"}}"#.into());
        store.store.insert(("usage_accounts".into(), r#""not_a_signin""#.into()), "{}".into());
    }
    world.restarts(&["claude", "codex"]);
    world.shows(false, true);

    // Healthy codex still polls without deadlocking on unreadable claude.
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(12.0, 3600, 300) })));
    world.later(5 * MINUTE);
    world.answers("codex");
    assert_eq!(world.limits("codex"), ["5h 12"]);

    // `usage.refresh` skips unreadable claude and finishes with codex.
    world.refreshes();
    world.later(Duration::ZERO);
    world.answers("codex");
    let rows = world.has_refreshed();
    assert!(rows.iter().any(|row| row.account.as_ref().is_some_and(|it| it.as_str() == "codex") && !row.refreshing));

    // A status-line hook batch for unreadable claude commits without rolling back other facts.
    world.runs(1, "claude");
    world.is_later();
    world.desk.does(|cx| {
        let began = Serial::new(cx.now().mono.0);
        let facts = vec![
            serde_json::from_value(json!({ "fact": "turn_began" })).unwrap(),
            serde_json::from_value(json!({ "fact": "usage", "five_hour": { "percent": 50.0, "resets": NOON + 3_600_000 } })).unwrap(),
        ];
        activity::saw(cx, AgentId::here(1), ChildKey::new(1).unwrap(), Seen { began, conversation: None, facts }).unwrap();
    });
    assert!(matches!(activity::does(world.desk.model(), AgentId::here(1)), Some((deckhand_protocol::activity::ActivityState::Working(_), _))));

    // When only the unreadable account remains, `usage.refresh` refuses instead of hanging.
    world.has(&["claude"]);
    world.refreshes();
    assert!(matches!(world.desk.answer(&mut world.window), Heard::Refused(why) if why == ErrorCode::NotNow));

    // Unreadable `usage_accounts` row for codex also commits `quota_exhausted` batches cleanly.
    let codex_key = serde_json::to_string(&account("codex").of).unwrap();
    world.desk.there.0.borrow_mut().store.insert(("usage_accounts".into(), codex_key), r#"{"is":{"kind":"from_the_future"}}"#.into());
    world.restarts(&["codex"]);
    world.runs(2, "codex");
    world.is_later();
    world.desk.does(|cx| {
        let began = Serial::new(cx.now().mono.0);
        let facts = vec![serde_json::from_value(json!({ "fact": "turn_began" })).unwrap(), serde_json::from_value(json!({ "fact": "quota_exhausted", "resets": NOON + 1_800_000 })).unwrap()];
        activity::saw(cx, AgentId::here(2), ChildKey::new(2).unwrap(), Seen { began, conversation: None, facts }).unwrap();
    });
    assert!(matches!(activity::does(world.desk.model(), AgentId::here(2)), Some((deckhand_protocol::activity::ActivityState::Parked(_), _))));

    // Unreadable `usage_sources` row for claude leaves codex working and can be replaced by the user.
    let mut world = World::shown(&["claude", "codex"]);
    world.desk.there.0.borrow_mut().store.insert(("usage_sources".into(), r#""claude""#.into()), r#"{"status_line":"future"}"#.into());
    world.restarts(&["claude", "codex"]);
    world.shows(false, true);
    world.prints("codex", &codex("codex", "a", json!({ "primary": limit(15.0, 3600, 300) })));
    world.later(Duration::ZERO);
    world.answers("codex");
    assert_eq!(world.limits("codex"), ["5h 15"]);
    assert_eq!(world.sets("claude", Some(true), Some(true)), Heard::Done);
}

/// `usage.refresh` ends immediately when remaining wanted targets are removed or disabled before `when::due` starts them.
#[test]
fn a_read_by_hand_ends_at_once_when_its_targets_go_before_they_begin() {
    // Removed via `accounts_are` before `when::due` runs (Claude and Pi).
    for accounts in [&["claude"][..], &["pi"][..]] {
        let mut world = World::new(accounts);
        world.refreshes();
        world.has(&[]);
        assert!(world.has_refreshed().is_empty(), "{accounts:?}");
    }

    // Disabled via `usage.set_sources` before `when::due` runs.
    let mut world = World::new(&["claude"]);
    let mut browser = world.desk.browser();
    world.desk.asks(&mut browser, UsageRefresh {});
    assert_eq!(world.sets("claude", None, Some(false)), Heard::Done);
    match &mut world.desk.hears(&mut browser)[..] {
        [CoreMessage::Result(_), CoreMessage::Finished(done)] => {
            let items = done.answer.clone().read::<UsageRefresh>().unwrap().items;
            assert_eq!(items.len(), 1);
            assert!(!items[0].refreshing);
        }
        other => panic!("expected immediate finish: {other:?}"),
    }

    // Disabled between account 1 finishing and `when::due` starting account 2.
    let mut world = World::new(&["claude", "codex"]);
    world.prints("claude", &claude(&json!({ "five_hour": { "utilization": 40.0 } })));
    let mut browser = world.desk.browser();
    world.desk.asks(&mut browser, UsageRefresh {});
    world.later(Duration::ZERO);
    world.desk.works("Asks(claude)");
    assert_eq!(world.sets("codex", None, Some(false)), Heard::Done);
    match &mut world.desk.hears(&mut browser)[..] {
        [CoreMessage::Result(_), CoreMessage::Finished(done)] => {
            let items = done.answer.clone().read::<UsageRefresh>().unwrap().items;
            assert_eq!(items.len(), 1);
        }
        other => panic!("expected immediate finish after disabling remaining account: {other:?}"),
    }
}

/// Merged Codex rows take `problem` from the home whose read won, not the first home.
#[test]
fn a_merged_account_shows_the_winning_homes_problem() {
    let error = |home: &str, message: &str| vec![codex(home, "a", json!({}))[0].clone(), json!({ "id": 2, "error": { "message": message } })];

    // Direction 1: first home failed older, second home succeeded newer -> no stale error.
    let mut world = World::shown(&["codex", "codex-work"]);
    world.reads("codex", &codex("codex", "account-7f3", json!({ "primary": limit(5.0, 9 * 3600, 300) })));
    world.later(Duration::from_secs(1));
    world.reads("codex-work", &codex("codex-work", "account-7f3", json!({ "primary": limit(9.0, 9 * 3600, 300) })));
    // Trigger a failing poll only on `codex` (older read); `codex-work` remains the winning read.
    world.runs(1, "codex");
    world.hears(1, json!({ "fact": "turn_began" }));
    world.hears(1, json!({ "fact": "turn_ended", "how": "finished" }));
    world.prints("codex", &error("codex", "timeout"));
    world.later(MINUTE);
    world.answers("codex");
    let row = world.row("codex");
    assert_eq!(world.limits("codex"), ["5h 9"]);
    assert_eq!(row.problem, None, "winning home has no error");

    // Direction 2: second home has the newer read and then fails while first home has no error -> second home's error is shown.
    let mut world = World::shown(&["codex", "codex-work"]);
    world.reads("codex", &codex("codex", "account-7f3", json!({ "primary": limit(5.0, 9 * 3600, 300) })));
    world.later(Duration::from_secs(1));
    world.reads("codex-work", &codex("codex-work", "account-7f3", json!({ "primary": limit(9.0, 9 * 3600, 300) })));
    world.runs(2, "codex-work");
    world.hears(2, json!({ "fact": "turn_began" }));
    world.hears(2, json!({ "fact": "turn_ended", "how": "finished" }));
    world.prints("codex-work", &error("codex-work", "503"));
    world.later(MINUTE);
    world.answers("codex-work");
    assert_eq!(world.row("codex").problem, Some(line("503")));
}

/// Elsewhere callers never receive raw host paths in Claude/Codex `view.usage` or `usage.refresh` replies.
#[test]
fn elsewhere_claude_and_codex_rows_hide_host_paths() {
    let mut world = World::new(&[]);
    let codex_account = Account { name: Some(AccountName::new("/Users/ada/secret/codex").unwrap()), ..account("codex") };
    let claude_account = Account { name: Some(AccountName::new("/Users/ada/secret/claude").unwrap()), ..account("claude") };
    world.desk.does(|cx| accounts_are(cx, vec![codex_account, claude_account]));
    let codex_reply = vec![
        json!({ "id": 1, "result": { "codexHome": "/home/ada/.codex" } }),
        json!({
            "id": 2,
            "result": {
                "accountId": "acct-1",
                "rateLimits": {
                    "planType": "plan at /Users/ada/plans/pro",
                    "credits": { "balance": "file /Users/ada/credits.txt" },
                    "primary": limit(10.0, 3600, 300)
                },
                "rateLimitsByLimitId": {
                    "extra": {
                        "limitName": "model /Users/ada/models/o3",
                        "primary": limit(20.0, 3600, 300)
                    }
                }
            }
        }),
    ];
    let claude_reply = vec![
        control("deckhand-usage-1", &json!({ "account": { "subscriptionType": "/Users/ada/claude-plan" } })),
        control(
            "deckhand-usage-2",
            &json!({
                "subscription_type": "/Users/ada/claude-plan",
                "rate_limits_available": true,
                "rate_limits": {
                    "five_hour": { "utilization": 30.0 },
                    "model_scoped": [{ "display_name": "model /Users/ada/claude-model", "utilization": 40.0 }]
                }
            }),
        ),
    ];
    world.prints("codex", &codex_reply);
    world.prints("claude", &claude_reply);

    // Check `usage.refresh` reply to a browser caller.
    let mut browser = world.desk.browser();
    world.desk.asks(&mut browser, UsageRefresh {});
    world.later(Duration::ZERO);
    world.answers("codex");
    world.answers("claude");
    let items = match &mut world.desk.hears(&mut browser)[..] {
        [CoreMessage::Result(_), CoreMessage::Finished(done)] => done.answer.clone().read::<UsageRefresh>().unwrap().items,
        other => panic!("{other:?}"),
    };
    let refresh_json = serde_json::to_string(&items).unwrap();
    assert!(!refresh_json.contains("/Users/ada"), "usage.refresh leaked host path: {refresh_json}");

    // Check `view.usage` to a browser caller.
    let view = seen_by(&mut world.desk, &mut browser);
    let view_json = serde_json::to_string(&view).unwrap();
    assert!(!view_json.contains("/Users/ada"), "view.usage leaked host path: {view_json}");

    // Local caller still sees full text.
    let local_json = serde_json::to_string(&world.view()).unwrap();
    assert!(local_json.contains("/Users/ada/secret/codex"));
}
