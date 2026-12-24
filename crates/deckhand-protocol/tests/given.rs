//! From what an agent typed or called to the command that is sent (`catalogue::given`), the same way for the CLI, MCP and
//! Pi. And what `deckhand_read` and `deckhand_run` let through.

use std::collections::BTreeMap;

use deckhand_protocol::{
    catalogue::{
        Does, Many, Own, Takes,
        given::{self, ALIASES, Edge, Given, Named},
        tools::{self, Profile, Tool},
    },
    command::{Command, CommandName, agents::ImageData},
    error::{ErrorCode, Refusal},
};
use serde_json::{Value, json};

/// An agent in `/work/web`.
struct Here;
impl Edge for Here {
    fn whole(&self, path: &str) -> String {
        if path.starts_with(['/', '~']) { path.into() } else { format!("/work/web/{path}") }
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
    given::command(command, given::words(command.entry().unwrap().args, rest, &Here)?, &Here)
}
fn called(command: CommandName, given: Value) -> Result<Command, Refusal> {
    given::command(command, Given::from_iter(given.as_object().unwrap().clone()), &Here)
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
        let given = given::words(entry.args, &words, &Here).unwrap();
        let one = sent(given::command(command, given.clone(), &Here));

        assert_eq!(one, sent(typed(&format!("deckhand {} {}", named.words(), entry.example))), "{command}");
        let mut flags = vec![];
        for (name, value) in &given {
            let several = value.as_array().filter(|_| entry.args.iter().any(|arg| arg.name == name && arg.many == Many::Again));
            for value in several.map_or(vec![value], |values| values.iter().collect()) {
                flags.push(format!("--{}={}", name.replace('_', "-"), value.as_str().map_or(value.to_string(), Into::into)));
            }
        }
        assert_eq!(one, sent(given::words(entry.args, &flags, &Here).and_then(|given| given::command(command, given, &Here))), "{command}: {flags:?}");
    }
}

#[test]
fn an_alias_stands_for_its_name() {
    let tools = Profile::all().flat_map(Profile::tools).map(Tool::args);
    let lists: Vec<_> = Named::all().map(Named::args).chain(tools).collect();
    for (alias, name) in ALIASES {
        let mut used = 0;
        for args in lists.iter().filter(|args| args.iter().any(|arg| arg.name == *name)) {
            let named = |given: Value| given::named(args, Given::from_iter(given.as_object().unwrap().clone()));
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
        ("browser click", "`tab` is missing: a browser tab's id, like `tab_7`."),
        ("browser click tab_7 a b", "“b” is too much here. Put a text with spaces between quotes."),
        ("browser click tab_7 a --softly", "There is no argument `softly` here. There are: `tab`, `selector`, `x`, `y`, `button`, `double`, `modifiers`."),
        ("browser click tab_7 a --button", "A value is missing after --button: `left`, `middle` or `right`."),
        ("browser click tab_7 a --button left --button right", "`button` is there twice."),
        ("browser click tab_7 a --x here", "`x` is a number, and not \"here\"."),
        ("browser click tab_7 a --double=maybe", "`double` is true or false."),
        ("memory search --since yesterday", "`since` is a day or a time, like `2026-12-24` or `2026-12-24T09:30:00Z`, and not \"yesterday\"."),
        ("app call tab_9 game.pause '{on'", "`params` isn't JSON:"),
        ("app list 'tab_9", "A ' is missing at the end of a text."),
        ("browser read tab_7 | head", "This isn't a shell: it takes one command, without |."),
        ("browser read \"$TAB\"", "This isn't a shell, so $ and ` do nothing in it."),
    ] {
        let is = why(typed(line));
        assert!(is.starts_with(said), "{line}\n  {is}\n  {said}");
    }
    // One place in the command, and two things for it.
    let both = why(typed("browser click tab_7 ref=e1 --x 5 --y 6"));
    assert!(both.contains("doesn't go with `selector`"), "{both}");
    // Of a choice, one has to be there. It names them all.
    let none = why(typed("browser wait tab_7"));
    assert!(none.starts_with("Say one of these: ") && none.contains("`selector`"), "{none}");
    assert_eq!(called(CommandName::PolicySet, json!({})).unwrap_err().code(), ErrorCode::UserOnly);
}

#[test]
fn what_a_value_can_look_like() {
    // Models write numbers as texts and texts as numbers, and `null` for what they leave out.
    assert_eq!(sent(called(CommandName::BrowserClick, json!({ "tab": "tab_7", "x": "5", "y": 6, "selector": null }))), sent(typed("browser click tab_7 --x 5 --y 6")));
    assert_eq!(sent(typed("agent reply mail_3 3000"))["text"], "3000");
    assert_eq!(sent(called(CommandName::AgentReply, json!({ "mail": "mail_3", "text": 3000 })))["text"], "3000");
    // `-` is what stands on the input, without the line's end that every program puts there.
    assert_eq!(sent(typed("agent reply mail_3 -"))["text"], "two\nlines");
    assert_eq!(sent(typed("agent reply mail_3 -- --no"))["text"], "--no");
    // All that is left is one text.
    assert_eq!(sent(typed("memory search login timeout --limit 5")), sent(typed("memory search 'login timeout' --limit=5")));
    // A path is a whole one when it leaves the agent.
    assert_eq!(sent(typed("file show docs/plan.md"))["path"], "/work/web/docs/plan.md");
    assert_eq!(sent(typed("file show ~/plan.md"))["path"], "~/plan.md");
    // Each of several is an item of the list, whether it can be there more than once or not.
    assert_eq!(sent(typed("wait --task task_3,task_4 --time-ms 5"))["any"], json!([{ "kind": "task", "task": "task_3" }, { "kind": "task", "task": "task_4" }, { "kind": "time", "ms": 5 }]));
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
        assert!(why(typed(&format!("memory search --since {text}"))).starts_with("`since` is a day or a time"), "{text}");
    }
}

/// An agent whose shell is off starts nothing with these two, whatever it asks for (§3.14 C).
#[test]
fn the_two_tools_start_no_program() {
    let (mut refused, mut read, mut run) = (0, 0, 0);
    for named in Named::all() {
        let line = |tool| {
            let example = match named {
                Named::Command(command) => command.entry().unwrap().example,
                Named::Own(own) => own.entry().example,
            };
            tools::line(tool, &format!("deckhand {} {example}", named.words()), Some("a text"), &Here)
        };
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
            assert!(no.code() == ErrorCode::BadArguments && no.message().contains("`deckhand_run`"), "{command}: {}", no.message());
            assert_eq!(by_run.unwrap().name(), command);
            run += 1;
        }
    }
    println!("{refused} refused, {read} read, {run} run");
    assert!(refused >= 10 && read >= 30 && run >= 50);
    assert_eq!(tools::line(Tool::Run, "sudo reboot", None, &Here).unwrap_err().code(), ErrorCode::UnknownCommand);
    assert!(Own::ALL.contains(&Own::Do));

    // A long text comes beside the line.
    let reply = |input| tools::line(Tool::Run, "deckhand agent reply mail_3 -", input, &Here);
    assert_eq!(sent(reply(Some("it's $5 | ok")))["text"], "it's $5 | ok");
    assert_eq!(why(reply(None)), "A `-` stands for `input`, and there is none.");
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
