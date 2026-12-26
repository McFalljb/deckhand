//! From what an agent typed or called to the command that is sent (`catalogue::given`), the same way for the CLI, MCP and
//! Pi. And what `deckhand_read` and `deckhand_run` let through.

use std::collections::BTreeMap;

use deckhand_protocol::{
    catalogue::{
        Does, Many, Own, Takes,
        given::{self, ALIASES, Edge, Given, Named},
        names::{self, Reader},
        tools::{self, Agent, Harness, Local, Profile, Tool},
    },
    command::{Command, CommandName, agents::ImageData},
    error::{ErrorCode, Refusal},
    limits::{LINE_CHARS_MAX, URL_BYTES_MAX},
};
use serde_json::{Value, json};

/// An agent in `/work/web`, and how it gives what it says: on a line, or by a tool.
struct Here(Reader<'static>);
const LINE: Here = Here(Reader::Line);
const CALL: Here = Here(Reader::Agent(AGENT));
/// It has the two tools that take a line, and may use nothing.
const AGENT: Agent<'_> = Agent { profile: Profile { harness: Harness::Pi, shell: false }, given: &[Tool::Read, Tool::Run], may: &[] };
impl Edge for Here {
    fn reader(&self) -> Reader<'_> {
        self.0
    }
    fn whole(&self, path: &str) -> Result<String, String> {
        Ok(if path.starts_with(['/', '~']) { path.into() } else { format!("/work/web/{path}") })
    }
    fn input(&self) -> Result<String, String> {
        Ok("two\nlines\n".into())
    }
    fn picture(&self, path: &str) -> Result<ImageData, String> {
        Err(format!("there is no {path}"))
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        Ok([("plugin.toml".into(), format!("from {path}"))].into())
    }
}

fn typed(line: &str) -> Result<Command, Refusal> {
    let typed = given::split(line)?;
    let Some((Named::Command(command), rest)) = given::find(&typed) else { panic!("no command: {line}") };
    given::command(command, given::words(command.entry().unwrap().args, rest, &LINE)?, &LINE)
}
/// A tool call's arguments, as a harness writes them.
fn args(json: &str) -> Given {
    serde_json::from_str(json).unwrap()
}
fn called(command: CommandName, given: Value) -> Result<Command, Refusal> {
    given::command(command, args(&given.to_string()), &CALL)
}
/// By one of the two tools that take a line.
fn by_tool(tool: Tool, line: &str, input: Option<&str>, edge: &Here) -> Result<Command, Refusal> {
    tools::line(tool, line, input, edge).map(|called| called.command.unwrap())
}
fn sent(command: Result<Command, Refusal>) -> Value {
    serde_json::to_value(command.unwrap()).unwrap()
}
fn why(command: Result<Command, Refusal>) -> String {
    let refusal = command.unwrap_err();
    assert_eq!(refusal.code(), ErrorCode::BadArguments, "{}", refusal.message());
    refusal.message().into()
}

/// Every example, typed and called: the arguments by their place, all of them by name, and as a tool's JSON.
#[test]
fn however_it_is_given_it_is_the_same_command() {
    for named in Named::all() {
        let Named::Command(command) = named else { continue };
        let entry = command.entry().unwrap();
        let words = given::split(entry.example).unwrap();
        let given = given::words(entry.args, &words, &LINE).unwrap();
        let one = sent(given::command(command, given.clone(), &LINE));

        assert_eq!(one, sent(typed(&format!("deckhand {} {}", named.words(), entry.example))), "{command}");
        let mut flags = vec![];
        for (name, value) in &given {
            let value: Value = value.read().unwrap();
            let several = value.as_array().filter(|_| entry.args.iter().any(|arg| arg.name == name && arg.many == Many::Again));
            for value in several.map_or(vec![&value], |values| values.iter().collect()) {
                flags.push(format!("--{}={}", name.replace('_', "-"), value.as_str().map_or(value.to_string(), Into::into)));
            }
        }
        assert_eq!(one, sent(given::words(entry.args, &flags, &LINE).and_then(|given| given::command(command, given, &LINE))), "{command}: {flags:?}");
    }
}

#[test]
fn an_alias_stands_for_its_name() {
    let tools = Tool::all().into_iter().map(Tool::args);
    let lists: Vec<_> = Named::all().map(Named::args).chain(tools).collect();
    for (alias, name) in ALIASES {
        let mut used = 0;
        for args in lists.iter().filter(|args| args.iter().any(|arg| arg.name == *name)) {
            let named = |given: Value| {
                let named = given::named(args, self::args(&given.to_string()), CALL.0)?;
                Ok::<_, Refusal>(named.into_iter().map(|(name, value)| (name, value.read().unwrap())).collect::<BTreeMap<_, Value>>())
            };
            let right = BTreeMap::from([(*name, json!("a"))]);
            assert_eq!(named(json!({ *alias: "a" })).unwrap(), right);
            assert_eq!(named(json!({ *alias: "a", *name: "a" })).unwrap(), right);
            let said = named(json!({ *alias: "a", *name: "b" })).unwrap_err().message().to_string();
            assert!(said.contains(&format!("`{alias}`")) && said.contains(&format!("Give only `{name}`")), "{said}");
            used += 1;
        }
        assert!(used > 0, "`{alias}` stands for nothing");
    }
    assert_eq!(sent(called(CommandName::TabClose, json!({ "tabId": "tab_7" }))), sent(typed("tab close tab_7")));
    assert_eq!(sent(typed("browser click --tab_id tab_7 ref=e12")), sent(typed("browser click tab_7 ref=e12")));
}

#[test]
fn a_mistake_is_named() {
    for (line, said) in [
        ("browser click", "`<tab>` is missing: a browser tab's id, like `tab_7`."),
        ("browser click tab_7 a b", "“b” is too much here. Put a text with spaces between quotes."),
        ("browser click tab_7 a --softly", "There is no argument `softly` here. There are: `<tab>`, `<selector>`, `--x`, `--y`, `--button`, `--double`, `--modifiers`."),
        ("browser click tab_7 a --buton left", "There is no argument `buton` here. Do you mean `--button`? There are: "),
        ("wait --timeout 5", "There is no argument `timeout` here. Do you mean `--timeout-ms`? There are: "),
        ("browser click tab_7 a --button", "A value is missing after --button: `left`, `middle` or `right`."),
        ("browser click tab_7 a --button left --button right", "`button` is there twice."),
        ("browser click tab_7 a --x here", "`--x` is a number, and not \"here\"."),
        ("browser click tab_7 a --double=maybe", "`--double` is true or false."),
        ("memory search --since yesterday", "`--since` is a day or a time, like `2026-12-24` or `2026-12-24T09:30:00Z`, and not \"yesterday\"."),
        ("app call tab_9 game.pause '{on'", "`<params>` isn't JSON:"),
        ("app list 'tab_9", "A ' is missing at the end of a text."),
        ("browser read tab_7 | head", "This isn't a shell: it takes one command, without |."),
        ("browser read \"$TAB\"", "This isn't a shell, so $ and ` do nothing in it."),
        ("browser read tab_7 \\", "A \\ at the end of a line joins it to the next one in a shell, and this is none. Write the command in one line."),
        ("browser read \\\n tab_7", "A \\ at the end of a line"),
        ("skill write update deploy --body --locked", "A value is missing after --body: its text, in Markdown. One that begins with -- is given like this: `--body=--locked`."),
        ("agent start pi --prompt --key=review", "A value is missing after --prompt: "),
        ("agent watch tab_12 --for finisyhed", "`--for` is one of finished, needs_user, exited, and not \"finisyhed\"."),
        ("agent watch tab_12 --for finished,needs-user", "`--for` is one of finished, needs_user, exited, and not \"needs-user\"."),
        ("agent start pi --place window", "`--place` is one of child, tab, session, and not \"window\"."),
        ("pane split sideways --shell", "`<direction>` is one of left, right, up, down, and not \"sideways\"."),
        // (not `fallback`, which the type has and agents can't set)
        ("agent configure claude --unset thinking --default", "`--unset` is one of model, flags, account, and not \"thinking\"."),
        (
            "library tool-activate --choices '[{\"tool\": \"skill:deploy\", \"set\": \"onn\", \"place\": {\"default\": true}}]'",
            "`--choices` has `onn` in it, where one of these goes: inherit, on, off.",
        ),
    ] {
        let is = why(typed(line));
        assert!(is.starts_with(said), "{line}\n  {is}\n  {said}");
    }
    let mistyped = why(called(CommandName::AgentWatch, json!({ "agent": "tab_12", "for": ["finisyhed"] })));
    assert_eq!(mistyped, "`for` is one of finished, needs_user, exited, and not \"finisyhed\".");
    // A path is looked at as it was typed: made a whole one, an empty one is the folder it is from.
    for line in ["file trash ''", "file trash old.md ' '", "agent start pi --folder ''", "file show '' --session ses_3", "agent send agt_5 a --images ''", "plugin propose word-count ''"] {
        assert!(why(typed(line)).ends_with("is a path, and an empty one names nothing."), "{line}");
    }
    assert!(why(called(CommandName::FileTrash, json!({ "paths": ["old.md", ""] }))).starts_with("`paths` is a path, "));
    // Nobody puts away the folder they are in, or one above it, but by its name.
    for path in [".", "./", "..", "../..", "web/..", "a/../..", "/", "~", "~/", "~/a/.."] {
        let said = why(typed(&format!("file trash old.md {path}")));
        assert_eq!(said, format!("`{path}` is the folder you are in, or one above it. If you mean that one, name it from outside: by its whole path."));
    }
    for path in ["../web", "/work/web", "~/a", "./a", "a/../b", "..a", "~a"] {
        assert!(typed(&format!("file trash {path}")).is_ok(), "{path}");
    }
    assert_eq!(sent(typed("agent start pi --folder ."))["folder"], "/work/web/.");
    // Whether it answers the flag or is a text of its own, nobody can know.
    for (line, flag) in
        [("browser type tab_7 --submit false", "submit"), ("agent send agt_2 --wake false", "wake"), ("agent send agt_2 a --wake True", "wake"), ("browser wait tab_7 --loaded false", "loaded")]
    {
        let word = line.rsplit(' ').next().unwrap();
        let said = why(typed(line));
        assert!(said.starts_with(&format!("`--{flag} {word}` can mean two things. Write `--{flag}={word}`.")) && said.ends_with(&format!("`--{flag} -- {word}`.")), "{line}: {said}");
    }
    // One place in the command, and two things for it.
    let both = why(typed("browser click tab_7 ref=e1 --x 5 --y 6"));
    assert!(both.contains("doesn't go with `<selector>`"), "{both}");
    // What only says of which kind it is doesn't go with what has that kind, whatever it says.
    for line in ["agent configure claude --model A --unset model --default", "memory move note_k3x9#9f3c01aa --owner project --project prj_2"] {
        let both = why(typed(line));
        assert!(both.contains("doesn't go with `"), "{line}: {both}");
    }
    // Nor does a list go with what goes into its items.
    assert_eq!(why(typed("library tool-activate skill:review on --default --choices '[]'")), "`--choices` doesn't go with `<tool>`. Give one of them.");
    assert!(why(typed("library tool-activate skill:review --default")).contains("`set`"));
    assert!(why(typed("skill scope deploy")).starts_with("Say one of these: "));
    // Nothing that was said is lost for want of an item to be in.
    let nowhere = why(called(CommandName::LibraryToolActivate, json!({ "tool": [], "set": "on", "default": true })));
    assert!(nowhere.starts_with("`tool` is an empty list. Say at least one: "), "{nowhere}");
    // (what can be left out can be empty, too, as many models write it)
    assert_eq!(sent(called(CommandName::AskUser, json!({ "question": "Which port?", "options": [] })))["question"], "Which port?");
    // Of a choice, one has to be there. It names them all.
    let none = why(typed("browser wait tab_7"));
    assert!(none.starts_with("Say one of these: ") && none.contains("`--selector`"), "{none}");
    assert_eq!(called(CommandName::PolicySet, json!({})).unwrap_err().code(), ErrorCode::UserOnly);
}

#[test]
fn what_a_value_can_look_like() {
    assert_eq!(sent(typed("agent reply mail_3 3000"))["text"], "3000");
    assert_eq!(sent(given::command(CommandName::AgentReply, args(r#"{"mail": "mail_3", "text": 18446744073709551617}"#), &CALL))["text"], "18446744073709551617");
    // `-` is what stands on the input, without the line's end that every program puts there.
    assert_eq!(sent(typed("agent reply mail_3 -"))["text"], "two\nlines");
    assert_eq!(sent(typed("agent reply mail_3 -- --no"))["text"], "--no");
    // A yes or no belongs to its flag, and as a text it stands by itself.
    let sends = |line: &str| (sent(typed(line))["text"].clone(), sent(typed(line))["submit"].clone());
    assert_eq!(sends("browser type tab_7 --submit -- false"), (json!("false"), json!(true)));
    assert_eq!(sends("browser type tab_7 false --submit=false"), (json!("false"), json!(false)));
    assert_eq!(sends("browser type tab_7 false --submit"), (json!("false"), json!(true)));
    // All that is left is one text.
    assert_eq!(sent(typed("memory search login timeout --limit 5")), sent(typed("memory search 'login timeout' --limit=5")));
    // A path is a whole one when it leaves the agent.
    assert_eq!(sent(typed("file show docs/plan.md"))["path"], "/work/web/docs/plan.md");
    assert_eq!(sent(typed("file show ~/plan.md"))["path"], "~/plan.md");
    // With a session named, a path belongs to that session's folder, which the core knows.
    assert_eq!(sent(typed("file show docs/plan.md --session ses_3"))["path"], "docs/plan.md");
    assert_eq!(sent(typed("shell open ses_3 --folder web"))["folder"], "web");
    assert_eq!(sent(typed("app open --argv ./run --folder web --session ses_3"))["app"]["folder"], "web");
    assert_eq!(sent(typed("app open --argv ./run --folder web"))["app"]["folder"], "/work/web/web");
    // The text of an answer to choose from is a text, whatever it looks like.
    assert_eq!(sent(typed("ask-user 'How many?' --options 5 --options '{\"label\": \"6\"}'"))["options"], json!([{ "label": "5" }, { "label": "6" }]));
    // Pages scroll by fractions, too.
    assert_eq!(sent(typed("browser scroll tab_7 --dy 12.5"))["dy"], 12.5);
    assert_eq!(sent(called(CommandName::BrowserScroll, json!({ "tab": "tab_7", "dx": -0.25 })))["dx"], -0.25);
    // Several choices in several places, in one go. One of them is as simple as before.
    let choices = r#"[{"tool":"skill:review","set":"on","place":{"default":true}},{"tool":"skill:review","set":"off","place":{"project":"prj_3"}}]"#;
    assert_eq!(sent(typed(&format!("library tool-activate --choices '{choices}'")))["choices"], serde_json::from_str::<Value>(choices).unwrap());
    let one = json!([{ "tool": "skill:review", "set": "on", "place": { "default": true } }]);
    assert_eq!(sent(typed("library tool-activate skill:review on --default"))["choices"], one);
    // One of a skill's two settings by itself, and the other stays as it is.
    assert_eq!(sent(typed("skill scope deploy --atlas-may-change=false")), json!({ "type": "skill.scope", "skill": "deploy", "atlas_may_change": false }));
    assert_eq!(sent(typed("browser tabs --all"))["which"], json!({ "all": true }));
    assert_eq!(sent(typed("browser tabs")), json!({ "type": "browser.tabs" }));
    // What isn't said is left to the core, and how many a list has is said as it was promised.
    assert_eq!(sent(typed("agent watch tab_7")), json!({ "type": "agent.watch", "agent": "tab_7" }));
    assert_eq!(sent(typed("job runs nightly"))["limit"], 10);
    // An agent that has ended, or a conversation.
    let resumed = sent(typed("agent resume agt_5 'Now repair it.' --model gpt-6"));
    assert_eq!(resumed, json!({ "type": "agent.resume", "what": { "kind": "agent", "agent": "agt_5" }, "prompt": "Now repair it.", "model": "gpt-6" }));
    let old = sent(typed("agent resume --conversation conv_0199ab --session ses_3"));
    assert_eq!(old["what"], json!({ "kind": "conversation", "conversation": "conv_0199ab", "session": "ses_3" }));
    // A text that begins like a flag.
    assert_eq!(sent(typed("skill write update deploy --version 3 --body=--locked"))["body"], "--locked");
    // Each of several is an item of the list, whether it can be there more than once or not.
    assert_eq!(sent(typed("wait --task task_3,task_4 --time-ms 60000"))["any"], json!([{ "kind": "task", "task": "task_3" }, { "kind": "task", "task": "task_4" }, { "kind": "time", "ms": 60_000 }]));
    // A mark that isn't made is none.
    assert_eq!(sent(typed("memory search --notes=false")), sent(typed("memory search")));

    let since = |text: &str| sent(typed(&format!("memory search --since {text}")))["since"].as_i64().unwrap();
    // (as `date -u -d TEXT +%s` has them)
    for (text, seconds) in [
        ("1970-01-01", 0),
        ("2024-02-29", 1_709_164_800),
        ("2026-12-24", 1_798_070_400),
        ("2026-12-24T09:30", 1_798_104_600),
        ("2026-12-24T09:30:00Z", 1_798_104_600),
        ("2026-12-24T09:30:00+01:00", 1_798_101_000),
        ("2026-12-24T09:30:00-05:30", 1_798_124_400),
    ] {
        assert_eq!(since(text), seconds * 1000, "{text}");
    }
    assert_eq!(since("2026-12-24T09:30:00.25Z"), 1_798_104_600_250);
    for text in ["2026-13-01", "2026-02-29", "2100-02-29", "2026-12-24T24:00", "26-12-24", "2026-12-24T09:30:00+25:00", "2026-12-24T"] {
        assert!(why(typed(&format!("memory search --since {text}"))).starts_with("`--since` is a day or a time"), "{text}");
    }
}

/// What no schema promises, and is taken all the same, for a harness that doesn't check: a call, and the one it stands for.
/// (`tool_calls.mjs` holds that there is no other kind.)
#[test]
fn each_kindness_to_a_harness_that_doesnt_check() {
    use CommandName::*;
    let page = |rect: Value| json!({ "tab": "tab_7", "rect": rect });
    let ask = |option: Value| json!({ "question": "Which?", "options": [option] });
    let send = |text: Value, wake: Value| json!({ "agent": "agt_5", "text": text, "wake": wake });
    for (kind, command, is, stands_for) in [
        ("null for what is left out", AgentStatus, json!({ "agent": "agt_5", "tail": null }), json!({ "agent": "agt_5" })),
        ("the same in an object", AskUser, ask(json!({ "label": "One", "about": null })), ask(json!({ "label": "One" }))),
        ("a number as a text", AgentStatus, json!({ "agent": "agt_5", "tail": " 3 " }), json!({ "agent": "agt_5", "tail": 3 })),
        ("a yes or no as a text", AgentSend, send(json!("Go on."), json!("false")), send(json!("Go on."), json!(false))),
        ("a number for a text", AgentSend, send(json!(3000), json!(true)), send(json!("3000"), json!(true))),
        ("a yes for a text", AgentSend, send(json!(true), json!(true)), send(json!("true"), json!(true))),
        ("one that isn't in a list", Wait, json!({ "task": "task_3" }), json!({ "task": ["task_3"] })),
        ("several in one text", Wait, json!({ "task": "task_3, task_4" }), json!({ "task": ["task_3", "task_4"] })),
        ("a list for one text", MemorySearch, json!({ "words": ["login", "timeout"] }), json!({ "words": "login timeout" })),
        ("a break and what nobody sees in a line", AgentStart, json!({ "harness": "pi", "title": " one\n two\u{200b}" }), json!({ "harness": "pi", "title": "one two" })),
        ("the same in an option", AskUser, ask(json!({ "label": "One\r\n", "about": "a\tb" })), ask(json!({ "label": "One", "about": "a b" }))),
        ("the same in a text for one", AskUser, ask(json!("One\ntwo")), ask(json!({ "label": "One two" }))),
        ("a long object as a text", AskUser, ask(json!(json!({ "label": "x".repeat(500), "about": "There" }).to_string())), ask(json!({ "label": "x".repeat(500), "about": "There" }))),
        ("numbers in a list", BrowserScreenshot, page(json!([0, 0, 8, 6])), page(json!("0,0,8,6"))),
        ("numbers by their names", BrowserScreenshot, page(json!({ "x": 0, "y": 0, "w": 8, "h": 6 })), page(json!("0,0,8,6"))),
        // These two a schema does let through: it can't tell a whole number from one, nor a text from another.
        ("a whole number with a point", AgentStatus, json!({ "agent": "agt_5", "tail": 3.0 }), json!({ "agent": "agt_5", "tail": 3 })),
        ("an object as a text", AskUser, ask(json!("{\"label\": \"One\"}")), ask(json!({ "label": "One" }))),
    ] {
        assert_eq!(sent(called(command, is.clone())), sent(called(command, stands_for)), "{kind}: {is}");
    }
    // What only looks like JSON is a text, and so is an object that nobody can have meant.
    let almost =
        [r#"{"label": "A", "example": 1}"#, r#"{"label": "A", "example": "B"}"#, r#"{"label": "A", "about": 5}"#, r#"{"label": "A", "about": ["B"]}"#, r#"{"about": "B"}"#, r#"{"label": null}"#];
    for text in ["{rust}", "{", "{}", "{\"rust\": 1}", "{\"label\": 1}", "[draft]"].into_iter().chain(almost) {
        assert_eq!(sent(called(AskUser, ask(json!(text))))["options"], json!([{ "label": text }]));
        assert_eq!(sent(typed(&format!("ask-user Which? --options '{text}'")))["options"], json!([{ "label": text }]));
    }
}

/// A line has a largest length, and nothing of it is cut. A long text has none here, and keeps its breaks.
#[test]
fn a_line_is_a_line() {
    let start = |name: &str, text: &str| called(CommandName::AgentStart, json!({ "harness": "pi", name: text }));
    let ask = |option: Value| called(CommandName::AskUser, json!({ "question": "Q?\nWhy?", "options": [option] }));
    let (fits, long) = ("ä".repeat(LINE_CHARS_MAX), "ä".repeat(LINE_CHARS_MAX + 1));
    assert_eq!(sent(start("title", &fits))["title"], fits.as_str());
    assert_eq!(why(start("title", &long)), "`title` is longer than a line may be (512 characters).");
    assert_eq!(sent(start("prompt", &format!("{long}\n{long}")))["prompt"], format!("{long}\n{long}"));
    // (one that has only too many breaks fits, once it is a line)
    assert_eq!(sent(start("title", &format!("{fits}\n\n")))["title"], fits.as_str());
    assert_eq!(sent(ask(json!({ "label": fits, "about": fits })))["options"], json!([{ "label": fits, "about": fits }]));
    assert_eq!(sent(ask(json!("A")))["question"], "Q?\nWhy?");
    for option in [json!(long), json!({ "label": long }), json!({ "label": "A", "about": long })] {
        assert_eq!(why(ask(option)), "`options` is longer than a line may be (512 characters).");
    }
    // Two spaces in what is a line already are meant.
    assert_eq!(sent(typed("browser wait tab_7 --text 'a  b'"))["until"]["text"], "a  b");
}

/// What goes only with something else is refused without it, by both names. Its own text says the same.
#[test]
fn what_goes_only_with_something_else_says_so() {
    let whole = "9f3c01aa9f3c01aa";
    for (line, name, with) in [
        ("agent start pi --reason a", "--reason", "`--place` `tab`"),
        ("agent start pi --reason a --place child", "--reason", "`--place` `tab`"),
        ("agent start pi --reason a --place session", "--reason", "`--place` `tab`"),
        ("agent start pi --session ses_3", "--session", "`--place` `tab`"),
        ("agent start pi --project prj_2", "--project", "`--place` `session`"),
        ("agent start pi --project prj_2 --place tab", "--project", "`--place` `session`"),
        ("agent restart --harness claude", "--harness", "`--changed` or `--all`"),
        ("agent reload agt_5 --harness claude --all=false", "--harness", "`--changed` or `--all`"),
        ("agent resume agt_5 --session ses_3", "--session", "`--conversation`"),
        ("agent resume agt_5 --account work", "--account", "`--conversation`"),
        ("app open sandbox --folder web", "--folder", "`--argv`"),
        (&format!("project add --dock dock_a --machine {whole}"), "--machine", "`<folder>`"),
    ] {
        assert_eq!(why(typed(line)), format!("`{name}` goes only with {with}. Say that, too, or leave `{name}` out."), "{line}");
        let typed = given::split(line).unwrap();
        let args = given::find(&typed).unwrap().0.args();
        let arg = args.iter().find(|arg| *arg.name == name[2..]).unwrap();
        assert!(arg.needed(args, Reader::Line).contains(&format!(" with {with}, else refused.")), "{line}: {}", arg.needed(args, Reader::Line));
    }
    assert!(why(typed("agent restart --changed files")).starts_with("`--harness` is missing: ") && why(typed("agent restart --all")).ends_with(" It is needed with `--changed` or `--all`."));
    // A tool's reader sees both as they give them.
    let start = |json: Value| called(CommandName::AgentStart, json);
    assert_eq!(why(start(json!({ "harness": "pi", "reason": "hello" }))), "`reason` goes only with `place` `tab`. Say that, too, or leave `reason` out.");
    assert_eq!(sent(start(json!({ "harness": "pi", "place": "tab", "reason": "a", "session": "ses_3" })))["place"], json!({ "kind": "tab", "reason": "a", "session": "ses_3" }));
    assert_eq!(sent(typed("agent start pi --place session --project prj_2"))["place"], json!({ "kind": "session", "project": "prj_2" }));
    assert_eq!(sent(typed("agent restart --harness claude --all"))["which"], json!({ "kind": "all", "harness": "claude" }));
    assert_eq!(sent(typed("app open --argv ./run --folder web"))["app"], json!({ "kind": "one_off", "argv": ["./run"], "folder": "/work/web/web" }));
    assert_eq!(sent(typed(&format!("project add a --machine {whole}")))["what"], json!({ "kind": "folder", "folder": "/work/web/a", "machine": whole }));
}

/// What the CLI does by itself, and a harness's own tool, have no type of the core's. Their arguments are held all the same.
#[test]
fn what_isnt_a_command_is_checked_too() {
    let own = |own: Own, line: &str| given::values(own.entry().args, given::words(own.entry().args, &given::split(line).unwrap(), &LINE)?, &LINE).map(Value::from);
    assert_eq!(
        own(Own::Do, "steps.js --cap read_state,network --max-steps 3 -- a b").unwrap(),
        json!({ "file": "/work/web/steps.js", "cap": ["read_state", "network"], "max_steps": 3, "script_args": ["a", "b"] })
    );
    let watch = |json: Value| given::values(Tool::Local(Local::BgShell).args(), args(&json.to_string()), &CALL).map(Value::from);
    assert_eq!(watch(json!({ "cmd": "make", "timeout_ms": 5, "watch": null })).unwrap(), json!({ "command": "make", "timeout_ms": 5 }));
    for (is, said) in [
        (own(Own::Diagnostics, "--log old"), "`--log` is one of core, window, holder"),
        (own(Own::Do, ""), "`<file>` is missing"),
        (own(Own::Do, "steps.js --cap focus --cap=display"), "`cap` is there twice. Give it once, with commas between several: `--cap ONE,TWO`."),
        (own(Own::Do, "steps.js --max-steps 1.5"), "`--max-steps` can't be 1.5: "),
        (own(Own::Do, "steps.js --max-steps=-1"), "`--max-steps` can't be -1: "),
        (watch(json!({ "after_ms": 9_007_199_254_740_992_u64 })), "`after_ms` is a whole number from 60000 to 3600000, and not 9007199254740992."),
        (watch(json!({ "prompt": "Look." })), "Say one of these: `command`, `id` or `after_ms`."),
        (given::values(Tool::Local(Local::Workflow).args(), args(r#"{ "steps": "all" }"#), &CALL).map(Value::from), "`steps` is a list: "),
    ] {
        let is = is.unwrap_err();
        assert!(is.message().starts_with(said), "{}\n{said}", is.message());
    }
}

/// An app, a plugin, a script: whose JSON it is reads the very bytes that the agent wrote.
#[test]
fn json_that_is_somebody_elses_arrives_as_it_was_written() {
    let json = r#"{"z":1,"a":18446744073709551617, "far":1e400,"b":[1.0,1e2,"\u00e9"]}"#;
    let written = |command: Result<Command, Refusal>| serde_json::to_string(&command.unwrap()).unwrap();
    let typed_and_called = |command: CommandName, before: &str, name: &str, rest: &str, json: &str| {
        let line = typed(&format!("{} {before} '{json}'", command.words()));
        let call = given::command(command, args(&format!("{{{rest}, \"{name}\": {json}}}")), &CALL);
        [written(line), written(call)]
    };
    let app = r#""tab": "tab_9", "method": "game.pause""#;
    for sent in typed_and_called(CommandName::AppCall, "tab_9 game.pause", "params", app, json) {
        assert!(sent.contains(&format!("\"params\":{json}")), "{sent}");
    }
    let json = &json.replacen('{', r#"{"event":"\u006bey","#, 1);
    for sent in typed_and_called(CommandName::AppInput, "tab_9", "events", r#""tab": "tab_9""#, &format!("[{json}]")) {
        assert!(sent.contains(&format!("\"events\":[{json}]")), "{sent}");
    }
    let action = format!(r#""plugin": "word-count", "action": "count", "package": "{}""#, "9f3c01aa".repeat(8));
    for sent in typed_and_called(CommandName::PluginAction, &format!("word-count count {} --params", "9f3c01aa".repeat(8)), "params", &action, json) {
        assert!(sent.contains(&format!("\"args\":{json}")), "{sent}");
    }
    // A text in a tool call is that text, and not what stands in it.
    let text = r#"{"plugin": "word-count", "action": "count", "package": "9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa9f3c01aa", "params": "[draft] 5"}"#;
    assert_eq!(sent(given::command(CommandName::PluginAction, args(text), &CALL))["args"], "[draft] 5");
}

/// An agent whose shell is off starts nothing with these two, whatever it asks for (§3.14 C).
#[test]
fn the_two_tools_start_no_program() {
    let (mut refused, mut read, mut run) = (0, 0, 0);
    for named in Named::all() {
        let line = |tool| by_tool(tool, &names::line(named, named.entry().example), Some("a text"), &CALL);
        let Named::Command(command) = named else {
            assert_eq!([line(Tool::Read), line(Tool::Run)].map(|sent| sent.unwrap_err().code()), [ErrorCode::UserOnly; 2], "{named:?}");
            continue;
        };
        let (by_read, by_run) = (line(Tool::Read), line(Tool::Run));
        // What only may start one, as a split pane may, is the core's to refuse: it depends on what is asked.
        if Tool::Command(command).starts_programs() && !["pane.split", "job.set_enabled"].contains(&command.as_str()) {
            assert_eq!((by_read.unwrap_err().code(), by_run.unwrap_err().code()), (ErrorCode::UserOnly, ErrorCode::UserOnly), "{command}");
            refused += 1;
        } else if command.entry().unwrap().does == Does::Reads {
            assert_eq!(by_read.unwrap(), by_run.unwrap(), "{command}");
            read += 1;
        } else {
            let no = by_read.unwrap_err();
            assert!(no.code() == ErrorCode::BadArguments && no.message().ends_with("changes something, and this tool only reads."), "{command}: {}", no.message());
            // Whoever may use it, and has the tool for it, is told of that. Nobody else is.
            let told = |given, may| {
                let why = by_tool(Tool::Read, &names::line(named, named.entry().example), Some("a text"), &Here(Reader::Agent(Agent { given, may, ..AGENT }))).unwrap_err();
                why.message().strip_prefix(no.message()).unwrap().to_string()
            };
            const EACH: [CommandName; 1] = [CommandName::TabClose];
            if command == EACH[0] {
                assert_eq!(told(AGENT.given, &EACH), " Use `deckhand_run` with `deckhand tab close`.");
                assert_eq!(told(&[Tool::Read], &EACH), "");
            } else {
                assert_eq!(told(AGENT.given, &EACH), "", "{command}");
            }
            assert_eq!(by_run.unwrap().name(), command);
            run += 1;
        }
    }
    println!("{refused} refused, {read} read, {run} run");
    assert!(refused >= 10 && read >= 30 && run >= 50);
    assert_eq!(by_tool(Tool::Run, "sudo reboot", None, &CALL).unwrap_err().code(), ErrorCode::UnknownCommand);
    assert!(Own::ALL.contains(&Own::Do));

    // A long text comes beside the line.
    let reply = |input| by_tool(Tool::Run, "deckhand agent reply mail_3 -", input, &CALL);
    assert_eq!(sent(reply(Some("it's $5 | ok")))["text"], "it's $5 | ok");
    assert_eq!(why(reply(None)), "A `-` stands for `input`, and there is none.");
    // And as a harness calls the tool, by another name of its argument, too.
    let call = |json: Value| tools::call(Tool::Run, args(&json.to_string()), &CALL).map(|called| called.command.unwrap());
    assert_eq!(call(json!({ "cmd": "deckhand agent reply mail_3 -", "input": "it's $5 | ok" })), reply(Some("it's $5 | ok")));
    assert!(why(call(json!({ "input": "a" }))).starts_with("`command` is missing: "));
    assert_eq!(tools::call(Tool::Local(Local::Workflow), args("{}"), &CALL).unwrap_err().code(), ErrorCode::UnknownCommand);
}

/// A line goes on there as in a shell, and an answer to a call can be read further by a line.
#[test]
fn the_tools_take_what_the_command_line_takes_with_any_command() {
    let line = |tool, line| tools::line(tool, line, None, &CALL);
    let next = given::Next::Rest("result:2%0f".into());
    let called = tools::call(Tool::Command(CommandName::AgentStatus), args(r#"{"agent": "agt_5", "tail": 3}"#), &CALL).unwrap();
    let again = called.line.again(called.name, &next, 4096).to_string();
    assert_eq!(again, "deckhand agent status agt_5 --tail 3 --rest result:2%0f");
    let read = line(Tool::Read, &again).unwrap();
    assert_eq!((read.command, read.line.rest.as_deref()), (called.command, Some("result:2%0f")));
    assert_eq!(AGENT.runs(called.name, &again).unwrap(), format!("`deckhand_read` with {again}"));
    let typed = Agent { profile: Profile { shell: true, ..AGENT.profile }, given: &[], may: &[] };
    assert_eq!(typed.runs(called.name, &again).as_ref(), Some(&again));
    assert_eq!(Agent { given: &[], ..AGENT }.runs(called.name, "x"), None);

    let help = line(Tool::Read, "deckhand browser read --help").unwrap();
    assert_eq!((help.name, help.command), (CommandName::BrowserRead, None));
    assert!(line(Tool::Read, "deckhand browser tabs --json").unwrap().line.json);
    let twice = line(Tool::Run, "deckhand tab close tab_7 --rest x").unwrap_err();
    assert!(twice.code() == ErrorCode::BadArguments && twice.message().contains("would do it all again"), "{twice:?}");
    // What was read of it is confirmed, so nobody begins behind something that they haven't seen.
    let unseen = line(Tool::Read, "deckhand wait --rest running").unwrap_err();
    assert!(unseen.code() == ErrorCode::BadArguments && unseen.message().contains("gives all of its answer at once"), "{unseen:?}");
    // It means the same before the command as behind it, and in front of something that is none it isn't taken for that.
    assert_eq!(line(Tool::Run, "deckhand --json tab close tab_7").unwrap(), line(Tool::Run, "tab close tab_7 --json").unwrap());
    assert!(line(Tool::Run, "--json tab clsoe tab_7").unwrap_err().message().contains("“tab clsoe”"));
}

/// What it says it takes is what it does take, as far as a type can say it.
#[test]
fn every_argument_that_takes_words_takes_only_those() {
    for named in Named::all() {
        for arg in named.args() {
            if let Takes::Word(words) = arg.takes {
                assert!(matches!(named, Named::Own(_)), "{}: a command of the core has a type for that", named.words());
                assert!(words.len() > 1, "{}", arg.name);
            }
        }
    }
}

/// `help` shows an example as the core takes it. A real validator holds the same ones to the schema, from the file.
#[test]
fn the_example_of_a_command_is_the_one_that_the_validator_sees() {
    let file = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../schema/smt/tool_calls.json");
    let shown: Value = serde_json::from_str(&std::fs::read_to_string(file).unwrap()).unwrap();
    let mut seen = 0;
    for name in CommandName::ALL {
        let mut sent = given::example(*name).map(|command| serde_json::to_value(command).unwrap());
        sent.iter_mut().for_each(|sent| assert_eq!(sent.as_object_mut().unwrap().remove("type"), Some(name.as_str().into())));
        assert_eq!(sent.as_ref(), shown["examples"].get(name.as_str()), "{name}");
        seen += usize::from(sent.is_some());
    }
    assert!(seen > 200);
}

/// A wrong word says what was perhaps meant, and never repeats a text that stands behind it.
#[test]
fn a_wrong_word_names_the_nearest_command() {
    for (typed, said) in [
        ("browser clik tab_7 ref=e12", "There is no command “browser clik”. Do you mean `deckhand browser click`?"),
        ("deckhand brwser type tab_7 hunter2", "There is no command “brwser type”. Do you mean `deckhand browser type`?"),
        // (what v1 called it)
        ("read tab_7", "There is no command “read tab_7”. Do you mean `deckhand browser read`?"),
        ("agent mail_cancel", "There is no command “agent mail_cancel”. Do you mean `deckhand agent mail-cancel`?"),
        ("STATE", "There is no command “STATE”. Do you mean `deckhand state`?"),
        ("frobnicate --now", "There is no command “frobnicate”."),
        ("--now", "There is no command “”."),
    ] {
        let refusal = given::no_command(&given::split(typed).unwrap(), |_| true);
        assert_eq!((refusal.code(), refusal.message()), (ErrorCode::UnknownCommand, said));
    }
}

// ---- the command line: what it takes with every command, and the line for what comes next

fn understood(line: &str) -> Result<(CommandName, given::Understood), Refusal> {
    let typed = given::split(line)?;
    let Some((Named::Command(command), rest)) = given::find(&typed) else { panic!("no command: {line}") };
    Ok((command, given::line(command.entry().unwrap().args, rest, &LINE)?))
}

/// They stand where an argument can begin, and never in place of a value.
#[test]
fn a_line_takes_a_few_arguments_with_any_command() {
    let line = |text: &str| understood(text).map(|(_, line)| line);
    let own = |text: &str| line(text).map(|it| (it.json, it.help, it.rest, it.wait_ms));
    assert_eq!(own("tab close --json tab_7 --wait-ms 500 --rest=tabs:tab_7").unwrap(), (true, false, Some("tabs:tab_7".into()), Some(500)));
    assert_eq!(own("tab close tab_7").unwrap(), (false, false, None, None));
    assert_eq!(own("tab close tab_7 --json=true --help=false").unwrap(), (true, false, None, None));
    assert_eq!((own("tab close -h").unwrap().1, own("tab close --x 1 --help").is_err(), own("tab close --help").unwrap().1), (true, true, true));
    // What is a value stays one.
    let a_text = line("browser type tab_7 -- --json").unwrap();
    assert!(!a_text.json && a_text.given["text"].text() == "\"--json\"");
    assert!(line("browser type tab_7 a --selector=--json").unwrap().given["selector"].text() == "\"--json\"");
    for (text, said) in [
        ("tab close --tab --json tab_7", "A value is missing after --tab: "),
        ("tab close tab_7 --rest", "A value is missing after --rest: "),
        ("tab close tab_7 --rest --json", "A value is missing after --rest: "),
        ("tab close tab_7 --wait-ms 0", "`--wait-ms` is a number of milliseconds, from 1 on."),
        ("tab close tab_7 --wait-ms soon", "`--wait-ms` is a number, and not \"soon\"."),
        ("tab close tab_7 --wait-ms=-1", "`--wait-ms` can't be -1: "),
        ("tab close tab_7 --help=yes", "`--help` is true or false."),
        ("tab close tab_7 --json=", "`--json` is true or false."),
        ("tab close tab_7 --args '{}'", "`--args` has all of the arguments in it, so nothing else goes with it."),
        ("tab close --args tab_7", "`--args` isn't an object with the command's arguments: "),
        ("tab close --args '{\"tab\":'", "`--args` isn't JSON: "),
        // (from the input, which is no JSON here)
        ("tab close --args -", "`--args` isn't an object with the command's arguments: "),
    ] {
        let is = line(text).unwrap_err();
        assert!(is.code() == ErrorCode::BadArguments && is.message().starts_with(said), "{text}: {}", is.message());
    }
    // They are read as a tool's: with the same names, kinds and mistakes.
    let by_args = |json: &str| understood(&format!("app call --args '{json}'")).and_then(|(command, line)| given::command(command, line.given, &LINE));
    let same = r#"app call tab_9 game.pause '{"far":1e400}' --timeout-ms 5"#;
    assert_eq!(by_args(r#"{"tab": "tab_9", "method": "game.pause", "params": {"far":1e400}, "timeout_ms": 5}"#), typed(same));
    assert_eq!(why(by_args(r#"{"tab": "tab_9", "how": 1}"#)), why(typed("app call tab_9 --how 1")));
}

/// Read again, the line for what comes next is the same command with that one argument more, whatever its values are.
#[test]
fn the_next_line_is_what_was_understood() {
    let again = |line: &str, next: &given::Next| {
        let (command, line) = understood(line).unwrap();
        line.again(command, next, 4096).to_string()
    };
    let odd = ["--next", "-", "it's a \"test\" of $HOME & `more`", "two\nlines", "", " ", "#a", "~", "a=b", "-1", "ä\\n"];
    let (mut read, mut went_on) = (0, 0);
    for (command, entry) in deckhand_protocol::catalogue::commands() {
        let line = format!("deckhand {} {}", command.words(), entry.example);
        let (_, first) = understood(&line).unwrap();
        // (it says so when it was read from the input, below)
        if first.from_input {
            continue;
        }
        let (_, second) = understood(&again(&line, &given::Next::Rest("tabs:tab_7,text:2+5%0f".into()))).unwrap();
        assert_eq!((&second.given, second.rest.as_deref()), (&first.given, Some("tabs:tab_7,text:2+5%0f")), "{line}");
        read += 1;
        if let Some(arg) = entry.args.iter().find(|arg| arg.name == "after") {
            for after in odd {
                let after = if arg.takes == Takes::Json { json!({ "at": after }) } else { after.into() };
                let next = again(&format!("{line} --after 1"), &given::Next::After(after.clone()));
                let mut given = understood(&next).unwrap().1.given;
                assert_eq!(given.remove("after").unwrap().read::<Value>().unwrap(), after, "{next}");
                assert_eq!(given, first.given, "{next}");
                went_on += 1;
            }
        }
    }
    assert!(read > 180 && went_on > 80, "{read} {went_on}");
    for text in odd {
        let quoted = text.replace('\'', r"'\''");
        for line in [format!("browser type tab_7 -- '{quoted}'"), format!("browser type tab_7 a '--selector={quoted}'")] {
            // (a `-` of its own is the input)
            if text == "-" && line.contains("-- ") {
                continue;
            }
            let next = again(&line, &given::Next::Rest("a".into()));
            assert_eq!(understood(&next).unwrap().1.given, understood(&line).unwrap().1.given, "{line}\n{next}");
        }
    }

    let rest = given::Next::Rest("problems:4%0f".into());
    // (a truth is said by its name alone, and JSON that says `true` isn't one)
    let line = "plugin action my-plugin go --package=a --params=true";
    assert_eq!(understood(&again(line, &rest)).unwrap().1.given, understood(line).unwrap().1.given);
    assert_eq!(again("skill lint -", &rest), "the same command with --rest problems:4%0f, and with the same input");
    assert_eq!(again("skill lint --text=-", &rest), "the same command with --rest problems:4%0f, and with the same input");
    assert_eq!(again(&format!("skill lint {}", "a".repeat(5000)), &rest), "the same command with --rest problems:4%0f");
    assert_eq!(again("skill lint a\u{202e}b", &rest), "the same command with --rest problems:4%0f");
    // Where the arguments stand in one object, so does the next one's place. The CLI's own doesn't.
    let line = r#"memory search --args '{"words": "it is", "after": "a"}' --json"#;
    let next = again(line, &given::Next::After("--b".into()));
    assert_eq!(next, r#"deckhand memory search --args '{"after":"--b","words":"it is"}' --json"#);
    assert_eq!(again(line, &rest), format!("{} --rest problems:4%0f", r#"deckhand memory search --args '{"after":"a","words":"it is"}' --json"#));
    // Nor is there such a line, but what to change in the object is said.
    let too_long = format!(r#"memory search --args '{{"words":"it is","model":"{}"}}'"#, "m".repeat(5000));
    for line in ["memory search --args '{\"words\":\"a\u{202e}b\"}'", &too_long] {
        assert_eq!(again(line, &given::Next::After("p2".into())), "the same command with \"after\": \"p2\" in its object");
        assert_eq!(again(line, &rest), "the same command with --rest problems:4%0f");
    }
    // Each stands there once, under its own name: what has a place and isn't there leaves none for the next one.
    for (line, next) in [
        ("skill lint --content x --text x", "skill lint x"),
        ("browser navigate --tabId tab_7 --tab_id=tab_7 --url example.com --wait-ms 5", "browser navigate tab_7 example.com --wait-ms 5"),
        ("browser scroll tab_7 --dy=-600 --json", "browser scroll tab_7 --dy=-600 --json"),
        ("memory search --limit 3 --notes it is", "memory search 'it is' --notes --limit 3"),
        ("memory search --notes -- --x", "memory search --words=--x --notes"),
        ("file trash a.md 'b c.md'", "file trash a.md 'b c.md'"),
        ("file trash -- a.md --b.md", "file trash --paths a.md --paths=--b.md"),
        (r#"app call tab_9 m '{"a": 1e400}' --timeout-ms 5"#, r#"app call tab_9 m '{"a": 1e400}' --timeout-ms 5"#),
    ] {
        assert_eq!(again(line, &rest), format!("deckhand {next} --rest problems:4%0f"), "{line}");
    }
}

/// A file's text is taken as it came. What is typed or sent as a message loses the end of its last line.
#[test]
fn the_input_is_taken_as_its_argument_wants_it() {
    let sent = |line: &str, input: &str| sent(by_tool(Tool::Run, line, Some(input), &CALL));
    for (input, message) in [("a\nb\n", "a\nb"), ("a\r\nb\r\n", "a\r\nb"), ("a\n\n", "a\n"), ("a", "a"), ("a\r", "a\r")] {
        assert_eq!(sent("agent reply mail_3 -", input)["text"], message);
        assert_eq!(sent("agent send agt_5 -", input)["text"], message);
        assert_eq!(sent("skill write add deploy --everywhere --description a --body -", input)["body"], input);
        assert_eq!(sent("library instructions-set --everyone -", input)["text"], input);
    }
    let lint = by_tool(Tool::Read, "skill lint -", Some("a\n"), &CALL);
    assert_eq!(self::sent(lint)["text"], "a\n");
}

/// A little longer than whoever does it takes, so that their answer comes first.
#[test]
fn each_command_is_waited_for_as_long_as_it_may_take() {
    const WEEK: u64 = 7 * 24 * 60 * 60;
    for (line, seconds) in [
        ("state", 30),
        ("browser tabs", 30),
        ("browser read tab_7", 60),
        ("browser screenshot tab_7", 40),
        ("app screenshot tab_9", 40),
        ("browser click tab_7 a", 40),
        ("app input tab_9 '[{\"event\":\"key\"}]'", 40),
        ("browser upload tab_7 a /b", 130),
        ("browser wait tab_7 --loaded", 15),
        ("browser wait tab_7 --loaded --timeout-ms 120000", 125),
        ("app call tab_9 game.pause", 15),
        ("app call tab_9 game.pause --timeout-ms 60000", 65),
        ("memory open note_k3x9#9f3c01aa", 60),
        ("memory sql 'SELECT 1'", 60),
        ("memory rebuild", 300),
        ("ask-user 'Which one?'", WEEK),
        ("ask-user 'Which one?' --timeout-ms 1000", 6),
        ("wait", WEEK),
        ("wait --timeout-ms 600000", 605),
    ] {
        assert_eq!(deckhand_protocol::catalogue::patience(&typed(line).unwrap()).as_secs(), seconds, "{line}");
    }
}

/// What v1's CLI refused before it sent anything (`parse_refusals`, `subcommand_refusals`, `peer_cli_usage_refusals`,
/// `mod_proposal_files`), and now each client's command is refused by its type: on a line, in a call, and as the core
/// reads it from whoever sends it. And beside it what is just inside.
#[test]
fn what_makes_no_sense_is_refused_by_name() {
    let refused = [
        ("browser open ' '", "url"),
        ("browser navigate tab_7 ''", "url"),
        ("browser read tab_7 --selector ' '", "selector"),
        ("browser read tab_7 --max-chars 0", "max-chars"),
        ("browser wait tab_7 --text ' '", "text"),
        ("browser wait tab_7 --selector ''", "selector"),
        ("browser wait tab_7 --url ''", "url"),
        ("browser wait tab_7 --loaded --timeout-ms 0", "timeout-ms"),
        ("browser console tab_7 --limit 0", "limit"),
        ("browser network tab_7 --limit 0", "limit"),
        ("browser click tab_7 --x=-1 --y 2", "x"),
        ("browser hover tab_7 --x 1 --y=-0.5", "y"),
        ("browser click tab_7 ' '", "selector"),
        ("browser type tab_7 ''", "text"),
        ("browser type tab_7 '' --clear=false", "text"),
        ("browser type tab_7 a --selector ''", "selector"),
        ("browser press tab_7 ' '", "keys"),
        ("browser press tab_7 Shift+", "keys"),
        ("browser press tab_7 Enter +a", "keys"),
        ("browser press tab_7 Shift++a", "keys"),
        ("browser scroll tab_7", "dy"),
        ("browser select tab_7 s --label ' '", "label"),
        ("browser upload tab_7 '' a.txt", "selector"),
        ("browser screenshot tab_7 --rect 0,0,0,5", "rect"),
        ("app screenshot tab_9 --rect 0,0,5,-1", "rect"),
        ("app call tab_9 m null", "params"),
        ("app call tab_9 m [1]", "params"),
        ("app call tab_9 m {} --timeout-ms 0", "timeout-ms"),
        ("app input tab_9 []", "events"),
        ("app input tab_9 [1]", "events"),
        ("app input tab_9 '[{\"key\":\"w\"}]'", "events"),
        ("app input tab_9 '[{\"event\":\"\"}]'", "events"),
        ("app input tab_9 '[{\"event\":\"key\",\"type\":\"x\"}]'", "events"),
        ("app input tab_9 '[{\"event\":\"key\"},{\"event\":\"key\",\"v\":1}]'", "events"),
        ("app input tab_9 '[{\"event\":\"key\",\"id\":1}]'", "events"),
        ("app input tab_9 '[{\"event\":\"key\",\"source\":\"user\"}]'", "events"),
        ("app events tab_9 ' '", "topic"),
        ("app events tab_9 log --limit 0", "limit"),
        ("app open ' '", "name"),
        ("app open --argv ''", "argv"),
        ("file show a.md --line 0", "line"),
        ("file show a.md --line 1 --anchor x", "anchor"),
        ("file show a.md --anchor ' '", "anchor"),
        ("file show a.md --anchor '#'", "anchor"),
        ("file open a.md --line 1 --column 0", "column"),
        ("agent send tab_7 '   '", "text"),
        ("agent send tab_7 hi --expects-reply --expires-ms 0", "expires-ms"),
        ("agent reply mail_3 '   '", "text"),
        ("wait --mail mail_3 --timeout-ms 0", "timeout-ms"),
        ("ask-user 'Now?' --timeout-ms 0", "timeout-ms"),
        ("skill write update deploy --body x --version 0", "version"),
        ("skill write update deploy --body x", "version"),
        ("skill write archive deploy", "hash"),
        ("skill graduate deploy --version 0", "version"),
        ("skill graduate deploy", "version"),
        ("skill record-use deploy --version 0", "version"),
        ("skill lint ' '", "text"),
        ("memory note ' '", "text"),
        ("memory search --limit 0", "limit"),
        ("memory sql ' '", "query"),
        ("memory sql --limit 0", "limit"),
    ];
    let unnamed = refused.into_iter().filter_map(|(line, name)| {
        let why = why(typed(line));
        let named = [format!("`--{name}`"), format!("`<{name}>`")].iter().any(|name| why.contains(name.as_str()));
        (!named || why.contains("`command") || why.contains("invalid type")).then(|| format!("{line}\n    {why}"))
    });
    let unnamed: Vec<_> = unnamed.collect();
    assert!(unnamed.is_empty(), "{}", unnamed.join("\n"));
    // (v1's was the manifest, and a worker that is empty)
    let package = |files: Value| serde_json::from_value::<Command>(json!({ "type": "plugin.propose", "plugin": "word-count", "files": files })).map_err(|why| why.to_string());
    let toml = "id = \"word-count\"";
    assert!(package(json!({ "worker/main.js": "deck.log(1)" })).unwrap_err().contains("a package has a plugin.toml"));
    assert!(package(json!({ "plugin.toml": " \n" })).is_err() && package(json!({ "plugin.toml": toml, "worker/main.js": "" })).is_err());
    assert!(package(json!({ "plugin.toml": toml })).is_ok() && package(json!({ "plugin.toml": toml, "worker/main.js": "deck.log(1)", "empty.txt": "" })).is_ok());

    let taken = [
        "browser click tab_7 --x 0 --y 0",
        "browser type tab_7 '' --clear",
        "browser type tab_7 ' '",
        "browser press tab_7 + Shift+Tab",
        "browser scroll tab_7 ref=e12",
        "browser scroll tab_7 --dy 0",
        "browser select tab_7 s --value ''",
        "browser screenshot tab_7 --rect=-5,-5,0.5,0.5",
        "app input tab_9 '[{\"event\":\"focus\"}]'",
        "file show a.md --anchor '#setup'",
        "file show a.md --line 1",
        "skill write update deploy --body '' --version 1",
        "skill write add deploy --everywhere --description a --body b",
        &format!("skill graduate deploy --hash {}", "9f".repeat(32)),
        "memory sql",
    ];
    for line in taken {
        typed(line).unwrap_or_else(|why| panic!("{line}\n{}", why.message()));
    }
    // An address as long as pages make them, and no longer.
    let address = |more: usize| format!("https://example.com/?{}", "q".repeat(URL_BYTES_MAX - "https://example.com/?".len() + more));
    for sent in ["browser open", "browser navigate tab_7", "browser wait tab_7 --url", "doc follow-link tab_7"] {
        assert!(typed(&format!("{sent} {}", address(0))).is_ok(), "{sent}");
        assert!(why(typed(&format!("{sent} {}", address(1)))).contains("longer than a web address may be"), "{sent}");
    }
}

#[test]
fn a_supplied_value_has_to_mean_something() {
    for (line, field) in [("memory search '   '", "words"), (r#"app input tab_9 '[{"event":"  "}]'"#, "events")] {
        let message = why(typed(line));
        assert!(message.contains(field), "{line}: {message}");
    }

    assert!(typed("memory search").is_ok());
    assert!(typed(r#"app input tab_9 '[{"event":"focus"}]'"#).is_ok());

    assert!(called(CommandName::MemorySearch, json!({"words":"   "})).is_err());
    assert!(called(CommandName::AppInput, json!({"tab":"tab_9","events":[{"event":"  "}]})).is_err());
}

#[test]
fn a_shell_timer_has_the_same_bounds_as_a_wait_timer() {
    for ms in [0, 59_999, 60_000, 3_600_000, 3_600_001, 86_400_000] {
        let valid = (60_000..=3_600_000).contains(&ms);
        let input = json!({"after_ms":ms});
        let local = given::values(Tool::Local(Local::BgShell).args(), args(&input.to_string()), &CALL);
        assert_eq!(local.is_ok(), valid, "{ms}");
        assert_eq!(called(CommandName::Wait, json!({"time_ms":ms})).is_ok(), valid);
        if let Err(why) = local {
            assert!(["60000", "3600000"].iter().all(|n| why.message().contains(n)));
        }
    }
}
