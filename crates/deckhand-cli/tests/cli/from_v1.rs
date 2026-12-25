//! What v1's command line could be told, and how the same is said now: the lines of v1's own tests (`cli_test.odin`,
//! `peer_test.odin`), each with the command that has to reach the core. Names and forms are v2's; nothing that could be done
//! with a line of v1's is missing here without its reason.

use serde_json::{Value, json};

use crate::rig::{Core, Running, TOKEN};

/// v1's line, v2's, and the command.
fn lines() -> Vec<(&'static str, &'static str, Value)> {
    let selector = |selector: &str| json!({ "kind": "selector", "selector": selector });
    let folder = "/x";
    vec![
        ("tabs", "browser tabs", json!({ "type": "browser.tabs" })),
        ("open example.com", "browser open example.com", json!({ "type": "browser.open", "url": "example.com" })),
        ("navigate 7 https://x.org", "browser navigate tab_7 https://x.org", json!({ "type": "browser.navigate", "tab": "tab_7", "url": "https://x.org" })),
        ("back 7", "browser back tab_7", json!({ "type": "browser.back", "tab": "tab_7" })),
        ("forward 7", "browser forward tab_7", json!({ "type": "browser.forward", "tab": "tab_7" })),
        ("reload 7", "browser reload tab_7", json!({ "type": "browser.reload", "tab": "tab_7" })),
        ("stop 7", "browser stop tab_7", json!({ "type": "browser.stop", "tab": "tab_7" })),
        ("read 7 --mode outline --max=500", "browser read tab_7 --mode outline --max-chars=500", json!({ "type": "browser.read", "tab": "tab_7", "mode": "outline", "max_chars": 500 })),
        ("read 7 --selector #a", "browser read tab_7 --selector '#a'", json!({ "type": "browser.read", "tab": "tab_7", "selector": "#a" })),
        (
            "screenshot 7 --rect 0,0,800,600",
            "browser screenshot tab_7 --rect 0,0,800,600",
            json!({ "type": "browser.screenshot", "tab": "tab_7", "rect": { "x": 0.0, "y": 0.0, "w": 800.0, "h": 600.0 } }),
        ),
        ("wait 7 load", "browser wait tab_7 --loaded", json!({ "type": "browser.wait", "tab": "tab_7", "until": { "kind": "loaded" } })),
        (
            "wait 7 selector a.b --timeout 9",
            "browser wait tab_7 --selector a.b --timeout-ms 9000",
            json!({ "type": "browser.wait", "tab": "tab_7", "until": { "kind": "selector", "selector": "a.b" }, "timeout_ms": 9000 }),
        ),
        ("wait 7 text Saved", "browser wait tab_7 --text Saved", json!({ "type": "browser.wait", "tab": "tab_7", "until": { "kind": "text", "text": "Saved" } })),
        ("wait 7 url /done", "browser wait tab_7 --url /done", json!({ "type": "browser.wait", "tab": "tab_7", "until": { "kind": "url", "url": "/done" } })),
        (
            "click 7 ref=e3 --double --modifiers meta,shift",
            "browser click tab_7 ref=e3 --double --modifiers meta,shift",
            json!({ "type": "browser.click", "tab": "tab_7", "at": selector("ref=e3"), "double": true, "modifiers": ["meta", "shift"] }),
        ),
        (
            "click 7 --x 10 --y 20.5 --button right",
            "browser click tab_7 --x 10 --y 20.5 --button right",
            json!({ "type": "browser.click", "tab": "tab_7", "at": { "kind": "point", "x": 10.0, "y": 20.5 }, "button": "right" }),
        ),
        ("hover 7 a.menu", "browser hover tab_7 a.menu", json!({ "type": "browser.hover", "tab": "tab_7", "at": selector("a.menu") })),
        (
            "type 7 'hi \"there\"' --selector #q --submit",
            "browser type tab_7 'hi \"there\"' --selector '#q' --submit",
            json!({ "type": "browser.type", "tab": "tab_7", "text": "hi \"there\"", "selector": "#q", "submit": true }),
        ),
        ("type 7 '' --clear", "browser type tab_7 '' --clear", json!({ "type": "browser.type", "tab": "tab_7", "text": "", "clear": true })),
        ("type 7 -- -x", "browser type tab_7 -- -x", json!({ "type": "browser.type", "tab": "tab_7", "text": "-x" })),
        ("type 7 - (from the input)", "browser type tab_7 -", json!({ "type": "browser.type", "tab": "tab_7", "text": "line 1\nline 2" })),
        ("press 7 ' Shift+Tab   Enter '", "browser press tab_7 Shift+Tab Enter", json!({ "type": "browser.press", "tab": "tab_7", "keys": "Shift+Tab Enter" })),
        ("scroll 7 --dy -300 --dx 5", "browser scroll tab_7 --dy -300 --dx 5", json!({ "type": "browser.scroll", "tab": "tab_7", "dx": 5.0, "dy": -300.0 })),
        (
            "select 7 select#s --label Large",
            "browser select tab_7 select#s --label Large",
            json!({ "type": "browser.select", "tab": "tab_7", "selector": "select#s", "option": { "by": "label", "label": "Large" } }),
        ),
        ("select 7 s --value=1", "browser select tab_7 s --value=1", json!({ "type": "browser.select", "tab": "tab_7", "selector": "s", "option": { "by": "value", "value": "1" } })),
        ("upload 7 ref=e1 /a/b.pdf /c.txt", "browser upload tab_7 ref=e1 /a/b.pdf /c.txt", json!({ "type": "browser.upload", "tab": "tab_7", "selector": "ref=e1", "paths": ["/a/b.pdf", "/c.txt"] })),
        ("console 7 --since 12 --limit 5", "browser console tab_7 --after 12 --limit 5", json!({ "type": "browser.console", "tab": "tab_7", "after": 12, "limit": 5 })),
        ("network 7", "browser network tab_7", json!({ "type": "browser.network", "tab": "tab_7", "limit": 100 })),
        ("comments", "comment list", json!({ "type": "comment.list" })),
        ("comments 3", "comment list tab_3", json!({ "type": "comment.list", "tab": "tab_3" })),
        ("app call 9 tab.describe", "app call tab_9 tab.describe", json!({ "type": "app.call", "tab": "tab_9", "method": "tab.describe" })),
        (
            "app call 9 g.p '{\"on\": true}' --timeout 30",
            "app call tab_9 g.p '{\"on\":\ntrue}' --timeout-ms 30000",
            json!({ "type": "app.call", "tab": "tab_9", "method": "g.p", "params": { "on": true }, "timeout_ms": 30000 }),
        ),
        (
            "app input 9 '[{\"event\":\"key\",\"key\":\"w\"}]'",
            "app input tab_9 '[{\"event\":\"key\",\"action\":\"down\",\"key\":\"w\"}]'",
            json!({ "type": "app.input", "tab": "tab_9", "events": [{ "event": "key", "action": "down", "key": "w" }] }),
        ),
        ("app events 9 log --since 3", "app events tab_9 log --after 3", json!({ "type": "app.events", "tab": "tab_9", "topic": "log", "after": 3, "limit": 100 })),
        ("app screenshot 9", "app screenshot tab_9", json!({ "type": "app.screenshot", "tab": "tab_9" })),
        ("app open 'my game' --title G", "app open 'my game' --title G", json!({ "type": "app.open", "app": { "kind": "listed", "name": "my game" }, "title": "G" })),
        ("app close 9 --comments drop", "tab close tab_9 --comments drop", json!({ "type": "tab.close", "tab": "tab_9", "comments": "drop" })),
        ("app restart 9", "app restart tab_9", json!({ "type": "app.restart", "tab": "tab_9" })),
        ("app list-declared", "app list", json!({ "type": "app.list" })),
        ("state", "state", json!({ "type": "state.get" })),
        ("show docs/a.md", "file show /x/docs/a.md", json!({ "type": "file.show", "path": format!("{folder}/docs/a.md") })),
        ("show /x/notes.txt --line 12", "file show /x/notes.txt --line 12", json!({ "type": "file.show", "path": "/x/notes.txt", "line": 12 })),
        ("show README.md --anchor #setup", "file show /x/README.md --anchor '#setup'", json!({ "type": "file.show", "path": "/x/README.md", "anchor": "#setup" })),
        ("show -- '-odd name.txt'", "file show -- '/x/-odd name.txt'", json!({ "type": "file.show", "path": "/x/-odd name.txt" })),
        ("peer list --project-id 3", "agent list --project prj_3", json!({ "type": "agent.list", "project": "prj_3" })),
        (
            "peer send 49 'check build' --expected-session-id sess-pi --cwd-guard /repo/wt",
            "agent send tab_49 'check build' --conversation conv_0199a --folder /repo/wt",
            json!({ "type": "agent.send", "to": "tab_49", "text": "check build", "conversation": "conv_0199a", "folder": "/repo/wt" }),
        ),
        ("peer send 49 - (from the input)", "agent send tab_49 -", json!({ "type": "agent.send", "to": "tab_49", "text": "line 1\nline 2" })),
        (
            "peer ask 49 'what failed?' --ttl 600",
            "agent send tab_49 'what failed?' --expects-reply --expires-ms 600000",
            json!({ "type": "agent.send", "to": "tab_49", "text": "what failed?", "expects_reply": true, "expires_ms": 600_000 }),
        ),
        ("peer wait pa_3 --timeout 10", "wait --mail mail_3 --timeout-ms 10000", json!({ "type": "wait", "any": [{ "kind": "reply", "mail": "mail_3" }], "timeout_ms": 10000 })),
        ("peer reply pa_3 'fixed in commit abc'", "agent reply mail_3 'fixed in commit abc'", json!({ "type": "agent.reply", "mail": "mail_3", "text": "fixed in commit abc" })),
        ("peer cancel pa_3", "agent mail-cancel mail_3", json!({ "type": "agent.mail_cancel", "mail": "mail_3" })),
        ("peer pending", "agent inbox", json!({ "type": "agent.inbox" })),
        ("peer read pm_9", "agent inbox mail_9", json!({ "type": "agent.inbox", "mail": "mail_9" })),
        ("skill list --status draft --project-id 2", "skill list --status draft --project prj_2", json!({ "type": "skill.list", "status": "draft", "project": "prj_2" })),
        ("skill list --name deploy", "skill list --skill deploy", json!({ "type": "skill.list", "edit": "deploy" })),
        (
            "skill write --op add --name deploy --description 'Check' --body '1. Run.' --harness pi --evidence log --why asked --locked",
            "skill write add deploy --description Check --body '1. Run.' --harnesses pi --evidence log --why asked --locked",
            json!({ "type": "skill.write", "op": "add", "skill": "deploy", "description": "Check", "body": "1. Run.", "scope": { "harnesses": ["pi"] }, "evidence": "log", "why": "asked", "locked": true }),
        ),
        (
            "skill write --op update --name deploy --body-file - --expected-version 1 --unlock",
            "skill write update deploy --body - --version 1 --locked=false",
            json!({ "type": "skill.write", "op": "update", "skill": "deploy", "body": "line 1\nline 2", "version": 1, "locked": false }),
        ),
        ("skill lint --content '# a'", "skill lint '# a'", json!({ "type": "skill.lint", "text": "# a" })),
        ("skill graduate deploy --expected-version 1 --pinned", "skill graduate deploy --version 1 --pinned", json!({ "type": "skill.graduate", "skill": "deploy", "version": 1, "pinned": true })),
        ("mod list", "plugin list", json!({ "type": "plugin.list" })),
        ("mod check", "plugin check", json!({ "type": "plugin.check" })),
    ]
}

#[test]
fn what_v1_took_can_be_said() {
    let mut core = Core::of(json!({ "kind": "agent", "agent": "agt_1", "level": "free", "token": TOKEN }));
    let mut wrong = vec![];
    for (v1, line, command) in lines() {
        core.is_busy(command["type"].as_str().unwrap());
        let runs = Running::new(&mut core.desk.deckhand(line)).feed("line 1\nline 2\n");
        let (sent, ran) = core.sent_by(runs);
        if sent != [command.clone()] {
            wrong.push(format!("{v1}\n  {line}\n  {command}\n  {sent:?}\n  {}", ran.err));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// Each of these v1 refused before it sent anything, and so does v2. What a value means is the core's to say, for whoever sends
/// it: a message of nothing but spaces, a key that there isn't, line 0, a picture without a width.
#[test]
fn what_v1_refused_is_refused() {
    let mut core = Core::new();
    let refused = [
        "nope",
        "browser",
        "browser read",
        "browser read tab_0",
        "browser read x",
        "browser read tab_7 --mode pdf",
        "browser read tab_7 --bogus",
        "browser open",
        "browser wait tab_7",
        "browser wait tab_7 --text",
        "browser wait tab_7 soon",
        "browser click tab_7",
        "browser click tab_7 a --x 1 --y 2",
        "browser click tab_7 --x 1",
        "browser click tab_7 a --button side",
        "browser click tab_7 a --modifiers hyper",
        "browser type tab_7",
        "browser select tab_7 s",
        "browser select tab_7 s --label a --value b",
        "browser upload tab_7 sel",
        "browser screenshot tab_7 --rect 0,0,5",
        "browser tabs extra",
        "app",
        "app fly",
        "app call tab_9",
        "app call tab_9 m [1]",
        "app input tab_9 '{}'",
        "app open",
        "app open a b",
        "app open a --argv x",
        "app restart tab_9 --comments drop",
        "app list x",
        "tab close",
        "tab close x",
        "tab close tab_9 --comments keep",
        "file show",
        "file show a b",
        "file show a --line x",
        "file show a --line 1.5",
        "agent bogus",
        "agent list extra",
        "agent list --project prj_0",
        "agent send",
        "agent send tab_0 hi",
        "agent send tab_7",
        "agent send tab_7 hi extra",
        "agent reply mail_1",
        "agent mail-cancel",
        "wait --mail",
        "wait --mail mail_1 --timeout-ms -5",
        "wait --mail mail_1 --timeout-ms abc",
        "skill write bogus x",
        "skill list --status bogus",
        "plugin propose",
        "plugin bogus",
    ];
    let mut taken = vec![];
    for line in refused {
        let runs = Running::new(&mut core.desk.deckhand(line));
        let (sent, ran) = core.sent_by(runs);
        if !sent.is_empty() || ran.code != Some(2) {
            taken.push((line, sent, ran));
        }
    }
    assert!(taken.is_empty(), "{taken:#?}");
}
