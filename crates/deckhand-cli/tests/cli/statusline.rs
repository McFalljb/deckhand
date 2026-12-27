//! `deckhand statusline`, as Claude Code sees it.

use std::time::{Duration, Instant};

use serde_json::json;

use crate::rig::{Core, Desk, HURRY, Running, TOKEN};

const INPUT: &str = r#"{"session_id":"s-123","transcript_path":"/secret/s-123.jsonl","cwd":"/secret","session_name":"SECRET","model":{"id":"opus"},"cost":{"total_cost_usd":1.25},"rate_limits":{"five_hour":{"used_percentage":42.5,"resets_at":1795003600},"seven_day":{"used_percentage":12,"resets_at":1795400000},"spend_limit":{"used_percentage":20,"resets_at":1796000000,"used_usd":10,"limit_usd":50}}}"#;

fn agent() -> Core {
    Core::of(json!({ "kind": "agent", "agent": "agt_1", "level": "free", "token": TOKEN }))
}

#[test]
fn only_the_numbers_of_the_limits_go_to_the_core() {
    let mut core = agent();
    core.replies("agent.report", &json!({}));
    // (the first run of a program can take longer than a footer waits)
    core.sent_by(Running::new(&mut core.desk.deckhand("statusline")).feed(""));
    let mut facts = |input: &str| {
        let (mut sent, ran) = core.sent_by(Running::new(&mut core.desk.deckhand("statusline")).feed(input));
        assert_eq!((ran.code, &*ran.out, &*ran.err, sent.len()), (Some(0), "", "", 1));
        let mut sent = sent.remove(0);
        assert!(sent.as_object_mut().unwrap().remove("began").is_some());
        assert_eq!(sent.as_object().unwrap().len(), 2, "{sent}");
        sent["facts"].clone()
    };
    let limit = |percent: f64, resets: u64| json!({ "percent": percent, "resets": resets * 1000 });
    let usage = json!({ "fact": "usage", "five_hour": limit(42.5, 1_795_003_600), "seven_day": limit(12., 1_795_400_000), "spend": limit(20., 1_796_000_000), "spent_usd": 10.0, "limit_usd": 50.0 });
    assert_eq!(facts(INPUT), json!([usage]));
    // (it asks for the user's own all the same)
    for nothing in [r#"{"rate_limits":{"five_hour":{"used_percentage":"x","resets_at":1}}}"#, "{}", "nonsense", ""] {
        assert_eq!(facts(nothing), json!([]), "{nothing}");
    }
    assert_eq!(facts(r#"{"rate_limits":{"seven_day":{"used_percentage":1,"resets_at":99999999999}}}"#), json!([{ "fact": "usage", "seven_day": { "percent": 1.0 } }]));
}

#[test]
fn the_users_own_runs_as_if_claude_code_had_started_it() {
    let big = "y".repeat(300_000);
    let zeros = format!("{}300000\n", "z".repeat(200_000));
    for (input, own, code, out, err) in [
        (INPUT, r"printf '\033[1;32mmain\033[0m  \n\n  42%%  '", 0, "\u{1b}[1;32mmain\u{1b}[0m  \n\n  42%  ", ""),
        (INPUT, "cat; echo oh >&2; exit 3", 3, INPUT, "oh\n"),
        (INPUT, "kill -9 $$", 1, "", ""),
        // It writes before it reads, or never reads. And a pipe that closes ends whoever writes into it.
        (&big, "head -c 200000 /dev/zero | tr '\\0' z; wc -c | tr -d ' '", 0, &zeros, ""),
        (&big, "printf done", 0, "done", ""),
        (INPUT, "yes | head -1", 0, "y\n", ""),
        // It is this again.
        (INPUT, "deckhand statusline", 0, "", ""),
    ] {
        let mut core = agent();
        core.replies("agent.report", &json!({ "status_line": own }));
        let ran = Running::new(&mut core.desk.deckhand("statusline")).feed(input).ends();
        assert!((ran.code, &*ran.out, &*ran.err) == (Some(code), out, err), "{own}: {:?} {} {}", ran.code, ran.out.len(), ran.err);
    }
}

#[test]
fn without_an_answer_the_one_of_the_tabs_start_runs() {
    let (mut refuses, mut has_none, never, nobody, mut outside) = (agent(), agent(), agent(), Desk::new(), Desk::new());
    refuses.is_busy("agent.report");
    has_none.replies("agent.report", &json!({}));
    outside.token = None;
    for (desk, out) in [(&refuses.desk, "start"), (&never.desk, "start"), (&nobody, "start"), (&outside, "start"), (&has_none.desk, "")] {
        let began = Instant::now();
        let ran = Running::new(desk.deckhand("statusline").env("DECKHAND_STATUSLINE_USER", "printf start").env(HURRY, "4")).feed(INPUT).ends();
        assert_eq!((ran.code, &*ran.out, &*ran.err), (Some(0), out, ""));
        assert!(began.elapsed() < Duration::from_secs(1), "{:?}", began.elapsed());
        let ran = Running::new(desk.deckhand("statusline").env(HURRY, "4")).feed(INPUT).ends();
        assert_eq!((ran.code, &*ran.out, &*ran.err), (Some(0), "", ""));
    }
}
