//! What a harness's words come to, without a core.

use deckhand_protocol::{
    agent::{LimitUse, UsageFact},
    view::{NoPlanLimits, NothingMore, PaidBy},
};
use proptest::prelude::*;

use super::*;
use crate::usage::{
    Answer, CLAUDE_ENVIRONMENT, CLAUDE_FLAGS, CLAUDE_SERVERS, Claude, Codex, Limit, Next, Talk,
    limits::{Known, LIMITS_MAX, Live, from_seconds},
};

fn hears(talk: &mut dyn Talk, line: &Value) -> Next {
    talk.hears(line.to_string().as_bytes())
}
fn answer(talk: &mut dyn Talk, lines: &[Value]) -> Result<Answer, String> {
    for line in lines {
        if let Next::Is(answer) = hears(talk, line) {
            return answer.map_err(|why| why.message().to_string());
        }
    }
    Err(talk.ended().message().to_string())
}
fn of_work() -> Codex {
    Codex::new(at("/home/ada/.codex-work"), at("/mnt/codex-work"), false)
}

// ---- Codex

#[test]
fn codex_is_asked_for_its_limits_and_nothing_else() {
    let mut talk = of_work();
    let begins: Value = serde_json::from_str(&talk.begins()).unwrap();
    assert_eq!((&begins["method"], &begins["params"]["clientInfo"]["name"]), (&json!("initialize"), &json!("deckhand")));
    for noise in [&b"Welcome to my shell!"[..], b"", b"[1]", br#"{"method":"news","id":1}"#, br#"{"id":2,"result":{}}"#, b"{\"id\":"] {
        assert_eq!(talk.hears(noise), Next::Waits, "{}", String::from_utf8_lossy(noise));
    }
    let Next::Says(asks) = hears(&mut talk, &json!({ "id": 1, "result": { "codexHome": "/mnt/codex-work" } })) else { panic!("it goes on") };
    let asks: Vec<Value> = asks.iter().map(|line| serde_json::from_str(line).unwrap()).collect();
    assert_eq!(asks, [json!({ "method": "initialized" }), json!({ "id": 2, "method": "account/rateLimits/read", "params": { "excludeResetCreditDetails": true } })]);
    assert!(matches!(hears(&mut talk, &json!({ "id": 2, "result": {} })), Next::Is(Ok(_))));
}

/// Numbers of another account are worse than none. Only the home that Codex takes by itself needn't be named.
#[test]
fn codex_must_say_that_it_is_this_account() {
    let begins = |home: Value| json!({ "id": 1, "result": home });
    for (home, is_fine) in [
        (json!({ "codexHome": "/home/ada/.codex-work" }), true),
        (json!({ "codexHome": "/mnt/codex-work" }), true),
        (json!({ "codexHome": "/home/ada/.codex" }), false),
        (json!({ "codexHome": "" }), false),
        (json!({}), false),
    ] {
        assert_eq!(matches!(hears(&mut of_work(), &begins(home.clone())), Next::Says(_)), is_fine, "{home}");
    }
    let own = || Codex::new(at("/home/ada/.codex"), at("/home/ada/.codex"), true);
    assert!(matches!(hears(&mut own(), &begins(json!({}))), Next::Says(_)));
    assert!(matches!(hears(&mut own(), &begins(json!({ "codexHome": "/home/ada/.codex-work" }))), Next::Is(Err(_))));
}

#[test]
fn what_codex_says_is_read_without_trust() {
    let lines = |result: Value| vec![json!({ "id": 1, "result": { "codexHome": "/home/ada/.codex-work" } }), json!({ "id": 2, "result": result })];
    let limits = json!({
        "limitId": "codex", "planType": "pro", "rateLimitReachedType": "primary",
        "primary": { "usedPercent": 140.0, "windowDurationMins": 300, "resetsAt": 1_795_000_000 },
        "secondary": { "usedPercent": -3.0, "windowDurationMins": 9e12, "resetsAt": 1e30 },
        "credits": { "hasCredits": true, "balance": "12.50" },
    });
    let others = json!({ "codex": limits, "codex_spark": { "limitName": "Spark", "primary": { "usedPercent": 7.0, "windowDurationMins": 10_080 } } });
    let it = answer(&mut of_work(), &lines(json!({ "accountId": "a-1", "rateLimits": limits, "rateLimitsByLimitId": others }))).unwrap();
    let limit = |name: Option<&str>, percent, resets, minutes| Limit { name: name.map(line), percent, resets, minutes };
    let resets = Some(Wall::at(1_795_000_000_000));
    assert_eq!(it.limits, [limit(None, Some(100.0), resets, Some(300)), limit(None, None, None, None), limit(Some("Spark"), Some(7.0), None, Some(10_080))]);
    assert_eq!((it.plan, it.credits, it.is_reached, it.account.is_some()), (Some(line("pro")), Some(line("12.50")), true, true));
    for (credits, said) in [(json!({ "unlimited": true, "balance": "1" }), Some("unlimited")), (json!({ "hasCredits": false }), Some("none")), (json!({}), None)] {
        let it = answer(&mut of_work(), &lines(json!({ "rateLimits": { "credits": credits } }))).unwrap();
        assert_eq!(it.credits.as_ref().map(Line::as_str), said);
    }
    assert!(answer(&mut of_work(), &[lines(json!({}))[0].clone(), json!({ "id": 2 })]).is_err());
    assert!(answer(&mut of_work(), &[lines(json!({}))[0].clone(), json!({ "id": 2, "error": { "code": 7 } })]).is_err());
    // Of another kind than it should be is not said.
    let odd = json!({ "rateLimits": { "primary": { "windowDurationMins": "300" }, "secondary": null, "planType": 7, "credits": "x" } });
    let it = answer(&mut of_work(), &lines(odd)).unwrap();
    assert_eq!((it.limits, it.plan, it.credits), (vec![limit(None, None, None, None)], None, None));
    let many: serde_json::Map<_, _> = (0..20).map(|n| (format!("b{n:02}"), json!({ "primary": { "usedPercent": n } }))).collect();
    let it = answer(&mut of_work(), &lines(json!({ "rateLimits": { "primary": { "usedPercent": 1 } }, "rateLimitsByLimitId": many }))).unwrap();
    let known = Known::answered(None, at("/a"), it, None, Wall::at(NOON), Wall::at(NOON));
    known.check();
    assert_eq!((known.limits.len(), &known.limits[0].name), (LIMITS_MAX, &None));
    assert!(answer(&mut of_work(), &lines(json!({}))[..1]).unwrap_err().contains("before it answered"));
}

/// Whoever has no better name for a limit says how long it runs.
#[test]
fn a_limit_is_called_by_its_length() {
    for (minutes, name) in [(300, "5h"), (10_080, "wk"), (20_160, "2wk"), (1440, "1d"), (45, "45m"), (0, "limit")] {
        let limits = vec![Limit { name: None, percent: None, resets: None, minutes: Some(minutes) }];
        let known = Known::answered(None, at("/a"), Answer { limits, ..Answer::is(UsageState::Read(NothingMore {})) }, None, Wall::at(NOON), Wall::at(NOON));
        assert_eq!(known.shown()[0].name.as_str(), name);
    }
}

#[test]
fn a_reset_is_in_seconds_and_becomes_a_moment_once() {
    for (seconds, moment) in [(1_795_000_000.0, Some(1_795_000_000_000)), (0.0, None), (-5.0, None), (32_503_680_000.0, None), (f64::NAN, None), (f64::INFINITY, None)] {
        assert_eq!(from_seconds(seconds).map(Wall::ms), moment, "{seconds}");
    }
}

// ---- Claude Code

#[test]
fn claude_is_asked_without_a_prompt() {
    let mut talk = Claude::default();
    let begins: Value = serde_json::from_str(&talk.begins()).unwrap();
    assert_eq!((&begins["type"], &begins["request"]), (&json!("control_request"), &json!({ "subtype": "initialize" })));
    for noise in [json!({ "type": "system" }), control("deckhand-usage-2", &json!({})), control("somebody-1", &json!({})), json!({ "type": "control_response" })] {
        assert_eq!(hears(&mut talk, &noise), Next::Waits, "{noise}");
    }
    let Next::Says(asks) = hears(&mut talk, &control("deckhand-usage-1", &json!({}))) else { panic!("it goes on") };
    let [asks] = &asks[..] else { panic!("one question: {asks:?}") };
    let asks: Value = serde_json::from_str(asks).unwrap();
    assert_eq!((&asks["type"], &asks["request"]), (&json!("control_request"), &json!({ "subtype": "get_usage", "skip_behaviors": true })));
    // What it is started with is no message to a model, and starts nothing of the user's.
    let settings = CLAUDE_FLAGS.iter().position(|flag| *flag == "--settings").map(|at| CLAUDE_FLAGS[at + 1]);
    assert_eq!(settings, Some(r#"{"disableAllHooks":true}"#));
    assert!(CLAUDE_FLAGS.contains(&"--no-session-persistence") && CLAUDE_SERVERS.contains(&r#"{"mcpServers":{}}"#));
    assert!(CLAUDE_ENVIRONMENT.contains(&("DISABLE_AUTOUPDATER", "1")));
    let refused = json!({ "type": "control_response", "response": { "subtype": "error", "request_id": "deckhand-usage-2", "error": "unknown request" } });
    assert!(matches!(hears(&mut talk, &refused), Next::Is(Err(why)) if why.message() == "unknown request"));
}

#[test]
fn one_models_limit_isnt_the_accounts() {
    let limits = json!({
        "five_hour": { "utilization": 99.0, "resets_at": "2026-12-01T10:00:00.5+02:00" }, "seven_day": { "utilization": null, "resets_at": "soon" },
        "seven_day_opus": { "utilization": 100.0 }, "model_scoped": [{ "display_name": "Next", "utilization": 100.0 }, { "display_name": " " , "utilization": 5.0 }],
        "extra_usage": { "is_enabled": true, "used_credits": 5.0, "monthly_limit": 20.0 },
    });
    let it = answer(&mut Claude::default(), &claude(&limits)).unwrap();
    let names: Vec<_> = it.limits.iter().map(|limit| (limit.name.as_ref().map(Line::as_str), limit.percent, limit.resets.map(Wall::ms))).collect();
    let resets = "2026-12-01T08:00:00Z".parse::<jiff::Timestamp>().unwrap().as_millisecond();
    assert_eq!(names, [(None, Some(99.0), Some(resets)), (Some("Opus"), Some(100.0), None), (Some("Next"), Some(100.0), None)]);
    assert!(!it.is_reached, "the others still run");
    assert_eq!((it.plan, it.credits), (Some(line("max")), Some(line("extra usage 25% of its monthly limit"))));
    assert!(answer(&mut Claude::default(), &claude(&json!({ "seven_day": { "utilization": 100.0 } }))).unwrap().is_reached);
}

#[test]
fn claude_says_who_pays_if_it_has_no_limits() {
    let says = |account: Value, plan: Value| {
        let usage = json!({ "subscription_type": plan, "rate_limits_available": false });
        answer(&mut Claude::default(), &[control("deckhand-usage-1", &json!({ "account": account })), control("deckhand-usage-2", &usage)]).map(|it| it.is)
    };
    let by = |paid_by| Ok(UsageState::NoLimits(NoPlanLimits { paid_by }));
    assert_eq!(says(json!({ "apiKeySource": "ANTHROPIC_API_KEY" }), json!(null)), by(PaidBy::ApiKey));
    assert_eq!(says(json!({ "apiProvider": "bedrock" }), json!(null)), by(PaidBy::Bedrock));
    assert_eq!(says(json!({ "apiProvider": "gateway" }), json!(null)), by(PaidBy::Gateway));
    assert_eq!(says(json!({ "tokenSource": "CLAUDE_CODE_OAUTH_TOKEN" }), json!(null)), by(PaidBy::Other));
    assert_eq!(says(json!({}), json!(null)), Ok(UsageState::SignedOut(NothingMore {})));
    // It has a plan, so that there are none now is an error, and what was known stays.
    assert!(says(json!({}), json!("max")).is_err() && says(json!({ "subscriptionType": "pro" }), json!(null)).is_err());
}

// ---- a status line, and both together

#[test]
fn a_status_line_is_read_without_trust() {
    let of = |five_hour, spend, spent_usd, limit_usd| Live::of(&UsageFact { five_hour, seven_day: None, spend, spent_usd, limit_usd });
    let used = |percent, resets: Option<i64>| Some(LimitUse { percent, resets: resets.map(Wall::at) });
    let shown = |live: Option<Live>| {
        let known = Known::live(None, at("/a"), live?, Wall::at(NOON));
        known.check();
        Some((known.shown().first().map(|it| (it.percent, it.resets.map(Wall::ms))), known.credits.map(|it| it.to_string())))
    };
    assert_eq!(shown(of(None, None, None, None)), None);
    assert_eq!(shown(of(used(-1.0, None), None, None, None)), None, "it says nothing");
    assert_eq!(shown(of(used(-1.0, Some(5)), None, None, None)), Some((Some((None, Some(5))), None)), "unknown isn't nothing");
    assert_eq!(shown(of(used(120.0, Some(0)), None, None, None)), Some((Some((Some(100.0), None)), None)));
    let spend = |spend, spent, limit| shown(of(None, spend, spent, limit)).and_then(|(_, spend)| spend);
    assert_eq!(spend(used(25.0, None), Some(1e12), Some(50.0)).as_deref(), Some("spend 25%"));
    assert_eq!(spend(used(25.0, None), Some(1.0), Some(50.0)).as_deref(), Some("spend $1.00 of $50.00"));
    assert_eq!(spend(None, Some(1.0), Some(0.0)), None);
    assert_eq!(spend(None, Some(f64::NAN), Some(5.0)), None);
}

fn a_limit() -> impl Strategy<Value = Limit> {
    let name = prop::option::of(prop::sample::select(vec!["Opus", "Sonnet"]));
    (name, prop::option::of(0.0..100.0), prop::option::of(1..5_i64), prop::sample::select(vec![300, 10_080])).prop_map(|(name, percent, hours, minutes)| Limit {
        name: name.map(line),
        percent,
        resets: hours.map(|hours| Wall::at(NOON + hours * 3_600_000)),
        minutes: Some(minutes),
    })
}
fn a_fact() -> impl Strategy<Value = UsageFact> {
    let used = || prop::option::of((-10.0..120.0, prop::option::of(1..5_i64)));
    let limit = |it: Option<(f64, Option<i64>)>| it.map(|(percent, hours)| LimitUse { percent, resets: hours.map(|hours| Wall::at(NOON + hours * 3_600_000)) });
    (used(), used(), used()).prop_map(move |(five, seven, spend)| UsageFact { five_hour: limit(five), seven_day: limit(seven), spend: limit(spend), spent_usd: None, limit_usd: None })
}
/// What a tab says, or an answer to what was asked so many seconds ago.
fn a_word() -> impl Strategy<Value = Result<UsageFact, (Vec<Limit>, i64)>> {
    prop_oneof![a_fact().prop_map(Ok), (prop::collection::vec(a_limit(), 0..12), 0..4_i64).prop_map(Err)]
}
proptest! {
    #![proptest_config(ProptestConfig::with_cases(32))]
    /// However tabs and background reads take turns: it is in order after each, what a tab said last is never older than an answer that was
    /// asked for before, and a tab never lowers a share within one window.
    #[test]
    fn whatever_is_said_in_any_order_the_newest_counts(words in prop::collection::vec(a_word(), 1..12)) {
        let main = |it: &Known| it.limits.iter().filter(|limit| limit.name.is_none()).cloned().collect::<Vec<_>>();
        let mut known: Option<Known> = None;
        for (nth, word) in words.into_iter().enumerate() {
            let now = Wall::at(NOON + nth as i64 * 1000);
            let before = known.clone();
            let it = match word {
                Ok(fact) => {
                    let Some(live) = Live::of(&fact) else { continue };
                    let it = Known::live(before.clone(), at("/a"), live, now);
                    prop_assert_eq!((it.read, it.is_live), (now, true));
                    for old in before.iter().flat_map(&main).filter(|old| old.resets.is_some()) {
                        for new in main(&it).iter().filter(|new| (new.minutes, new.resets) == (old.minutes, old.resets)) {
                            prop_assert!(new.percent >= old.percent, "{:?} became {:?}", old, new);
                        }
                    }
                    it
                }
                Err((limits, ago)) => {
                    let began = Wall::at(now.ms() - ago * 1000);
                    let answer = Answer { limits, ..Answer::is(UsageState::Read(NothingMore {})) };
                    let it = Known::answered(before.clone(), at("/a"), answer, None, began, now);
                    match before.filter(|it| it.is_live && it.read >= began) {
                        Some(live) => prop_assert_eq!((main(&live), live.read), (main(&it), it.read)),
                        None => prop_assert_eq!((it.is_live, it.read), (false, now)),
                    }
                    it
                }
            };
            it.check();
            prop_assert!(it.shown().len() <= LIMITS_MAX);
            known = Some(it);
        }
    }
}
