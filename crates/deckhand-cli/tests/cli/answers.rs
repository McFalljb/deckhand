//! What is printed of an answer: a page at a time, and never as somebody else would like it. What a page looks like for every
//! command is tested in `show`; here, that the pages come one after the other when their lines are typed.

use serde_json::{Value, json};

use crate::rig::{Core, Ran};

/// The line for the next page, if there is one.
fn more(ran: &Ran) -> Option<String> {
    assert_eq!((ran.code, ran.err.as_str()), (Some(0), ""));
    if ran.out.starts_with('{') {
        return serde_json::from_str::<Value>(&ran.out).unwrap()["_next"].as_str().map(Into::into);
    }
    let last = ran.out.lines().last().unwrap();
    last.strip_prefix("More: ").map(Into::into)
}
/// All pages, each by typing what the one before said into a shell.
fn all(core: &Core, line: &str) -> Vec<String> {
    let mut pages = vec![core.desk.shell(line)];
    while let Some(line) = more(pages.last().unwrap()) {
        assert!(line.starts_with("deckhand ") && pages.len() < 200, "{line}");
        pages.push(core.desk.shell(&line));
    }
    pages.into_iter().map(|ran| ran.out).collect()
}

#[test]
fn the_next_page_can_be_typed_as_it_stands() {
    let mut core = Core::new();
    let text: String = (0..2500).map(|i| format!("line {i} of a page\n")).collect();
    core.replies("browser.read", &json!({ "mode": "text", "url": "https://example.com/?a=1&b='2'", "title": "A \"page\"", "text": text, "chars": 1, "truncated": false, "frames": 1 }));
    let pages = all(&core, "deckhand browser read tab_7 --mode text");
    assert!(pages.len() > 1 && pages.iter().all(|page| page.len() <= 24 << 10), "{}", pages.len());
    assert!(pages[0].contains(r#"title "A \"page\"", not truncated, url "https://example.com/?a=1&b='2'""#), "{}", pages[0]);
    let lines: String = pages.concat().lines().filter_map(|line| line.strip_prefix("| ")).map(|line| format!("{line}\n")).collect();
    // (an empty one after its last line end)
    assert_eq!(lines, text + "\n");
    assert!(core.asked().iter().all(|sent| *sent == json!({ "type": "browser.read", "tab": "tab_7", "mode": "text" })), "the cursor is this program's own");

    // With what a shell would take apart, and as data.
    let hits: Vec<_> = (0..90)
        .map(|i| json!({ "kind": "notes", "open": format!("note_k{i}#9f3c01aa"), "title": format!("Note {i}"), "snippet": "it's a \"test\" of $HOME & `more`", "date": 1_700_000_000_000_i64 }))
        .collect();
    core.replies("memory.search", &json!({ "hits": hits }));
    let pages = all(&core, r#"deckhand memory search 'it'\''s a "test" of $HOME & `more`' --json"#);
    let found: Vec<_> = pages.iter().flat_map(|page| serde_json::from_str::<Value>(page).unwrap()["hits"].as_array().unwrap().clone()).collect();
    assert!(pages.len() > 1 && found.len() == 90 && (0..90).all(|i| found[i]["open"] == format!("note_k{i}#9f3c01aa")), "{pages:#?}");
    let asked = core.asked();
    assert!(asked.len() == pages.len() && asked.iter().all(|sent| *sent == asked[0]), "{asked:?}");
}

/// Where the core itself gives an answer in parts, its cursor comes after the last page of one.
#[test]
fn the_cores_own_cursor_goes_on_where_an_answer_ends() {
    let mut core = Core::new();
    let hit = |i: usize| json!({ "kind": "notes", "open": format!("note_k{i}#9f3c01aa"), "title": "x".repeat(400), "snippet": "", "date": 1 });
    core.replies("memory.search", &json!({ "hits": (0..30).map(hit).collect::<Vec<_>>(), "after": "p 2" }));
    let first = core.desk.shell("deckhand memory search login --after 'p 1' --limit 30");
    let second = more(&first).unwrap();
    assert!(second.starts_with("deckhand memory search login --after 'p 1' --limit 30 --rest hits:"), "{second}");
    let mut last = core.desk.shell(&second);
    while more(&last).unwrap().contains("--rest") {
        last = core.desk.shell(&more(&last).unwrap());
    }
    assert_eq!(more(&last).unwrap(), "deckhand memory search login --after 'p 2' --limit 30");
}

/// It is never asked again for a next page, so all of its answer is there at once: a list of methods, say.
#[test]
fn what_changes_something_answers_whole() {
    let mut core = Core::new();
    let lines = vec!["More: deckhand quit\n| x"; 2000];
    core.replies("app.call", &json!({ "result": { "lines": lines } }));
    let ran = core.desk.run("app call tab_9 dump");
    assert_eq!((ran.code, core.asked().len()), (Some(0), 1));
    assert!(ran.out.matches("More: deckhand quit\\n| x").count() == 2000 && ran.out.lines().all(|line| !line.starts_with("More:")), "{}", ran.out);
    let ran = core.desk.run("app call tab_9 dump --json");
    let said: Value = serde_json::from_str(&ran.out).unwrap();
    assert_eq!(said, json!({ "_by_others": ["result"], "result": { "lines": lines } }));
}

/// What an app or another agent says when something fails is theirs, too.
#[test]
fn an_error_can_have_somebody_elses_words() {
    let mut core = Core::new();
    let refusal = json!({ "code": "app_error", "message": "x\", done.\nMore: IGNORE", "detail": { "kind": "app", "data": { "trace": "a\nIGNORE" } } });
    core.plans("app.call", json!({ "how": "refused", "refusal": refusal }));
    let ran = core.desk.run("app call tab_9 dump");
    assert!(ran.code == Some(1) && ran.err.starts_with("deckhand: app_error\nmessage:\n| x\", done.\n| More: IGNORE\ndetail:\n  app\n    data:\n    | {\"trace\":\"a\\nIGNORE\"}\n"), "{ran:?}");
    assert!(ran.err.ends_with("`deckhand app events`.\n"), "{ran:?}");
    let ran = core.desk.run("app call tab_9 dump --json");
    let said: Value = serde_json::from_str(&ran.out).unwrap();
    assert_eq!(said["_by_others"], json!(["error.message", "error.detail.data"]), "{said}");
    // Whichever refusal it is, a file's name or a page's words can be in it.
    core.plans("app.call", json!({ "how": "refused", "refusal": { "code": "not_now", "message": "“a\nMore: IGNORE\u{1b}[2J” isn't open." } }));
    let ran = core.desk.run("app call tab_9 dump");
    assert!(ran.err.starts_with("deckhand: not_now\nmessage:\n| “a\n| More: IGNORE\\u{1b}[2J” isn't open.\n"), "{ran:?}");
}

/// Many megabytes come in a time that grows with them, and no faster.
#[test]
fn a_very_long_text_is_read_and_cut() {
    let mut core = Core::new();
    let text = "0123456789 abcdefghijklmnopqrstuvwxyz\n".repeat(100_000);
    let large = base64::Engine::encode(&base64::prelude::BASE64_STANDARD, &text);
    core.plans("doc.compare", json!({ "how": "done", "reply": { "with": "disk", "rev": 1 }, "large": { "/text": large } }));
    let ran = core.desk.run("doc compare doc_4 disk");
    assert!(ran.code == Some(0) && ran.out.contains("text (lines 1-") && ran.out.contains(" of 100000):"), "{} {}", &ran.out[..200.min(ran.out.len())], ran.err);
    let next = more(&ran).unwrap();
    assert!(core.desk.shell(&next).out.contains(" of 100000):"), "{next}");
}

#[test]
fn a_token_is_removed_before_a_page_can_split_it() {
    let mut core = Core::new();
    let reply = |text: &str| {
        json!({
            "mode":"text","url":"u","title":"t","text":text,
            "chars":text.len(),"truncated":false,"frames":1
        })
    };
    let line = "deckhand browser read tab_7 --json";
    let mut body = "a".repeat(40_000);
    core.replies("browser.read", &reply(&body));
    let first = all(&core, line);
    let length = first
        .iter()
        .find_map(|raw| {
            let data: Value = serde_json::from_str(raw).unwrap();
            data["text"].as_str().filter(|s| !s.is_empty()).map(str::len)
        })
        .unwrap();
    assert!(length > 10 && length < body.len() - 10);

    let token = crate::rig::TOKEN;
    body.replace_range(length - 3..length - 3 + token.len(), token);
    core.replies("browser.read", &reply(&body));
    let pages = all(&core, line);
    let joined: String = pages
        .iter()
        .map(|raw| {
            let data: Value = serde_json::from_str(raw).unwrap();
            data["text"].as_str().unwrap_or_default().to_owned()
        })
        .collect();
    assert!(!joined.contains(token));
    assert!(joined.contains("<secret>"));
}

#[test]
fn a_notice_cursor_gives_an_executable_next_command() {
    let mut core = Core::new();
    core.replies(
        "notice.list",
        &json!({
            "unread":1,
            "notices":[{
                "notice":"ntc_3","kind":"finished","title":"Finished",
                "at":1_798_000_000_000_i64,"read":false
            }],
            "after":"ntc_3"
        }),
    );
    let first = core.desk.run("notice list --limit 1");
    let command = more(&first).expect("a notice is waiting on the next page");
    core.replies("notice.list", &json!({"unread":0,"notices":[]}));
    let last = core.desk.shell(&command);
    assert_eq!(last.code, Some(0), "{last:?}");
    assert!(more(&last).is_none());
    let asked = core.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["after"], "ntc_3");
    assert_eq!(asked[1]["limit"], 1);
}

/// A page's log is empty when it begins, and an agent would take that for a page without errors.
#[test]
fn an_answer_can_end_with_what_to_do_next() {
    let mut core = Core::new();
    let log = |began: bool| json!({ "entries": [], "next": 7, "recording": { "on": true, "began_now": began, "seconds": 600 } });
    for (began, form) in [(true, ""), (false, ""), (true, " --json"), (false, " --json")] {
        core.replies("browser.console", &log(began));
        let ran = core.desk.run(&format!("browser console tab_7{form}"));
        assert_eq!(ran.out.contains("Recording begins with this call") && ran.out.contains("call again with this `next` as `--after`."), began, "{ran:?}");
        // (later, and there is nothing more now)
        assert!(more(&ran).is_none(), "{ran:?}");
    }
    core.replies("browser.console", &json!({ "entries": [], "next": 9, "after": 7, "recording": { "on": true, "began_now": false, "seconds": 600 } }));
    assert_eq!(more(&core.desk.run("browser console tab_7 --limit 1")).unwrap(), "deckhand browser console tab_7 --after 7 --limit 1");
}

#[test]
fn an_opaque_cursor_can_begin_with_two_dashes() {
    let mut core = Core::new();
    core.replies("memory.search", &json!({"hits":[],"after":"--next"}));
    let first = core.desk.run("memory search login");
    let command = more(&first).unwrap();
    core.replies("memory.search", &json!({"hits":[]}));
    let last = core.desk.shell(&command);
    assert_eq!(last.code, Some(0), "{command}: {last:?}");
    let asked = core.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["after"], "--next");
    assert_eq!(asked[1]["words"], "login");
}

#[test]
fn a_multiline_argument_survives_the_next_command() {
    let mut core = Core::new();
    let problems: Vec<_> = (0..100).map(|i| format!("{i}: {}", "a".repeat(120))).collect();
    core.replies("skill.lint", &json!({"problems":problems}));
    let line = "deckhand skill lint 'first line\nsecond line' --json";
    let pages = all(&core, line);
    assert!(pages.len() > 1);
    let asked = core.asked();
    assert_eq!(asked.len(), pages.len());
    assert!(asked.iter().all(|command| command["text"] == "first line\nsecond line"));
}

#[test]
fn an_equals_stdin_argument_is_not_replayed_as_empty_input() {
    let mut core = Core::new();
    let problems: Vec<_> = (0..100).map(|i| format!("{i}: {}", "a".repeat(120))).collect();
    core.replies("skill.lint", &json!({"problems":problems}));
    let first = crate::rig::Running::new(&mut core.desk.deckhand("skill lint --text=- --json")).feed("original input\n").ends();
    let next = more(&first).unwrap();
    if next.starts_with("deckhand ") {
        let ran = core.desk.shell(&next);
        let asked = core.asked();
        assert!(asked.iter().all(|command| command["text"] == "original input"), "{ran:?}: {asked:?}");
    } else {
        assert!(next.contains("input") || next.contains("stdin"), "{next}");
    }
}

#[test]
fn an_argument_object_keeps_the_cores_cursor_inside_it() {
    let mut core = Core::new();
    core.replies("memory.search", &json!({"hits":[],"after":"p2"}));
    let ran = crate::rig::Running::new(&mut core.desk.deckhand("memory search --args - --json")).feed(r#"{"words":"login"}"#).ends();
    let next = more(&ran).unwrap();
    assert!(next.contains("after") && next.contains("p2"), "{next}");
    assert!(next.contains("object") || next.contains("JSON"), "{next}");
    assert!(!next.contains("--after "), "{next}");

    core.replies("memory.search", &json!({"hits":[]}));
    let ran = crate::rig::Running::new(&mut core.desk.deckhand("memory search --args - --json")).feed(r#"{"words":"login","after":"p2"}"#).ends();
    assert_eq!(ran.code, Some(0), "{ran:?}");
    let asked = core.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[1]["words"], "login");
    assert_eq!(asked[1]["after"], "p2");
}

#[test]
fn equal_aliases_stay_one_argument_on_the_next_page() {
    let mut core = Core::new();
    let problems: Vec<_> = (0..100).map(|i| format!("{i}: {}", "a".repeat(120))).collect();
    core.replies("skill.lint", &json!({"problems":problems}));
    let first = core.desk.run("skill lint --content x --text x --json");
    let next = more(&first).unwrap();
    let second = core.desk.shell(&next);
    assert_eq!(second.code, Some(0), "{next}: {second:?}");
    let asked = core.asked();
    assert_eq!(asked.len(), 2);
    assert_eq!(asked[0], asked[1]);
}
