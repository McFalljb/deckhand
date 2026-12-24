//! What agents are given, held on the files as they are written: one meaning in every spelling, the budgets kept, and no
//! name in a text that its reader can't use. `tests/formal/smt/tool_calls.mjs` holds the same files with a real validator.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use deckhand_protocol::{
    catalogue::{
        Does, GROUPS, Own,
        given::{self, Edge, Given, Named},
        help::{commands, help, list},
        names::{self, Reader},
        tools::{self, DEFINITIONS_BYTES_MAX, Harness, Profile, TOOLS_MAX, Tool},
    },
    command::{
        Command,
        CommandName::{self, *},
        agents::ImageData,
    },
    error::{ErrorCode, Refusal},
    r#gen::{
        FOLDER,
        agent::{
            calls,
            texts::{For, of_text},
        },
    },
    text::Line,
};
use serde_json::{Map, Value, json};

fn file(name: &str) -> String {
    fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../..").join(name)).unwrap()
}
fn agents_file(name: &str) -> String {
    file(&format!("{FOLDER}/agent/{name}"))
}

/// The value of a constant in Pi's file, which is JSON in TypeScript.
fn in_pi(name: &str) -> Value {
    let text = agents_file("pi.gen.ts");
    let (_, after) = text.split_once(&format!("export const {name}: ")).unwrap();
    let (_, value) = after.split_once(" = ").unwrap();
    let (value, _) = value.split_once(";\n").unwrap();
    serde_json::from_str(value).unwrap()
}

/// Each tool as its harness is told of it, from the file of that profile.
fn told(profile: Profile) -> Vec<Value> {
    if profile.harness == Harness::Pi {
        let (offered, all) = (in_pi("OFFERED"), in_pi("TOOLS"));
        let names = offered[if profile.shell { "shell" } else { "noShell" }].as_array().unwrap().clone();
        return names.iter().map(|name| all[name.as_str().unwrap()].clone()).collect();
    }
    server(profile)["tools"].as_array().unwrap().clone()
}
fn server(profile: Profile) -> Value {
    let harness = format!("{:?}", profile.harness).to_lowercase();
    serde_json::from_str(&agents_file(&format!("mcp/{harness}{}.json", if profile.shell { "" } else { "-no-shell" }))).unwrap()
}

/// Whoever gives a line, or calls a tool.
struct Giving(Reader<'static>);
const LINE: Giving = Giving(Reader::Line);
const CALL: Giving = Giving(Reader::Agent(Profile { harness: Harness::Claude, shell: false }, &[]));
impl Edge for Giving {
    fn reader(&self) -> Reader<'_> {
        self.0
    }
    fn whole(&self, path: &str) -> String {
        format!("/work/{path}")
    }
    fn input(&self) -> Result<String, String> {
        Ok("a text".into())
    }
    fn picture(&self, path: &str) -> Result<ImageData, String> {
        Ok(ImageData { mime: Line::new("image/png").unwrap(), data: path.into() })
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        Ok([(path.into(), String::new())].into())
    }
}
fn typed(line: &str) -> Result<Command, Refusal> {
    let typed = given::split(line)?;
    let Some((Named::Command(command), rest)) = given::find(&typed) else { panic!("no command: {line}") };
    given::command(command, given::words(command.entry().unwrap().args, rest, &LINE)?, &LINE)
}
fn as_given(call: &Map<String, Value>) -> Given {
    serde_json::from_str(&Value::Object(call.clone()).to_string()).unwrap()
}
fn sent(command: Result<Command, Refusal>) -> Value {
    serde_json::to_value(command.unwrap()).unwrap()
}

/// *Prove first*, 3. Every argument of every command, on a line and in a call.
#[test]
fn a_call_and_a_line_make_the_same_command() {
    let (mut commands, mut all) = (0, 0);
    for command in CommandName::ALL.iter().copied().filter(|command| command.entry().is_some()) {
        let calls = calls::of(command);
        for call in &calls {
            assert_eq!(sent(typed(&call.line)), sent(given::command(command, as_given(&call.given), &CALL)), "{}\n{:?}", call.line, call.given);
        }
        commands += 1;
        all += calls.len();
    }
    println!("{commands} commands, {all} calls");
    assert!(commands > 100 && all > 400);
}

/// And the calls that the validator takes through the files are those: as a tool of its own, or as a line for one of the two.
#[test]
fn what_the_validator_sees_is_what_deckhand_takes() {
    let shown: Value = serde_json::from_str(&file("schema/smt/tool_calls.json")).unwrap();
    let calls = |tool: &str| shown["calls"][tool].as_array().unwrap().iter().map(|call| call.as_object().unwrap().clone()).collect::<Vec<_>>();
    let mut through = BTreeSet::new();
    let mut tools = BTreeSet::new();
    for tool in Profile::all().flat_map(Profile::tools).filter(|tool| tools.insert(tool.name())) {
        for call in calls(&tool.name()) {
            match tool {
                Tool::Command(command) => assert_eq!(given::command(command, as_given(&call), &CALL).unwrap().name(), command),
                Tool::Read | Tool::Run => {
                    let given = given::named(tool.args(), as_given(&call), CALL.0).unwrap().into_iter().map(|(name, value)| (name, value.read::<String>().unwrap())).collect::<BTreeMap<_, _>>();
                    let line = &given["command"];
                    assert_eq!(sent(tools::line(tool, line, Some(&given["input"]), &CALL)), sent(typed(line)), "{line}");
                    through.insert(typed(line).unwrap().name());
                }
                Tool::Local(_) => drop(given::named(tool.args(), as_given(&call), CALL.0).unwrap()),
            }
        }
    }
    let named: BTreeSet<_> = shown["calls"].as_object().unwrap().keys().cloned().collect();
    assert_eq!(tools, named);
    // Whatever these two may do at all is there.
    let line = |command: CommandName| names::line(Named::Command(command), command.entry().unwrap().example);
    let may = CommandName::ALL.iter().copied().filter(|command| command.entry().is_some() && tools::line(Tool::Run, &line(*command), Some("a text"), &CALL).is_ok());
    assert_eq!(through, may.collect());
    let examples: BTreeSet<_> = shown["examples"].as_object().unwrap().keys().map(|name| CommandName::from_name(name).unwrap()).collect();
    assert_eq!(examples, CommandName::ALL.iter().copied().filter(|command| command.entry().is_some()).collect());
}

/// *Prove first*, 4: what is really sent, whatever is sent of a tool.
#[test]
fn every_profile_keeps_its_budget() {
    for profile in Profile::all() {
        let tools = told(profile);
        let bytes = if profile.harness == Harness::Pi { json!(tools).to_string().len() } else { server(profile).to_string().len() };
        println!("{profile:?}: {} tools, {bytes} bytes", tools.len());
        assert!(tools.len() <= TOOLS_MAX && bytes <= DEFINITIONS_BYTES_MAX, "{profile:?}: {} tools, {bytes} bytes", tools.len());
        assert_eq!(tools.iter().map(|tool| tool["name"].as_str().unwrap().to_string()).collect::<Vec<_>>(), profile.tools().into_iter().map(Tool::name).collect::<Vec<_>>());
    }
}

/// A harness asks its user before a tool unless it is told that the tool only reads.
#[test]
fn only_what_reads_says_so() {
    for profile in Profile::all().filter(|profile| profile.harness != Harness::Pi) {
        for (tool, told) in profile.tools().into_iter().zip(told(profile)) {
            let reads = match tool {
                Tool::Command(command) => command.entry().unwrap().does == Does::Reads,
                tool => tool == Tool::Read,
            };
            let hints = &told["annotations"];
            assert_eq!(hints["readOnlyHint"], reads, "{told}");
            assert!(!reads || hints["destructiveHint"] == false, "{told}");
            assert_eq!(hints["destructiveHint"], [Tool::Run, Tool::Command(AgentStop)].contains(&tool), "{told}");
        }
    }
}

/// *Prove first*, 2 and 5: a name in a text is one that its reader has, spelled as they have it. In all that is written.
#[test]
fn every_text_names_what_its_reader_has() {
    let (mut named, all) = (0, Profile::all().flat_map(Profile::tools).map(Tool::name).collect::<BTreeSet<_>>());
    for profile in Profile::all() {
        let tools = profile.tools();
        let shown: BTreeSet<_> = tools.iter().map(|tool| profile.shows(*tool).split('`').nth(1).unwrap().to_string()).collect();
        let prefix = profile.harness.prefix().unwrap_or("");
        let mut texts = vec![profile.instructions(&tools)];
        assert!(profile.harness == Harness::Pi || server(profile)["instructions"] == texts[0].as_str());
        told(profile).iter().for_each(|tool| texts_in(tool, &mut texts));
        for text in &texts {
            assert!(!text.contains("{agent") && !text.contains("{--") && !text.contains("{deckhand"), "{text}");
            for word in text.split('`').skip(1).step_by(2) {
                let is_tool = all.iter().any(|name| word == name || word == format!("{prefix}{name}"));
                // (words of their own: the arguments and what they can be)
                if is_tool && word.contains('_') || word.starts_with("mcp__") {
                    assert!(shown.contains(word), "{profile:?} has no {word}: {text}");
                    named += 1;
                }
                if let Some(line) = word.strip_prefix("deckhand ") {
                    let typed = given::split(line).unwrap();
                    assert!(given::find(&typed).is_some(), "{line}");
                }
            }
        }
    }
    println!("{named} names");
    assert!(named > 40);
}
fn texts_in(value: &Value, texts: &mut Vec<String>) {
    match value {
        Value::String(text) => texts.push(text.clone()),
        Value::Array(all) => all.iter().for_each(|value| texts_in(value, texts)),
        Value::Object(all) => all.values().for_each(|value| texts_in(value, texts)),
        _ => {}
    }
}

/// Each mistake that a text can have, planted.
#[test]
fn a_text_with_a_wrong_name_is_found() {
    let of = |text: &str, reader: For| of_text(text, Some(Tool::Command(BrowserClick)), BrowserClick.entry().unwrap().args, reader).join("\n");
    let status = For::Tool(Tool::Command(AgentStatus));
    for right in ["Use {browser.read} and {--tab}.", "`left` or `{{x}}`", "{deckhand browser.click tab_7 ref=e12}", "Run one `deckhand` command", "`tab_7`, `ref=e12`"] {
        assert_eq!(of(right, For::Help), "", "{right}");
    }
    for (text, reader, found) in [
        // A renamed command, tool or argument.
        ("Use {browser.look}.", For::Help, "“browser.look” names nothing"),
        ("Use {deckhand browser.look tab_7}.", For::Help, "“deckhand browser.look tab_7” names nothing"),
        ("Not with {--window}.", For::Help, "it has no argument “window”"),
        // A line that doesn't work.
        ("Use {deckhand browser.read tab_7 --softly}.", For::Help, "the line for `browser read` doesn't work: There is no argument `softly`"),
        // One that agents don't have.
        ("Use {policy.set}.", For::Help, "agents don't have `policy.set`"),
        ("Use {bg_shell}.", For::Help, "`bg_shell` is no command"),
        // By hand.
        ("Use `deckhand browser read`.", For::Help, "“deckhand browser read” is written by hand"),
        ("Use deckhand browser read.", For::Help, "“deckhand browser read” is written by hand"),
        ("Use `browser read`.", For::Help, "“browser read” is written by hand"),
        ("Use `browser.read`.", For::Help, "“browser.read” is written by hand"),
        ("Use `wait`.", For::Help, "“wait” is written by hand"),
        ("Use agent_start.", For::Help, "“agent_start” is written by hand"),
        ("Not with `tab`.", For::Help, "“tab” is written by hand"),
        ("Not with --tab.", For::Help, "“--tab” is written by hand"),
        // What some of its readers lack: in their harness, without a shell, or because of what the user set.
        ("Use {bg_shell}.", status, "not everybody who has agent_status can use bg_shell: Profile"),
        ("Use {deckhand_read}.", status, "not everybody who has agent_status can use deckhand_read: Profile"),
        ("Use {browser_screenshot}.", status, "names nothing"),
        ("Use {browser.screenshot}.", status, "not everybody who has agent_status can use browser_screenshot: "),
        ("Use {agent.list}.", status, "`agent list` is no tool, so give the whole line"),
        ("Use {deckhand shell.open ses_3}.", status, "not everybody who has agent_status can use shell_open: Profile"),
        ("Use {deckhand shot out.png}.", status, "`deckhand shot` takes a shell"),
    ] {
        let is = of(text, reader);
        assert!(is.contains(found), "{text}\n  {is}\n  {found}");
    }
    // What none of its readers can lack is fine. Whoever may ask for the status of an agent may write to one they started, and end it.
    assert_eq!(of("Use {wait}, {ask_user}, {agent.reply}, {agent.send}, {agent.stop} or {deckhand agent.inbox mail_3}.", status), "");
}

/// *Prove first*, 1 and 2, for the help: a page for each command, with every argument and its example.
#[test]
fn the_help_has_everything() {
    let reference = agents_file("commands.md");
    let ask = |words: &str| help(&given::split(words).unwrap(), |_| true).unwrap();
    assert!(reference.contains(&format!("```text\n{}```", ask(""))));
    for named in Named::all() {
        let page = ask(&named.words());
        for arg in named.args() {
            let shown = if arg.by_place { format!("  <{}>", arg.name) } else { format!("  --{}", arg.name.replace('_', "-")) };
            assert!(page.contains(&shown), "{shown} isn't in:\n{page}");
        }
        assert!(page.contains(&format!("Example:\n  {}\n", names::line(named, named.entry().example))) && page.contains(named.about()), "{page}");
        assert!(!page.contains("You may not"), "{page}");
        assert!(reference.contains(&format!("```text\n{page}```")), "{} isn't in the reference", named.words());
        // However it is written.
        assert_eq!(ask(&format!("deckhand {}", named.words())), page);
        if let Named::Command(command) = named {
            assert_eq!([ask(command.as_str()), ask(&command.tool_name())], [page.clone(), page.clone()]);
        }
        let group = named.words().split(' ').next().unwrap().to_string();
        assert!(ask(&group).contains(named.about()) && ask(&group).contains(&named.words()), "{group}");
    }
    let unknown = help(&["agent".into(), "begin".into()], |_| true).unwrap_err();
    assert_eq!((unknown.code(), unknown.message()), (ErrorCode::UnknownCommand, "There is no command “agent begin”."));
}

/// Of the list everything can be seen at a glance.
#[test]
fn the_list_fits_on_a_screen() {
    let list = list(|_| true);
    assert!(list.lines().count() <= 60, "{} lines", list.lines().count());
    assert!(list.lines().all(|line| line.chars().count() <= 80), "{list}");
    let groups: BTreeSet<_> = GROUPS.iter().flat_map(|(_, groups)| *groups).map(|(group, _)| *group).collect();
    assert!(groups.iter().all(|group| list.contains(&format!("\n  {group} "))), "{list}");
    // And of a group: each of its commands is one line.
    for group in groups {
        let own: Vec<_> = Named::all().filter(|named| named.words().split(' ').next() == Some(group)).collect();
        let text = commands(&own);
        assert!(text.lines().count() == own.len() + 3 && text.lines().all(|line| line.chars().count() <= 150), "{text}");
    }
}

/// With a core only what the caller may use is listed. Whoever asks for something else learns that it isn't theirs.
#[test]
fn the_help_lists_what_the_caller_may_use() {
    let no_browser = |named: Named| !named.words().starts_with("browser ") && named != Named::Command(AgentStop) && named != Named::Own(Own::Do);
    let ask = |words: &str| help(&given::split(words).unwrap(), no_browser).unwrap();
    assert!(!ask("").contains("\n  browser ") && !ask("").contains("\n  do ") && ask("").contains("\n  agent "));
    assert!(!ask("agent").contains("agent stop") && ask("agent").contains("agent start"));
    for not_theirs in ["agent stop", "browser", "browser click"] {
        assert!(ask(not_theirs).contains("You may not use this now.") && ask(not_theirs).contains(not_theirs), "{}", ask(not_theirs));
    }
    // Nobody may do anything: still no panic, and the ways to ask are there.
    assert!(list(|_| false).lines().count() == 3);
}

/// With one tool more, or a word too many, nothing is made.
#[test]
fn a_profile_over_its_budget_is_refused() {
    use deckhand_protocol::r#gen::catalogue::of_tools;
    for profile in Profile::all() {
        let tools = profile.tools();
        assert_eq!(of_tools(profile, &tools), [""; 0]);
        let more: Vec<_> = tools.iter().chain([&Tool::Command(BrowserClick); TOOLS_MAX]).copied().take(TOOLS_MAX + 1).collect();
        assert!(of_tools(profile, &more).iter().any(|problem| problem.contains("13 tools, and 12 are the most")), "{profile:?}");
    }
}
