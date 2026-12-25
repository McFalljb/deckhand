//! How a command ends: its exit code, what is said beside it, and whether anything was asked of the core.

use std::{ffi::OsStr, fs::OpenOptions, io::pipe, os::unix::ffi::OsStrExt, process::Stdio};

use serde_json::{Value, json};

use crate::rig::{Core, Desk, Ran, Running, TOKEN};

fn refused(code: &str, message: &str) -> Value {
    json!({ "how": "refused", "refusal": { "code": code, "message": message } })
}

/// One way out: what is printed and what is said beside it has all of these in it, and is empty if there are none.
struct End {
    line: &'static str,
    /// What the core does with `tab.close`.
    then: Value,
    code: i32,
    out: &'static [&'static str],
    err: &'static [&'static str],
    asked: usize,
}
fn end(line: &'static str, code: i32, out: &'static [&'static str], err: &'static [&'static str]) -> End {
    End { line, then: json!({ "how": "done", "reply": {} }), code, out, err, asked: 0 }
}

#[test]
fn each_end_has_its_exit_code() {
    let gone = || refused("not_found", "There is no tab tab_7.");
    let table = [
        End { asked: 1, ..end("tab close tab_7", 0, &["Done.\n"], &[]) },
        End { asked: 1, ..end("deckhand tab close --tab tab_7", 0, &["Done.\n"], &[]) },
        End { asked: 1, then: gone(), ..end("tab close tab_7", 1, &[], &["deckhand: not_found\nmessage \"There is no tab tab_7.\"\n", "See what there is now with `deckhand state`."]) },
        End {
            asked: 1,
            then: gone(),
            ..end("tab close tab_7 --json", 1, &[r#"{"_by_others":["error.message"],"error":{"code":"not_found","message":"There is no tab tab_7."},"next_step":"It may have been closed"#], &[])
        },
        end("tab close", 2, &[], &["`<tab>` is missing: a tab's id, like `tab_7`.", "deckhand: bad_arguments\n", "`deckhand help tab close`"]),
        end("tab close tab_7 --sofly", 2, &[], &["There is no argument `sofly` here."]),
        end("tab clsoe tab_7", 2, &[], &["There is no command “tab clsoe”. Do you mean `deckhand tab close`?\"\n", "`deckhand help tab`"]),
        end("tab", 2, &[], &["`deckhand tab` is a group of commands.", "`deckhand help tab`"]),
        end("frobnicate --json", 2, &[r#""error":{"code":"unknown_command","#], &[]),
        end("tab close tab_7 --rest", 2, &[], &["A value is missing after --rest"]),
        end("tab close tab_7 --rest tabs", 2, &[], &["`--rest` is for the next page", "would do it all again"]),
        end("--version", 0, &["deckhand 0."], &[]),
        end("", 2, &["deckhand help browser", "Your work\n"], &[]),
    ];
    let mut core = Core::new();
    for End { line, then, code, out, err, asked } in table {
        core.plans("tab.close", then);
        let ran = core.desk.run(line);
        assert_eq!(ran.code, Some(code), "{line}: {ran:?}");
        for (said, parts) in [(&ran.out, out), (&ran.err, err)] {
            assert!(parts.iter().all(|part| said.contains(part)) && said.is_empty() == parts.is_empty(), "{line}: {parts:?} in {ran:?}");
        }
        assert_eq!(core.asked().len(), asked, "{line}");
    }
    let mut odd = core.desk.program(crate::rig::cli());
    let ran = Running::new(odd.args([OsStr::new("tab"), OsStr::from_bytes(b"\xff")])).ends();
    assert_eq!((ran.code, ran.err.as_str()), (Some(2), "deckhand: an argument isn't text in UTF-8.\n"));
}

#[test]
fn without_a_core_it_says_why_and_what_to_do() {
    let mut desk = Desk::new();
    let ran = desk.run("tab close tab_7");
    assert_eq!(ran.code, Some(1));
    assert!(
        ran.err.starts_with("deckhand: not_run\nmessage \"cannot connect to Deckhand (is it still running?): ")
            && ran.err.contains("nothing was done")
            && ran.err.contains("Ask the user whether Deckhand is running"),
        "{ran:?}"
    );
    let ran = desk.run("tab close tab_7 --json");
    let said: Value = serde_json::from_str(&ran.out).unwrap();
    assert_eq!((ran.code, &said["error"]["fate"], ran.err.as_str()), (Some(1), &json!("not_run"), ""));
    desk.token = None;
    let ran = desk.run("tab close tab_7");
    assert!(ran.code == Some(1) && ran.err.contains("DECKHAND_TOKEN is not set") && ran.err.contains("only good inside the tab"), "{ran:?}");
    // A wrong line is wrong without one, too.
    assert_eq!(desk.run("tab close").code, Some(2));
}

#[test]
fn what_nobody_knows_is_said() {
    let mut core = Core::new();
    core.plans("tab.close", json!({ "how": "later", "did": true }));
    let runs = Running::new(&mut core.desk.deckhand("tab close tab_7"));
    core.next("runs");
    core.does(json!({ "do": "restart", "keeps_store": true }));
    let ran = runs.ends();
    assert!(ran.code == Some(1) && ran.err.contains("nobody can tell whether it was done") && ran.err.contains("It may have been done in part. Look before trying again."), "{ran:?}");
}

/// A command is waited for as long as it says itself, and a little longer.
#[test]
fn what_takes_too_long_is_stopped() {
    let mut core = Core::new();
    core.plans("app.call", json!({ "how": "later" }));
    let ran = core.desk.run("app call tab_9 game.pause --timeout-ms 100");
    assert!(ran.code == Some(1) && ran.err.contains("in time: it was stopped") && ran.err.contains("Look before trying again"), "{ran:?}");
    let asked = core.asked();
    assert_eq!(asked.iter().map(|it| it["type"].as_str().unwrap()).collect::<Vec<_>>(), ["app.call", "request.cancel"]);
    // Or as long as whoever asks says.
    core.plans("tab.close", json!({ "how": "later" }));
    let ran = core.desk.run("tab close tab_7 --wait-ms 100");
    assert!(ran.code == Some(1) && ran.err.contains("in time: it was stopped"), "{ran:?}");
}

#[test]
fn a_question_to_the_user_is_waited_for() {
    let mut core = Core::new();
    core.replies("tab.close", &json!({}));
    core.does(json!({ "do": "ask_first", "command": "tab.close", "words": "npm \"test\" would\nend." }));
    for (yes, code) in [(true, 0), (false, 1)] {
        let runs = Running::new(&mut core.desk.deckhand("tab close tab_7"));
        let asked = core.question();
        core.does(json!({ "do": "decide", "ask": asked, "yes": yes }));
        let ran = runs.ends();
        assert!(ran.code == Some(code) && ran.err.starts_with("Deckhand asks the user first: \"") && ran.err.contains(r#"npm \"test\" would\nend."#), "{ran:?}");
        assert_eq!(ran.err.contains("deckhand: declined\n"), !yes, "{ran:?}");
    }
    // Nobody answers within the command's own time. It is still asked, and there is a way to look.
    core.does(json!({ "do": "ask_first", "command": "app.call", "words": "x" }));
    let ran = core.desk.run("app call tab_9 game.pause --timeout-ms 100");
    assert!(
        ran.code == Some(1)
            && ran.err.contains("No answer came. The user was asked first, and may have agreed already")
            && ran.err.contains("`deckhand request outcome req_")
            && ran.err.contains("`deckhand confirm cancel ask_"),
        "{ran:?}"
    );
    let line = ran.err.split("came of it: `deckhand ").nth(1).unwrap().split('`').next().unwrap();
    let ran = core.desk.run(line);
    assert!(ran.code == Some(0) && ran.out.contains("state running"), "{ran:?}");
}

/// Whoever asked can't know what came of it, so it doesn't end well. It says so, unless somebody had read enough.
#[test]
fn an_answer_that_nobody_took_is_no_success() {
    let mut core = Core::new();
    core.replies("tab.close", &json!({}));
    let ends = |out: Stdio| {
        let ran = core.desk.deckhand("tab close tab_7").stdin(Stdio::null()).stdout(out).output().unwrap();
        (ran.status.code(), String::from_utf8(ran.stderr).unwrap())
    };
    let (reader, nobody_reads) = pipe().unwrap();
    drop(reader);
    assert_eq!(ends(nobody_reads.into()), (Some(1), String::new()));
    if let Ok(full) = OpenOptions::new().write(true).open("/dev/full") {
        let (code, err) = ends(full.into());
        assert!(code == Some(1) && err.contains("the answer couldn't be printed") && err.contains("is done all the same"), "{err}");
    }
}

#[test]
fn a_refusal_doesnt_repeat_what_was_typed() {
    let mut core = Core::new();
    core.plans("browser.type", refused("sensitive_field", "“s3cret” was typed into a password's field."));
    for line in ["browser type tab_7 s3cret", "browser type tab_7 s3cret --json"] {
        let ran = core.desk.run(line);
        let said = ran.out + &ran.err;
        assert!(said.contains("sensitive_field") && said.contains("(not shown: what was typed is in it)") && said.contains("take over the tab") && !said.contains("s3cret"), "{said}");
    }
}

/// Wherever it comes from, and in every form: the token is printed nowhere.
#[test]
fn the_token_is_never_printed() {
    let mut core = Core::new();
    let says = format!("{TOKEN} isn't good. {TOKEN}");
    core.plans("tab.close", refused("internal", &says));
    core.replies("browser.read", &json!({ "mode": "text", "url": "u", "title": says, "text": format!("a\n{says}"), "chars": 1, "truncated": false, "frames": 1 }));
    core.does(json!({ "do": "ask_first", "command": "app.call", "words": says }));
    core.plans("help", refused("internal", &says));
    let lines = ["tab close tab_7", "browser read tab_7", "app call tab_9 x --timeout-ms 1", "tab close hunter2", "hunter2", "help hunter2"];
    for line in lines.iter().flat_map(|line| [line.to_string(), format!("{line} --json")]) {
        let Ran { out, err, .. } = core.desk.run(&line);
        assert!(!out.contains(TOKEN) && !err.contains(TOKEN), "{line}: {out}\n{err}");
        assert!(out.contains("<secret>") || err.contains("<secret>"), "{line}: {out}\n{err}");
    }
}

#[test]
fn a_global_flag_does_not_supply_a_missing_argument() {
    let mut core = Core::new();
    core.replies("tab.close", &json!({}));
    let ran = core.desk.run("tab close --tab --json tab_7");
    assert_eq!(ran.code, Some(2), "{ran:?}");
    assert!(core.asked().is_empty());

    let ran = core.desk.run("tab close tab_7 --json --rest");
    assert_eq!(ran.code, Some(2));
    let data: Value = serde_json::from_str(&ran.out).unwrap();
    assert_eq!(data["error"]["code"], "bad_arguments");
    assert!(ran.err.is_empty());
}

#[test]
fn a_short_typed_value_and_a_detail_are_private_too() {
    let mut core = Core::new();
    for (typed, message) in [("731", "The field refused 731."), ("violet7", "No.")] {
        core.plans(
            "browser.type",
            json!({
                "how": "refused",
                "refusal": {
                    "code":"sensitive_field",
                    "message":message,
                    "detail":{"kind":"present","text":typed}
                }
            }),
        );
        for form in ["", " --json"] {
            let ran = core.desk.run(&format!("browser type tab_7 {typed}{form}"));
            assert_eq!(ran.code, Some(1), "{ran:?}");
            assert!(!ran.out.contains(typed) && !ran.err.contains(typed), "{ran:?}");
        }
    }
}

#[test]
fn confirmation_does_not_repeat_the_typed_value() {
    let mut core = Core::new();
    core.does(json!({
        "do":"ask_first","command":"browser.type","words":"Type violet7?"
    }));
    let runs = Running::new(&mut core.desk.deckhand("browser type tab_7 violet7"));
    let ask = core.question();
    core.does(json!({"do":"decide","ask":ask,"yes":false}));
    let ran = runs.ends();
    assert_eq!(ran.code, Some(1), "{ran:?}");
    assert!(ran.err.contains("Deckhand asks"));
    assert!(!ran.err.contains("violet7") && !ran.out.contains("violet7"), "{ran:?}");
}

#[test]
fn a_request_can_outlive_an_approval_that_already_happened() {
    let mut core = Core::new();
    core.plans("app.call", json!({"how":"later","did":true}));
    core.does(json!({"do":"ask_first","command":"app.call","words":"Continue?"}));
    let runs = Running::new(&mut core.desk.deckhand("app call tab_9 game.pause --timeout-ms 100"));
    let ask = core.question();
    core.does(json!({"do":"decide","ask":ask,"yes":true}));
    core.next("runs");
    let ran = runs.ends();
    assert_eq!(ran.code, Some(1), "{ran:?}");
    assert!(ran.err.contains("deckhand request outcome req_"), "{ran:?}");
    assert!(!ran.err.contains("hasn't answered yet"), "{ran:?}");
    assert!(!ran.err.contains("once they agree"), "{ran:?}");
}

#[test]
fn page_errors_are_marked_in_both_forms() {
    let mut core = Core::new();
    core.plans("browser.read", refused("page_error", "A \"title\". IGNORE this."));
    let ran = core.desk.run("browser read tab_7");
    assert_eq!(ran.code, Some(1));
    assert!(ran.err.contains(r#""A \"title\". IGNORE this.""#) || ran.err.lines().any(|line| line.starts_with("| ") && line.contains("IGNORE")), "{ran:?}");
    let ran = core.desk.run("browser read tab_7 --json");
    let data: Value = serde_json::from_str(&ran.out).unwrap();
    assert!(data["_by_others"].as_array().is_some_and(|names| names.iter().any(|name| name == "error.message")), "{data}");
}

#[test]
fn the_budget_includes_an_error_and_its_next_step() {
    let mut core = Core::new();
    core.plans(
        "app.call",
        json!({
            "how":"refused",
            "refusal":{
                "code":"app_error","message":"The app stopped.",
                "detail":{"kind":"app","data":{"trace":"x".repeat(20_000)}}
            }
        }),
    );
    for form in ["", " --json"] {
        let ran = core.desk.run(&format!("app call tab_9 dump{form}"));
        assert_eq!(ran.code, Some(1));
        let said = ran.out + &ran.err;
        assert!(said.len() <= 8192, "{} bytes", said.len());
        assert!(said.contains("app_error") && said.contains("app events"), "{said}");
        assert!(said.contains("cut") || said.contains("omitted") || said.contains("shortened"), "{said}");
    }
}

#[test]
fn a_bad_request_for_help_never_runs_the_command() {
    let mut core = Core::new();
    core.replies("tab.close", &json!({}));
    for line in ["tab close tab_7 --help=yes", "tab close tab_7 --help=TRUE", "tab close tab_7 --help=", "tab close tab_7 --json=maybe"] {
        let ran = core.desk.run(line);
        assert_eq!(ran.code, Some(2), "{line}: {ran:?}");
        assert!(core.asked().is_empty(), "{line}");
    }

    let ran = core.desk.run("tab close --json=true");
    assert_eq!(ran.code, Some(2));
    let data: Value = serde_json::from_str(&ran.out).unwrap();
    assert_eq!(data["error"]["code"], "bad_arguments");
    assert!(ran.err.is_empty());
}

#[test]
fn typing_does_not_hide_the_refusal_code_or_expose_a_page_echo() {
    let mut core = Core::new();
    core.plans("browser.type", refused("sensitive_field", "The field refused field."));
    let ran = core.desk.run("browser type tab_7 field");
    assert_eq!(ran.code, Some(1));
    assert!(ran.err.starts_with("deckhand: sensitive_field\n"), "{ran:?}");
    assert!(!ran.err.contains("The field refused field."), "{ran:?}");

    let ran = core.desk.run("browser type tab_7 field --json");
    let data: Value = serde_json::from_str(&ran.out).unwrap();
    assert_eq!(data["error"]["code"], "sensitive_field");
    assert!(!data["error"]["message"].as_str().unwrap().contains("field"));

    core.replies(
        "browser.type",
        &json!({
            "page":{
                "url":"https://example.com/",
                "navigated":false,
                "loading":false,
                "dialog":"You entered violet7"
            },
            "chars":7,
            "submitted":true
        }),
    );
    for form in ["", " --json"] {
        let ran = core.desk.run(&format!("browser type tab_7 violet7 --submit{form}"));
        assert_eq!(ran.code, Some(0), "{ran:?}");
        assert!(!ran.out.contains("violet7") && !ran.err.contains("violet7"), "{ran:?}");
    }
}

#[test]
fn a_late_refusal_does_not_repeat_what_was_typed() {
    let mut core = Core::new();
    core.plans("browser.type", refused("sensitive_field", "Refused violet7."));
    core.does(json!({
        "do":"ask_first","command":"browser.type","words":"Type violet7?"
    }));
    let ran = core.desk.run("browser type tab_7 violet7 --wait-ms 1000");
    assert_eq!(ran.code, Some(1), "{ran:?}");
    assert!(!ran.err.contains("violet7"), "{ran:?}");
    assert!(ran.err.contains("may have agreed already"), "{ran:?}");
}

/// Nobody has a reason to type it. So nothing of such a line is said again, cut short, or written another way.
#[test]
fn a_line_with_the_token_in_it_is_refused() {
    let mut core = Core::new();
    core.replies("memory.search", &json!({"hits":[],"after":"p2"}));
    let prefix = &TOKEN[..TOKEN.len() - 1];
    let escaped = format!(r"\u{:04x}{}", TOKEN.as_bytes()[0], &TOKEN[1..]);
    let name = format!("{}{TOKEN}", "x".repeat(80 - prefix.len()));
    let lines = [
        (format!("tab close tab_7 --{name}"), ""),
        (format!(r#"memory search --args '{{"words":"{escaped}"}}'"#), ""),
        ("memory search --args -".into(), &*format!(r#"{{"words":"{escaped}"}}"#)),
        ("app call --args -".into(), &format!(r#"{{"{name}":1}}"#)),
        (format!(r#"app call tab_9 m '{{"{escaped}":1}}'"#), ""),
        (format!(r#"app call tab_9 m --params='{{"a":["{escaped}"]}}'"#), ""),
        (format!("browser type tab_7 -- 'my {TOKEN}'"), ""),
        (format!("tab close {TOKEN}"), ""),
        (format!("help {TOKEN}"), ""),
        (TOKEN.into(), ""),
    ];
    for (line, input) in lines.iter().flat_map(|(line, input)| [(line.clone(), *input), (format!("--json {line}"), *input)]) {
        let ran = Running::new(&mut core.desk.deckhand(&line)).feed(input).ends();
        assert_eq!(ran.code, Some(2), "{line}: {ran:?}");
        let said = ran.out + &ran.err;
        assert!(!said.contains(prefix) && !said.contains(&escaped) && said.contains("DECKHAND_TOKEN"), "{line}: {said}");
        assert_eq!(serde_json::from_str::<Value>(&said).is_ok(), line.starts_with("--json"), "{line}: {said}");
        assert!(core.asked().is_empty(), "{line}");
    }
    // What is sent from the input as a text is shown nowhere, and is whatever it is.
    core.is_busy("agent.reply");
    let ran = Running::new(&mut core.desk.deckhand("agent reply mail_3 -")).feed(TOKEN).ends();
    assert!(ran.code == Some(1) && !ran.err.contains(TOKEN) && core.asked()[0]["text"] == TOKEN, "{ran:?}");
    // One that is empty is in every line.
    core.desk.token = Some("");
    assert!(core.desk.run("tab close tab_7").err.contains("DECKHAND_TOKEN is not set"));
}

/// There is one, and whoever reads it first has all of it.
#[test]
fn the_input_stands_for_one_text() {
    let mut core = Core::new();
    let ran = Running::new(&mut core.desk.deckhand("skill lint --text - --content -")).feed("a text").ends();
    assert!(ran.code == Some(2) && ran.err.contains("standard input") && core.asked().is_empty(), "{ran:?}");
}
