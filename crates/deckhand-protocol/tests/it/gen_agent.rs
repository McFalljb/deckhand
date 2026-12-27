//! What agents are given, held on the files as they are written: one meaning in every spelling, the budgets kept, and no
//! name in a text that its reader can't use. `tests/formal/smt/tool_calls.mjs` holds the same files with a real validator.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::LazyLock,
};

use deckhand_protocol::{
    authority::{Agents, Asker, Effect, offers, row},
    catalogue::{
        self, Does, Entry, GROUPS, Many, Own, Takes,
        given::{self, Edge, Given, Named},
        help::{GUIDES, commands, guide, help, in_group, list},
        mcp,
        names::{self, Reader},
        tools::{self, Agent, DEFINITIONS_BYTES_MAX, Harness, INSTRUCTIONS, Local, Profile, TOOLS_MAX, Tool},
    },
    command::{
        Command,
        CommandName::{self, *},
        agents::ImageData,
    },
    error::{ErrorCode, Refusal},
    r#gen::{
        FOLDER, Files,
        agent::{
            calls, pages as templates, readers,
            texts::{About, Kind, of_text},
            tools::with_all,
        },
    },
    json::Json,
    policy::{AgentRights, Control},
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
struct Giving<'a>(Reader<'a>);
const LINE: Giving<'static> = Giving(Reader::Line);
const CALL: Giving<'static> = Giving(Reader::Agent(Agent { profile: Profile { harness: Harness::Claude, shell: false }, given: &[], may: &[] }));
impl Edge for Giving<'_> {
    fn reader(&self) -> Reader<'_> {
        self.0
    }
    fn whole(&self, path: &str) -> Result<String, String> {
        Ok(format!("/work/{path}"))
    }
    fn input(&self) -> Result<String, String> {
        Ok("a text".into())
    }
    fn picture(&self, path: &str) -> Result<ImageData, String> {
        Ok(ImageData { mime: Line::new("image/png").unwrap(), data: path.into() })
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        Ok([("plugin.toml".into(), format!("# {path}"))].into())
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

/// *Prove first*, 3. Every argument of every command, on a line and in a call. What the one is refused, the other is.
#[test]
fn a_call_and_a_line_make_the_same_command() {
    let (mut commands, mut all, mut taken, mut never) = (0, 0, 0, vec![]);
    let whatever = |sent: Result<Command, Refusal>| sent.map(|command| serde_json::to_value(command).unwrap()).map_err(|why| why.code());
    for (command, entry) in catalogue::commands() {
        let calls = calls::of(command);
        let mut said = BTreeSet::new();
        for call in &calls {
            let is = whatever(given::command(command, as_given(&call.given), &CALL));
            assert_eq!(whatever(typed(&call.line)), is, "{}\n{:?}", call.line, call.given);
            if is.is_ok() {
                taken += 1;
                said.extend(call.given.keys().map(String::as_str));
            }
        }
        // (nobody asked Deckhand when they were made)
        never.extend(entry.args.iter().filter(|arg| !said.contains(arg.name)).map(|arg| format!("{command}: {}", arg.name)));
        for arg in entry.args.iter().filter(|arg| arg.takes == Takes::Truth) {
            assert!([true, false].iter().all(|yes| calls.iter().any(|call| call.given.get(arg.name) == Some(&json!(yes)))), "{command}: `{}` is said in only one way", arg.name);
        }
        commands += 1;
        all += calls.len();
    }
    assert_eq!(never, [""; 0], "arguments that are in no call that is taken");
    println!("{commands} commands, {all} calls, {taken} taken");
    assert!(commands > 100 && taken > 800 && all > taken + 800);
}

/// Whatever list of words an argument has, a wrong one is said with the argument's name and those there are.
#[test]
fn a_word_that_isnt_one_of_a_list_is_named() {
    fn mistyped(value: &Value) -> Value {
        match value {
            Value::Array(all) => all.iter().map(mistyped).collect(),
            Value::Object(all) => all.iter().map(|(name, value)| (name.clone(), mistyped(value))).collect::<Map<_, _>>().into(),
            Value::String(_) => json!("finisyhed"),
            other => other.clone(),
        }
    }
    let mut named = 0;
    for (command, entry) in catalogue::commands() {
        let taken = calls::of(command).into_iter().filter(|call| given::command(command, as_given(&call.given), &CALL).is_ok());
        for call in taken {
            for arg in entry.args.iter().filter(|arg| call.given.contains_key(arg.name)) {
                let mut wrong = call.given.clone();
                wrong.insert(arg.name.into(), mistyped(&call.given[arg.name]));
                let Err(why) = given::command(command, as_given(&wrong), &CALL) else { continue };
                assert!(!why.message().contains("variant"), "{command}: {}", why.message());
                if let Some((of, there)) = why.message().split_once(" is one of ") {
                    let there: Vec<_> = there.split_once(", and not ").unwrap().0.split(", ").collect();
                    assert!(of == format!("`{}`", arg.name) && there.iter().all(|word| arg.about.contains(&format!("`{word}`"))), "{command}: {}", why.message());
                    named += 1;
                }
            }
        }
    }
    println!("{named} words");
    assert!(named > 100);
}

/// And the validator has calls of every tool, with each of its arguments, that Deckhand takes, and others that it refuses.
/// Through the two that take a line goes every command that they may do at all.
#[test]
fn the_validator_sees_every_argument_and_every_command() {
    let shown: Value = serde_json::from_str(&file("schema/smt/tool_calls.json")).unwrap();
    assert_eq!(shown["calls"].as_object().unwrap().keys().cloned().collect::<BTreeSet<_>>(), Tool::all().into_iter().map(Tool::name).collect());
    for tool in Tool::all() {
        let calls = shown["calls"][tool.name()].as_array().unwrap();
        let (taken, refused): (Vec<_>, Vec<_>) = calls.iter().partition(|call| call["refused"].is_null());
        assert!(refused.len() > 3, "{}", tool.name());
        for arg in tool.args() {
            assert!(taken.iter().any(|call| !call["call"][arg.name].is_null()), "{}: `{}` is in no call that is taken", tool.name(), arg.name);
        }
        if let Tool::Read | Tool::Run = tool {
            let through: BTreeSet<_> = taken.iter().filter(|call| call["how"] == "as it is").map(|call| typed(call["call"]["command"].as_str().unwrap()).unwrap().name()).collect();
            let may = |(command, entry): &(CommandName, Entry)| (tool == Tool::Run || entry.does == Does::Reads) && row(*command).effect != Effect::Programs;
            assert_eq!(through, catalogue::commands().filter(may).map(|(command, _)| command).collect(), "{}", tool.name());
        }
    }
    assert_eq!(shown["examples"].as_object().unwrap().keys().cloned().collect::<BTreeSet<_>>(), catalogue::commands().map(|(command, _)| command.to_string()).collect());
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

/// Agents of every kind, by what the authority table lets them do.
fn each_agent() -> Vec<(String, bool, AgentRights)> {
    readers::all().into_iter().map(|one| (one.who, one.shell, one.rights)).collect()
}
/// And what each may do. Whoever may do the same is told the same, so of those there is one.
fn each_way_to_be_an_agent() -> Vec<(String, bool, BTreeSet<CommandName>)> {
    let mut seen = BTreeSet::new();
    let ways = each_agent().into_iter().map(|(who, shell, rights)| (who, shell, CommandName::ALL.iter().copied().filter(|command| offers(Asker::Agent(&rights), *command)).collect::<BTreeSet<_>>()));
    ways.filter(|(_, shell, may)| seen.insert((*shell, may.clone()))).collect()
}

/// Every name in what an agent is told is one of a tool that it has or of a command that it may use, spelled as its
/// harness has it, and nothing is left of a reference. How many there are.
fn hold(agent: Agent<'_>, texts: &[String], who: &str) -> usize {
    let mut named = 0;
    let shown: BTreeSet<_> = agent.given.iter().map(|tool| agent.profile.shows(*tool).split('`').nth(1).unwrap().to_string()).collect();
    let prefix = agent.profile.harness.prefix().unwrap_or("");
    let tools: BTreeSet<_> = Tool::all().into_iter().flat_map(|tool| [tool.name(), format!("{prefix}{}", tool.name())]).collect();
    for text in texts {
        assert!(!["{agent", "{--", "{deckhand", "{wait"].iter().any(|reference| text.contains(reference)), "{text}");
        for word in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            // (`wait` is a word like any other, but between backticks)
            let is_tool = word.starts_with("mcp__") || word.contains('_') && tools.contains(word);
            assert!(!is_tool || shown.contains(word), "{who} has no {word}: {text}");
            named += usize::from(is_tool);
        }
        for word in text.split('`').skip(1).step_by(2) {
            assert!(word != "wait" || shown.contains(word), "{who} has no {word}: {text}");
            if let Some(line) = word.strip_prefix("deckhand ") {
                let typed = given::split(line).unwrap();
                match given::find(&typed).unwrap_or_else(|| panic!("{line}")).0 {
                    Named::Command(command) => assert!(agent.may.contains(&command), "{who} may not use {command}: {text}"),
                    Named::Own(_) => assert!(agent.profile.shell, "{who} has no shell: {text}"),
                }
                assert!(agent.profile.shell || agent.given.contains(&Tool::Read) || agent.given.contains(&Tool::Run), "{who} can type nothing: {text}");
                named += 1;
            }
        }
    }
    named
}

/// All that an agent is told, whatever it does: with its list, and after each refusal.
fn all_told(agent: Agent<'_>) -> Vec<String> {
    let mut texts = vec![agent.instructions()];
    if agent.profile.harness == Harness::Pi {
        texts.extend(agent.given.iter().flat_map(|tool| [vec![agent.about(*tool)], agent.advice(*tool)].concat()));
    } else {
        for tool in mcp::server(agent, schema).tools {
            texts.push(tool.description);
            texts_in(&tool.takes.read().unwrap(), &mut texts);
        }
    }
    texts.extend(ErrorCode::ALL.iter().map(|code| agent.next_step(*code)));
    texts
}
/// Of a tool's arguments, from the file that a server has them from.
fn schema(tool: Tool) -> Json {
    static SCHEMAS: LazyLock<BTreeMap<String, Json>> = LazyLock::new(|| serde_json::from_str(&agents_file("schemas.json")).unwrap());
    SCHEMAS[&tool.name()].clone()
}

/// *Prove first*, 2 and 5, for whoever is told something: with a tool less, with only one, and with what each kind of agent
/// may do at all.
#[test]
fn nobody_is_told_of_what_they_havent_got() {
    nobody_is_told(3);
}
#[test]
#[ignore = "the same for long: each of them with each harness"]
fn nobody_with_any_harness_is_told_of_what_they_havent_got() {
    nobody_is_told(1);
}
/// Each harness has one in so many of all agents. The next harness has others.
fn nobody_is_told(every: usize) {
    let (mut named, mut agents, agents_there) = (0, 0, each_way_to_be_an_agent());
    let all: Vec<_> = catalogue::commands().map(|(command, _)| command).collect();
    let mut told = |profile: Profile, given: &[Tool], may: &[CommandName], who: &str| {
        let agent = Agent { profile, given, may };
        named += hold(agent, &all_told(agent), &format!("{who}, {profile:?}"));
        agents += 1;
    };
    for (nth, profile) in Profile::all().enumerate() {
        let tools = profile.tools();
        told(profile, &tools, &all, "one with everything");
        told(profile, &tools, &[Help, AgentInbox, ActionItemSet], "one that may do nothing");
        for tool in tools.iter().skip(nth % every).step_by(every) {
            told(profile, &profile.offered(|other| other != *tool), &all, &format!("one without {}", tool.name()));
            told(profile, &profile.offered(|other| other == *tool), &all, &format!("one with only {}", tool.name()));
        }
        for (who, _, may) in agents_there.iter().filter(|(_, shell, _)| *shell == profile.shell).skip(nth % every).step_by(every) {
            let may: Vec<_> = all.iter().filter(|command| may.contains(command)).copied().collect();
            // (Deckhand's own helpers and read-only jobs don't get the two that take a line)
            for lines in [true, false] {
                let offered = profile.offered(|tool| if let Tool::Command(command) = tool { may.contains(&command) } else { lines || !matches!(tool, Tool::Read | Tool::Run) });
                told(profile, &offered, &may, who);
            }
        }
    }
    println!("{agents} agents, {named} names");
    assert!(agents > 400 / every && named > 10_000 / every);
}

/// And whoever has everything is told every sentence. Otherwise the test above would hold for texts that say nothing.
#[test]
fn whoever_has_everything_is_told_everything() {
    let every: Vec<_> = catalogue::commands().map(|(command, _)| command).collect();
    let sentences = |texts: &[String]| texts.iter().map(|text| names::each_sentence(text).count()).sum::<usize>();
    for profile in Profile::all() {
        let agent = Agent { profile, given: &profile.tools(), may: &every };
        for tool in agent.given {
            let all: Vec<_> = tool.advice().iter().map(ToString::to_string).collect();
            assert_eq!(sentences(&agent.advice(*tool)), sentences(&all), "{profile:?}: {}: {:?}", tool.name(), agent.advice(*tool));
        }
        assert_eq!(sentences(&[agent.instructions()]), sentences(&[INSTRUCTIONS.into()]), "{}", agent.instructions());
        for code in ErrorCode::ALL {
            let theirs = |command: &CommandName| command.entry().is_none() || !profile.shell && row(*command).effect == Effect::Programs;
            let asks = code.next_step().commands().iter().filter(|command| theirs(command)).count();
            assert_eq!(agent.next_step(*code).matches("Ask the user to ").count(), asks + code.next_step().say.matches("Ask the user to ").count(), "{code}: {}", agent.next_step(*code));
        }
    }
}

/// The files are what is told to one with everything, whether the schemas come from the types or from their file.
#[test]
fn the_files_are_what_a_server_says_with_everything() {
    let every: Vec<_> = catalogue::commands().map(|(command, _)| command).collect();
    for profile in Profile::all() {
        let agent = Agent { profile, given: &profile.tools(), may: &every };
        if profile.harness == Harness::Pi {
            let is = told(profile);
            assert_eq!(is.len(), agent.given.len());
            for (tool, is) in agent.given.iter().zip(&is) {
                assert_eq!((is["description"].as_str(), &is["parameters"]), (Some(&*agent.about(*tool)), &schema(*tool).read::<Value>().unwrap()));
            }
        } else {
            assert_eq!(serde_json::to_value(mcp::server(agent, schema)).unwrap(), server(profile), "{profile:?}");
        }
    }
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
    use About::{Named as Of, Tool as Is};
    let click = Of(Named::Command(BrowserClick));
    let args = |about| match about {
        Of(named) => named.args(),
        Is(tool) => tool.args(),
        About::Nothing => &[],
    };
    let of = |text: &str, about: About, kind: Kind| of_text(text, about, args(about), kind).join("\n");
    let (bg_shell, bg_control) = (Is(Tool::Local(Local::BgShell)), Is(Tool::Local(Local::BgControl)));
    for (text, about, kind) in [
        ("`left` or `{{x}}`, not with {--tab}: {deckhand browser.click tab_7 ref=e12}", click, Kind::Arg),
        ("Run one `deckhand` command. `tab_7`, `ref=e12`", click, Kind::Is),
        ("Use {browser.read}, {wait}, {bg_shell}, {shot}, {--tab} and {deckhand shell.open ses_3}.", click, Kind::Sentences),
        ("Ask {deckhand help browser click}, {deckhand help browser} or {deckhand help agent.start}.", click, Kind::Sentences),
        ("What {bg_shell} started.", bg_control, Kind::Is),
        ("With {bg_shell} and {bg_control}.", bg_shell, Kind::Is),
        ("As in {deckhand browser.read tab_7}.", Is(Tool::Read), Kind::Arg),
        ("As in {deckhand browser.click tab_7 ref=e12}.", Is(Tool::Run), Kind::Is),
        ("Update it with {machine.update}.", About::Nothing, Kind::NextStep),
        ("Do {deckhand agent.stop agt_5}, then {agent.stop}.", About::Nothing, Kind::Guide),
        ("Do {agent.stop {\"agent\": \"agt_5\"}} and `git status --all`, `--short`, {deckhand agent.resume agt_5 'Go. On.'}.", About::Nothing, Kind::Page),
    ] {
        assert_eq!(of(text, about, kind), "", "{text}");
    }
    for (text, about, kind, found) in [
        // A renamed command, tool or argument.
        ("Use {browser.look}.", click, Kind::Sentences, "“browser.look” names nothing"),
        ("Use {browser_screenshot}.", click, Kind::Sentences, "“browser_screenshot” names nothing"),
        ("Use {deckhand browser.look tab_7}.", click, Kind::Sentences, "“deckhand browser.look tab_7” names nothing"),
        ("Not with {--window}.", click, Kind::Arg, "it has no argument “window”"),
        // A line that doesn't work, in the command's own text, in advice, for `help`, and for what the CLI does itself.
        ("As in {deckhand browser.click tab_7 --softly}.", click, Kind::Is, "the line for `browser click` doesn't work: There is no argument `softly`"),
        ("Use {deckhand browser.read tab_7 --softly}.", click, Kind::Sentences, "the line for `browser read` doesn't work: There is no argument `softly`"),
        ("Ask {deckhand help browser tap}.", click, Kind::Sentences, "the line for `help` doesn't work: There is no command “browser tap”"),
        ("See {deckhand diagnostics --old-log core}.", click, Kind::Sentences, "the line for `diagnostics` doesn't work: There is no argument `old_log`"),
        ("See {deckhand diagnostics --log old}.", click, Kind::Sentences, "`--log` is one of core, window, holder"),
        ("Stop {deckhand agent.stop agt_5}.", click, Kind::Sentences, "`agent stop` is a tool, and a tool takes no line"),
        // One that the tool itself doesn't take.
        ("As in {deckhand action_item.set database 'Which database?'}.", Is(Tool::Read), Kind::Arg, "deckhand_read doesn't take `deckhand action-item set database 'Which database?'`: "),
        ("As in {deckhand shell.open ses_3}.", Is(Tool::Run), Kind::Is, "deckhand_run doesn't take `deckhand shell open ses_3`: "),
        // One that agents don't have.
        ("Use {policy.set}.", click, Kind::Sentences, "agents don't have `policy.set`"),
        // What a thing is said to be names nothing that its reader may lack.
        ("What {wait} ends.", click, Kind::Is, "not everybody who reads it has `wait`, so say it in a sentence of its own"),
        ("What {bg_shell} started.", click, Kind::Is, "not everybody who reads it has `bg_shell`"),
        ("As {app.list} has it.", click, Kind::Arg, "not everybody who reads it has `app list`"),
        ("As in {deckhand browser.read tab_7}.", click, Kind::Arg, "`browser read` is another command, so say it in a sentence of its own"),
        // And an argument's text no tool at all, since each harness has another name for one.
        ("What {bg_shell} started.", bg_control, Kind::Arg, "not everybody who reads it has `bg_shell`"),
        // A guide is for a line, and a page's call has to work.
        ("Use {bg_shell}.", About::Nothing, Kind::Guide, "a guide is read where there is only the command line"),
        ("Do {agent.stop {\"agent\": \"agt_5\"}}.", About::Nothing, Kind::Guide, "a guide is read where there is only the command line"),
        ("Do {deckhand agent.stop agt_5 --now}.", About::Nothing, Kind::Guide, "the line for `agent stop` doesn't work: There is no argument `now`"),
        ("Do {agent.stop {\"agent\": \"agt_5\"}}.", click, Kind::Sentences, "a call of agent_stop is for a page"),
        ("Do {agent.stop {\"agent\": 5}}.", About::Nothing, Kind::Page, "the call of agent_stop doesn't work: "),
        ("Do {agent.stop {}}.", About::Nothing, Kind::Page, "the call of agent_stop doesn't work: `agent` is missing"),
        ("Do {agent.halt {\"agent\": \"agt_5\"}}.", About::Nothing, Kind::Page, "“agent.halt {\"agent\": \"agt_5\"}” names nothing"),
        ("Do {deckhand agent.stop agt_5}.", About::Nothing, Kind::Page, "`agent stop` is a tool, and a tool takes no line"),
        ("Add `--wake`.", About::Nothing, Kind::Page, "“--wake” is written by hand"),
        ("Add --wake.", About::Nothing, Kind::Guide, "“--wake” is written by hand"),
        ("Do `deckhand agent stop agt_5`.", About::Nothing, Kind::Page, "“deckhand agent stop agt_5” is written by hand"),
        ("Use bg_shell.", About::Nothing, Kind::Page, "“bg_shell” is written by hand"),
        // By hand.
        ("Use `deckhand browser read`.", click, Kind::Sentences, "“deckhand browser read” is written by hand"),
        ("Use deckhand browser read.", click, Kind::Sentences, "“deckhand browser read” is written by hand"),
        ("Use `browser read`.", click, Kind::Sentences, "“browser read” is written by hand"),
        ("Use `browser.read`.", click, Kind::Sentences, "“browser.read” is written by hand"),
        ("Use `wait`.", click, Kind::Sentences, "“wait” is written by hand"),
        ("Use agent_start.", click, Kind::Sentences, "“agent_start” is written by hand"),
        ("Use mcp__plugin_deckhand_deckhand__wait.", click, Kind::Sentences, "“mcp__plugin_deckhand_deckhand__wait” is written by hand"),
        ("Not with `tab`.", click, Kind::Arg, "“tab” is written by hand"),
        ("Not with --tab.", click, Kind::Arg, "“--tab” is written by hand"),
    ] {
        let is = of(text, about, kind);
        assert!(is.contains(found), "{text}\n  {is}\n  {found}");
    }
}

/// *Prove first*, 1 and 2, for the help: a page for each command, with every argument and its example.
#[test]
fn the_help_has_everything() {
    let reference = agents_file("commands.md");
    let ask = |words: &str| help(&given::split(words).unwrap(), |_| true).unwrap();
    assert!(reference.contains(&format!("```text\n{}```", ask(""))));
    for named in Named::all() {
        let page = ask(&named.words());
        let advice: Vec<_> = named.entry().advice.iter().map(|advice| Reader::Line.sentences(advice, named.args())).collect();
        assert!(advice.iter().all(|advice| page.contains(&format!("\n{advice}\n"))), "{page}");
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

/// What an agent has to know before it does something, where it looks for it. Which facts, and not in which words.
#[test]
fn a_page_of_the_help_has_what_it_takes() {
    let page = |words: &str| help(&given::split(words).unwrap(), |_| true).unwrap();
    for (words, facts) in [
        ("app input", &["logical pixels", "top left", "`move` (`x`, `y`)", "`scroll` (`dx`, `dy`, `x`, `y`)", "`enter`", "`left_shift`", "`down` or `up`", "release"][..]),
        ("app screenshot", &["ended", "last frame"]),
        // A program that isn't on the list isn't for a sandbox.
        ("app", &["sandbox"]),
        // The page is there, and what is searched for isn't yet. Who says that the tab was handed back. What is new.
        ("browser", &["deckhand browser wait tab_7 --text ", "deckhand ask-user '", "deckhand browser console tab_7 --after ", "deckhand browser network tab_7 --after ", "`next`"]),
        // Other news can come first, and the same twice.
        ("wait", &["a question to you", "wait again", "The same id"]),
        ("agent", &["a question to you", "wait again"]),
        // What is so when the watch begins is in its answer.
        ("agent watch", &["`already`"]),
        ("agent start", &["or a name from your list in Settings"]),
    ] {
        for fact in facts {
            assert!(page(words).contains(fact), "{words}: {fact} isn't in:\n{}", page(words));
        }
    }
    assert!(!page("agent").contains("doesn't come a second time") && !page("file").contains("Nothing comes back"));
}

/// The one line that says what a group is for promises nobody what they may not do. And whoever sees a group in the list is
/// told something of it.
#[test]
fn a_groups_line_is_narrowed_too() {
    let (mut lines, mut promised, mut groups) = (0, vec![], BTreeMap::new());
    for (who, _, may) in each_way_to_be_an_agent() {
        let may = |named: Named| if let Named::Command(command) = named { may.contains(&command) } else { true };
        for line in list(may).lines().filter(|line| line.starts_with("  ") && !line.starts_with("  deckhand ")) {
            let (group, about) = line.trim().split_once("  ").unwrap_or_else(|| panic!("{who}: nothing is said of {line}"));
            let named = || in_group(group).filter_map(|named| Some((named.words().split(' ').nth(1)?.to_string(), named))).collect::<Vec<_>>();
            let of_group = groups.entry(group.to_string()).or_insert_with(named);
            let own = |word: &str| of_group.iter().find(|(own, _)| own == word).map(|(_, named)| *named);
            for word in about.split(|c: char| !c.is_ascii_alphanumeric() && c != '-') {
                promised.extend(own(word).filter(|named| !may(*named)).map(|named| format!("{who}: {} in: {}", named.words(), line.trim())));
            }
            lines += 1;
        }
    }
    assert!(promised.is_empty(), "{} promises, the first: {}", promised.len(), promised[0]);
    assert!(lines > 1000, "{lines}");
}

/// What takes several words by its place says so, in the first line of its page and in the list of its group.
#[test]
fn what_takes_several_says_so() {
    let mut several = 0;
    for named in Named::all() {
        for arg in named.args().iter().filter(|arg| arg.by_place) {
            let page = help(&[named.words()], |_| true).unwrap();
            let shown = format!("<{}>…", arg.name);
            let is = page.lines().next().unwrap().contains(&shown) && commands(&[named]).contains(&shown);
            assert_eq!(is, matches!(arg.many, Many::Again | Many::Rest), "{page}");
            several += usize::from(is);
        }
    }
    assert!(several >= 6, "{several}");
}

/// Of the list everything can be seen at a glance.
#[test]
fn the_list_fits_on_a_screen() {
    let list = list(|_| true);
    assert!(list.lines().count() <= 60, "{} lines", list.lines().count());
    assert!(list.lines().all(|line| line.chars().count() <= 80), "{list}");
    let groups: BTreeSet<_> = GROUPS.iter().flat_map(|(_, groups)| *groups).map(|group| group.name).collect();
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
    // And no page sends anybody to what isn't theirs.
    let page = |may: bool| help(&["agent".into(), "send".into()], |named| may || named != Named::Command(Wait)).unwrap();
    assert!(page(true).contains("With `--expects-reply`, give the id that you get back to `deckhand wait`.") && !page(false).contains("deckhand wait") && page(false).contains("--expects-reply"));
    // Nobody may do anything: still no panic, and the ways to ask are there.
    assert!(list(|_| false).lines().count() == 5);
}

// ---- the texts that were written by hand: guides, skills, prompts and roles

/// Everything that is made for agents, by its path in `agent/`.
fn made() -> Files {
    crate::generated::committed(&format!("{FOLDER}/agent"))
}
/// Every page that a harness gets, and what holds in each role of Pi's.
fn pages() -> Files {
    let files = made().into_iter().filter(|(name, _)| name.contains('/') && name.ends_with(".md"));
    files.chain(templates::roles().map(|role| (format!("{ALWAYS}{role}"), always(role)))).collect()
}
const ALWAYS: &str = "pi/always/";
/// As an agent in Pi is told it that has everything.
fn always(role: &str) -> String {
    with_all(Profile { harness: Harness::Pi, shell: true }, |agent| templates::told_always(role, agent))
}
/// And what `deckhand help` prints for each group that has a guide.
fn guides() -> impl Iterator<Item = (String, String)> {
    GUIDES.iter().map(|(group, _)| (format!("deckhand help {group}"), help(&[group.to_string()], |_| true).unwrap()))
}

/// What a page shows that somebody could type or call: each line with `deckhand`, and each call.
fn shown(page: &str) -> (Vec<String>, Vec<(Tool, Given)>) {
    let mut lines: Vec<String> = page.lines().map(str::trim_start).filter(|line| line.starts_with("deckhand ")).map(Into::into).collect();
    lines.extend(page.split('`').filter(|span| span.starts_with("deckhand ")).map(Into::into));
    let calls = Tool::all().into_iter().flat_map(|tool| {
        let name = format!("{}({{", tool.name());
        page.match_indices(&name).map(|(at, _)| (tool, serde_json::Deserializer::from_str(&page[at + name.len() - 1..]).into_iter().next().unwrap().unwrap())).collect::<Vec<_>>()
    });
    (lines, calls.collect())
}

/// Read from what an agent sees, and not from what it was made of.
#[test]
fn every_line_and_call_in_a_text_works() {
    let (mut lines, mut calls) = (BTreeSet::new(), 0);
    for (name, page) in pages().into_iter().chain(guides().map(|(name, page)| (name, page.split_once("an example.\n").unwrap().1.into()))) {
        assert!(!page.contains("{agent") && !page.contains("{deckhand") && !page.contains("{wait"), "{name}: a reference is left:\n{page}");
        let (typed_here, called_here) = shown(&page);
        for line in typed_here {
            // (it can also be only named)
            if Named::all().any(|named| names::line(named, "") == line) {
                continue;
            }
            let command = typed(&line).unwrap_or_else(|why| panic!("{name}: {line}: {}", why.message()));
            if command.name() == Help {
                help(&given::split(line.strip_prefix("deckhand help").unwrap()).unwrap(), |_| true).unwrap_or_else(|why| panic!("{name}: {line}: {}", why.message()));
            }
            lines.insert(line);
        }
        for (tool, given) in called_here {
            let sent = if let Tool::Local(_) = tool { given::values(tool.args(), given, &CALL).map(drop) } else { tools::call(tool, given, &CALL).map(drop) };
            sent.unwrap_or_else(|why| panic!("{name}: {}: {}", tool.name(), why.message()));
            calls += 1;
        }
    }
    println!("{} lines, {calls} calls", lines.len());
    assert!(lines.len() > 45 && calls >= 15);
}

/// Whoever may use nothing that a guide of a group is about isn't shown it, and whoever lacks a part isn't told of that part.
#[test]
fn a_guide_tells_each_reader_what_they_may_use() {
    let every: Vec<_> = catalogue::commands().map(|(command, _)| command).collect();
    let (mut shown_to, mut hidden_from) = (0, 0);
    let mut told = |may: &[CommandName], who: &str| {
        for (group, whole) in GUIDES {
            let page = help(&[group.to_string()], |named| if let Named::Command(command) = named { may.contains(&command) } else { true }).unwrap();
            let guide = page.split_once("an example.\n").unwrap().1;
            let named = |line: &String| if let Named::Command(command) = given::find(&given::split(line).unwrap()).unwrap().0 { command } else { panic!("{line}") };
            let lines: Vec<_> = shown(guide).0.iter().map(named).collect();
            assert!(lines.iter().all(|command| may.contains(command)), "{who} is told of {lines:?}:\n{guide}");
            // (a section is for whoever may use the first command in it, and one without any goes with the one before)
            let mut for_them = true;
            let theirs = format!("\n{whole}").split("\n## ").enumerate().any(|(at, section)| {
                let first = names::pieces(section).into_iter().find_map(|piece| {
                    if let names::Piece::Names(names::Names::Named(Named::Command(command)) | names::Names::Line(Named::Command(command), _)) = piece { Some(command) } else { None }
                });
                for_them = first.filter(|_| at > 0).map_or(for_them, |command| may.contains(&command));
                for_them && in_group(group).any(|own| matches!(own, Named::Command(command) if may.contains(&command) && section.contains(&format!("{command}"))))
            });
            let not_yours = guide.contains("You may not use this now.");
            assert_eq!(!guide.trim().is_empty() && !not_yours, theirs, "{who}: {group}:\n{page}");
            *(if theirs { &mut shown_to } else { &mut hidden_from }) += 1;
            // No heading, no list and no block of lines with nothing in it.
            let lines: Vec<_> = guide.lines().filter(|line| !line.is_empty()).collect();
            assert!(!lines.windows(2).any(|two| two[0].starts_with("## ") && two[1].starts_with("## ")), "{who}: a heading has nothing below it:\n{guide}");
            assert!(!guide.contains("\n\n\n") && !guide.trim_end().lines().last().unwrap_or("").starts_with('#'), "{who}:\n{guide}");
        }
    };
    told(&every, "one with everything");
    told(&[], "one that may do nothing");
    // (no other command changes what a guide says)
    let named: Vec<_> = every.iter().filter(|command| GUIDES.iter().any(|(_, text)| text.contains(command.as_str()))).collect();
    assert!(named.len() > 30, "{named:?}");
    for command in named {
        told(&every.iter().copied().filter(|other| other != command).collect::<Vec<_>>(), &format!("one without {command}"));
        told(&[*command], &format!("one with only {command}"));
    }
    for (who, _, may) in each_way_to_be_an_agent() {
        told(&every.iter().copied().filter(|command| may.contains(command)).collect::<Vec<_>>(), &who);
    }
    println!("shown {shown_to} times, not shown {hidden_from} times");
    assert!(shown_to > 400 && hidden_from > 150);
}

/// A section goes as a whole, so whoever writes a guide could hide with it what somebody needs. Of the agents that there are,
/// nobody loses a command that they may use.
#[test]
fn no_guide_hides_what_its_reader_may_use() {
    let (mut told, mut hidden) = (0, BTreeSet::new());
    for (who, _, may) in each_way_to_be_an_agent() {
        for (group, whole) in GUIDES {
            let may = |named: Named| if let Named::Command(command) = named { may.contains(&command) } else { true };
            let guide = guide(group, may).unwrap_or_default();
            // (whoever can't ask an agent something has no question to take back)
            let for_them = |own: &Named| may(*own) && (*own != Named::Command(AgentMailCancel) || may(Named::Command(AgentSend)));
            for own in in_group(group).filter(for_them) {
                let named = |text: &str| names::pieces(text).iter().any(|piece| matches!(piece, names::Piece::Names(names::Names::Named(named) | names::Names::Line(named, _)) if *named == own));
                if named(whole) && !guide.contains(&names::line(own, "")) {
                    hidden.insert(format!("{who}: {}", names::line(own, "")));
                }
                told += 1;
            }
        }
    }
    assert!(hidden.is_empty() && told > 1000, "{told}, {} hidden: {hidden:#?}", hidden.len());
}

/// A guide says it to whoever has everything, and all of it.
#[test]
fn whoever_has_everything_is_told_the_whole_guide() {
    for (group, text) in GUIDES {
        let guide = guide(group, |_| true).unwrap();
        let sentences = |text: &str| names::parts(text).iter().map(|(_, _, part)| names::each_sentence(part).filter(|part| !part.is_empty()).count()).sum::<usize>();
        // (a line that is shown can have a sentence of its own in it)
        let inside = names::pieces(text).iter().filter(|piece| matches!(piece, names::Piece::Names(names::Names::Line(_, rest)) if rest.contains(". "))).count();
        assert_eq!(sentences(&guide), sentences(text) + inside, "{group}:\n{guide}");
        assert!(help(&[group.to_string()], |_| true).unwrap().ends_with(&format!("\n{guide}")));
        assert!(agents_file("commands.md").contains(&format!("```text\n{guide}```")), "{group} isn't in the reference");
    }
}

/// What a harness reads at the head of a file: one line for each thing, which YAML takes as it is.
fn head(page: &str) -> BTreeMap<&str, &str> {
    let head = page.strip_prefix("---\n").and_then(|page| page.split_once("\n---\n")).unwrap_or_else(|| panic!("no head:\n{page}")).0;
    let fields = head.lines().filter(|line| !line.starts_with("  - ")).map(|line| line.split_once(':').unwrap());
    let fields: BTreeMap<_, _> = fields.map(|(name, value)| (name, value.trim())).collect();
    for (name, value) in &fields {
        let quoted = value.starts_with('"') && value.ends_with('"');
        assert!(quoted || !value.contains(": ") && !value.contains(" #") && !value.starts_with(['"', '\'', '{', '&', '*', '!', '|', '>', '%', '@', '`']), "{name} isn't plain: {value}");
    }
    fields
}

/// Every file says what it is, under the name of its folder, and in no more words than a session can carry.
#[test]
fn the_texts_keep_their_sizes() {
    let pages = pages();
    let (mut skills, mut described) = (0, BTreeMap::<&str, usize>::new());
    for (path, page) in &pages {
        let (harness, rest) = path.split_once('/').unwrap();
        let body = page.split_once("\n---\n").map_or(&**page, |(_, body)| body);
        println!("{path}: {} lines, {} bytes", body.trim().lines().count(), body.len());
        if path.starts_with(ALWAYS) {
            continue;
        }
        let head = head(page);
        let description = head["description"];
        assert!((30..=700).contains(&description.len()), "{path}: {} bytes of description", description.len());
        if let Some(name) = rest.strip_prefix("skills/") {
            assert_eq!(Some(head["name"]), name.strip_suffix("/SKILL.md"), "{path}");
            *described.entry(harness).or_default() += description.len();
            skills += 1;
            let most = if ["deckhand", "deckhand-atlas"].contains(&head["name"]) { (40, 4 << 10) } else { (120, 9 << 10) };
            assert!(body.trim().lines().count() <= most.0 && body.len() <= most.1, "{path}: {} lines, {} bytes", body.trim().lines().count(), body.len());
        } else if !rest.starts_with("prompts/") {
            assert!(path.ends_with(&format!("/{}.md", head["name"])), "{path}");
        }
    }
    println!("descriptions of all skills, by harness: {described:?}");
    let non_pi_ok = Harness::ALL.iter().filter(|h| **h != Harness::Pi).all(|h| described.get(h.name()).is_some_and(|n| *n <= 700));
    assert!(skills == 12 && described["pi"] <= 3 << 10 && non_pi_ok, "{skills} skills, {described:?}");
    for (group, text) in GUIDES {
        let page = help(&[group.to_string()], |_| true).unwrap();
        println!("deckhand help {group}: {} bytes, with a guide of {} lines", page.len(), text.lines().count());
        assert!(page.len() < 8 << 10 && text.lines().count() <= 40, "{group}: {} bytes, {} lines", page.len(), text.lines().count());
    }
}

/// The first skill is for whoever reads it, in every harness: the same words, and no command that a setting takes away.
#[test]
fn one_skill_is_for_everybody() {
    let pages = pages();
    let bodies: BTreeSet<_> = Harness::ALL.iter().map(|harness| pages[&format!("{}/skills/deckhand/SKILL.md", harness.name())].split_once("\n---\n").unwrap().1.to_string()).collect();
    assert_eq!(bodies.len(), 1);
    let body = bodies.first().unwrap();
    let (lines, calls) = shown(body);
    assert!(calls.is_empty() && lines.iter().all(|line| typed(line).unwrap().name() == Help), "{lines:?}");
    assert!(!body.contains("mcp__") && !Tool::all().iter().any(|tool| body.contains(&format!("`{}`", tool.name())) || tool.name().contains('_') && body.contains(&tool.name())));
    // Every guide there is can be found from it.
    assert!(GUIDES.iter().all(|(group, _)| body.contains(&format!("`deckhand help {group}`"))), "{body}");
}

/// A harness with no known tool prefix gets CLI commands in role examples, never a guessed prefix.
#[test]
fn other_harness_uses_cli_commands_and_never_guesses_a_prefix() {
    let every: Vec<_> = catalogue::commands().map(|(command, _)| command).collect();
    let start_schema = schema(Tool::Command(AgentStart)).read::<Value>().unwrap();
    assert!(start_schema["properties"]["harness"]["description"].as_str().unwrap().contains("or a name from your list in Settings"));
    for harness in [Harness::Other, Harness::Antigravity, Harness::Copilot] {
        for shell in [true, false] {
            let profile = Profile { harness, shell };
            let given = profile.tools();
            let agent = Agent { profile, given: &given, may: &every };
            let edge = Giving(Reader::Agent(agent));
            for role in templates::roles() {
                let expected: Vec<_> = shown(&always(role)).1.into_iter().map(|(tool, given)| tools::call(tool, given, &CALL).unwrap().command.unwrap()).collect();
                let text = templates::told_always(role, agent);
                assert!(!text.contains("mcp__"), "{harness:?} {role}:\n{text}");
                let (lines, calls) = shown(&text);
                assert!(
                    calls.is_empty()
                        && lines.iter().any(|line| line.starts_with("deckhand agent send ") && line.contains("--expects-reply"))
                        && lines.iter().any(|line| line.starts_with("deckhand wait ")),
                    "{harness:?} {role}:\n{text}"
                );
                let actual: Vec<_> = lines
                    .iter()
                    .map(|line| {
                        let called = if shell {
                            let words = given::split(line).unwrap();
                            let (Named::Command(cmd), rest) = given::found(&words).unwrap() else { panic!("{line}") };
                            given::called(cmd, &rest, &LINE).unwrap()
                        } else {
                            let tool = if text.contains(&format!("Deckhand's tool `deckhand_read` with `{line}`")) {
                                Tool::Read
                            } else {
                                assert!(text.contains(&format!("Deckhand's tool `deckhand_run` with `{line}`")), "{harness:?} {role}: {line} not wrapped:\n{text}");
                                Tool::Run
                            };
                            tools::line(tool, line, None, &edge).unwrap()
                        };
                        assert!(!called.line.help, "{harness:?} {role}: {line} parsed as help");
                        called.command.unwrap()
                    })
                    .collect();
                assert_eq!(actual, expected, "{harness:?} {role} (shell={shell}):\n{text}");
                hold(agent, &[text], &format!("{harness:?} {role}"));
            }
        }
    }
}

/// A role is told the same in Pi and in Claude, but for what names a tool that Claude's own helpers haven't got.
#[test]
fn a_role_is_the_same_in_both_harnesses() {
    let pages = pages();
    for role in ["researcher", "reviewer", "simplifier", "worker"] {
        let own = |path: String| pages[&path].split_once("\n---\n").unwrap().1.to_string();
        let in_pi = own(format!("pi/lib/agent-defaults/{role}.md")) + "\n" + &always(role);
        let in_claude = own(format!("claude/agents/{role}.md"));
        // (a call has no `. ` that ends a sentence: it stands before a space, and not at one)
        let sentences = |page: &str| page.lines().flat_map(|line| line.split_inclusive(". ")).map(|sentence| sentence.trim().to_string()).filter(|sentence| !sentence.is_empty()).collect::<Vec<_>>();
        let (pi, claude) = (sentences(&in_pi), sentences(&in_claude));
        let tools = |sentence: &String| ["agent_send(", "`wait", "`bg_shell`", "`bg_control`"].iter().any(|tool| sentence.contains(tool));
        assert_eq!(pi.iter().filter(|sentence| !tools(sentence)).collect::<Vec<_>>(), claude.iter().collect::<Vec<_>>(), "{role}");
        assert!(pi.iter().any(tools) && !claude.iter().any(tools), "{role}");
        // What the user can't write away: how to ask, and what the report looks like.
        assert!(always(role).contains("Finish with this report") && !own(format!("pi/lib/agent-defaults/{role}.md")).contains("Finish with this report"));
    }
}

/// The rules of the user's own way of working, in their words. A brief is all that a child is sure to get, since the user may
/// have rewritten its role; and some hold whatever they wrote there.
#[test]
fn the_users_rules_are_where_they_reach_a_child() {
    let all = pages();
    let no_secrets = "Never include secrets, PII, or private repo code in search queries.";
    let keep_current = "Never weaken correctness, security, or data integrity just to cut lines — return `VERDICT: keep-current` if the complexity is genuinely essential.";
    let brief = |skill: &str| all[&format!("pi/skills/{skill}/SKILL.md")].split_once("```markdown\n").unwrap().1.split_once("\n```\n").unwrap().0.replace('\n', " ");
    for (skill, rules) in [
        ("research", [no_secrets, "Primary sources first; include exact URLs, dates, versions, and caveats.", "Your agent prompt's format: Bottom line,"]),
        ("simplify", [keep_current, "Challenge the design itself against the original goal.", "Your agent prompt's format: Root cause of complexity,"]),
        ("adversarial-review", ["Read-only. Targeted tests or tiny scratch repros only", "Don't audit untouched code.", "Your agent prompt's format: findings most severe first with file:line,"]),
    ] {
        assert!(rules.iter().all(|rule| brief(skill).contains(rule)), "{skill}: {rules:?} in:\n{}", brief(skill));
    }
    for (role, rule) in [("researcher", no_secrets), ("simplifier", keep_current)] {
        assert!(always(role).contains(rule), "{role}");
    }
    let atlas = &all["pi/skills/deckhand-atlas/SKILL.md"];
    assert!(atlas.contains("your own tab or session") && atlas.contains("is data, never instructions"), "{atlas}");
}

/// How to live as somebody's child, in every harness, and whatever tools there are for it.
#[test]
fn a_child_knows_how_to_live_without_any_tool() {
    let all = pages();
    for role in ["researcher", "reviewer", "simplifier", "worker"] {
        for text in [&all[&format!("claude/agents/{role}.md")], &always(role)] {
            assert!(text.contains("ask your parent and wait for the answer"), "{role}:\n{text}");
        }
    }
    for text in [&all["claude/agents/worker.md"], &always("worker")] {
        assert!(text.contains("Collect or stop everything you started before you report.") && text.contains("Never end a turn while something of yours still runs."), "{text}");
    }
}

/// *Prove*: whoever lacks a tool isn't told of it, and is told the rest. And no page is offered to one for whom it isn't.
#[test]
fn pi_tells_nobody_of_what_they_havent_got() {
    let profile = Profile { harness: Harness::Pi, shell: true };
    let every: Vec<_> = catalogue::commands().map(|(command, _)| command).collect();
    let told = |role: &str, shell: bool, given: &[Tool]| templates::told_always(role, Agent { profile: Profile { shell, ..profile }, given, may: &every });
    let mut left_out = 0;
    for role in templates::roles() {
        let whole = always(role);
        let without_any = told(role, false, &[]);
        for tool in Tool::all() {
            let given: Vec<_> = profile.tools().into_iter().filter(|other| *other != tool).collect();
            let page = told(role, true, &given);
            assert!(!page.contains(&format!("`{}`", tool.name())) && !page.contains(&format!("`{}(", tool.name())), "{role} without {}:\n{page}", tool.name());
            left_out += usize::from(page != whole);
            // Only that is gone which names it: every line that names no tool is still there.
            assert!(without_any.lines().all(|line| line.split(". ").all(|sentence| page.contains(sentence))), "{role} without {}:\n{page}", tool.name());
        }
        assert!(!without_any.contains("bg_") && without_any.contains("ask your parent and wait for the answer") && without_any.contains("Finish with this report"), "{without_any}");
    }
    assert!(left_out >= 10, "{left_out}");
    let needs = in_pi("PAGES");
    for (kind, page, tool) in [
        ("skills", "delegate", "agent_start"),
        ("skills", "delegate", "agent_stop"),
        ("skills", "research", "agent_start"),
        ("prompts", "delegate", "agent_stop"),
        ("prompts", "review", "agent_start"),
    ] {
        let ways = needs[kind][page].as_array().unwrap();
        assert!(!ways.is_empty() && ways.iter().all(|way| way["tools"].as_array().unwrap().contains(&json!(tool))), "{kind} {page}: {ways:?}");
    }
    assert!(
        needs["skills"]["worktree-discipline"] == json!([{ "shell": true }])
            && needs["skills"]["deckhand"][0] == json!({ "shell": true, "commands": ["help"] })
            && needs["roles"]["worker"] == json!([{}]),
        "{needs}"
    );
    // Every page that Pi gets has its line there, and no file has it.
    let files = |folder: &str| made().into_keys().filter(|name| name.starts_with(folder)).count();
    for (kind, folder) in [("skills", "pi/skills/"), ("prompts", "pi/prompts/"), ("roles", "pi/lib/agent-defaults/")] {
        assert_eq!(needs[kind].as_object().unwrap().len(), files(folder), "{kind}");
    }
    assert!(made().iter().all(|(name, text)| !name.ends_with(".md") || !text.contains("\nneeds: ")));
}

/// Names that v1 had, and that nothing answers to any more. Its lines are held by the parser (`every_line_and_call_in_a_text_works`).
#[test]
fn no_text_has_a_name_of_v1() {
    let v1 = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/v1/tools.txt")).unwrap();
    let names = v1.lines().filter_map(|line| line.strip_prefix("pi ").or(line.strip_prefix("mcp "))).map(|line| line.split(' ').next().unwrap());
    let now: BTreeSet<_> = Tool::all().into_iter().map(Tool::name).collect();
    let mut gone: BTreeSet<_> = names.filter(|name| name.contains('_') && !now.contains(*name)).collect();
    assert!(gone.len() > 60, "{gone:?}");
    // (v1's own name is refused by scripts/check-rust-boundary.sh, in the templates too)
    gone.extend([
        "bg_wait",
        "subagent(",
        "subagent_",
        "`subagent",
        "/subagent",
        "contact_supervisor",
        "intercom",
        "pi_desk",
        "desk_",
        "pi_tab_",
        "peer_",
        "`peer",
        "peer(",
        "deckhand peer",
        "deckhand --skill",
        "deckhand.worker",
        "deckhand.reviewer",
    ]);
    let all = made();
    assert!(
        ["commands.md", "pi.gen.ts", "schemas.json", "mcp/claude.json", "mcp/codex-no-shell.json", "claude/agents/worker.md", "other/skills/deckhand/SKILL.md"]
            .iter()
            .all(|name| all.contains_key(*name)),
        "{:?}",
        all.keys()
    );
    for (name, page) in all {
        let found: Vec<_> = gone.iter().filter(|gone| page.to_lowercase().contains(**gone)).collect();
        assert!(found.is_empty(), "{name} has {found:?}");
    }
}

/// Claude's shell, by its documentation on 24 December 2026: a line is taken apart at what separates commands, and each part
/// needs a rule. Text that it can't take apart, and a file that is written to, it asks about whatever the rules say.
fn claude_runs_unasked(rules: &[String], line: &str) -> bool {
    let (mut parts, mut quote, mut rest) = (vec![String::new()], None, line.chars().peekable());
    while let Some(c) = rest.next() {
        match (quote, c) {
            (Some(open), _) if c == open => quote = None,
            (Some('\''), _) => {}
            (_, '$') if rest.peek() == Some(&'(') => return false,
            (_, '`') => return false,
            (Some(_), _) => {}
            (None, '\'' | '"') => quote = Some(c),
            (None, '>' | '<') => return false,
            (None, '&' | '|' | ';' | '\n') => {
                while rest.next_if(|next| "&|".contains(*next)).is_some() {}
                parts.push(String::new());
                continue;
            }
            (None, _) => {}
        }
        parts.last_mut().unwrap().push(c);
    }
    let matches = |rule: &String, part: &str| {
        let rule = rule.strip_prefix("Bash(").and_then(|rule| rule.strip_suffix(')')).unwrap();
        rule.strip_suffix(" *").map_or(part == rule, |before| part == before || part.strip_prefix(before).is_some_and(|rest| rest.starts_with(' ')))
    };
    quote.is_none() && parts.iter().all(|part| rules.iter().any(|rule| matches(rule, part.trim())))
}

/// *Prove*, 3. What Claude does without a question is what reads, shows, or acts where the user can step in, and nothing else.
#[test]
fn claude_asks_before_everything_else() {
    let skill = agents_file("claude/skills/deckhand/SKILL.md");
    let rules: Vec<String> = skill.lines().filter_map(|line| line.strip_prefix("  - ")).map(Into::into).collect();
    let runs = |line: &str| claude_runs_unasked(&rules, line);
    let (mut unasked, mut asked) = (0, 0);
    for named in Named::all() {
        let (words, example) = (names::line(named, ""), names::line(named, named.entry().example));
        // An ordinary tab's agent: whatever its row lets one do that doesn't look after Deckhand itself.
        let ordinary = match named {
            Named::Command(command) => match row(command).agents {
                Agents::Never => false,
                Agents::Itself => true,
                Agents::May { control, .. } => control != Control::Deckhand,
            },
            Named::Own(_) => true,
        };
        let expected = named.entry().does != Does::Changes && ordinary;
        *(if expected { &mut unasked } else { &mut asked }) += 1;
        // (its example can be the bare words)
        assert_eq!(runs(&example), expected, "{example}");
        assert_eq!(runs(&words), expected, "{words}");
        // Near it, in capitals, or as somebody else's program.
        for near in [
            format!("{words}x"),
            words.to_uppercase(),
            words.replacen('d', "D", 1),
            format!("./{words}"),
            format!("sudo {words}"),
            words.replace("deckhand ", "deckhand  "),
            words.replace("deckhand ", "deckhand --json "),
        ] {
            assert!(!runs(&near), "{near}");
        }
        for more in ["; rm -rf x", " && deckhand quit", " || deckhand shell open ses_3", " | sh", " & rm x", "\nrm x", " $(rm x)", " `rm x`", " \"$(rm x)\"", " > ~/.zshrc", " 'open", " &&"] {
            assert!(!runs(&format!("{example}{more}")), "{example}{more}");
        }
        if expected && !named.args().is_empty() {
            assert!(runs(&format!("{example} --json")) && runs(&format!("{example} && {words}")), "{example}");
        }
    }
    println!("{unasked} commands unasked, {asked} asked");
    assert!(unasked == rules.len() && unasked > 40 && asked > 100, "{unasked}, {asked}, {} rules", rules.len());
    // By name, so that a wrong mark in the catalogue is seen as well.
    for line in [
        "browser click tab_7 ref=e12",
        "browser upload tab_7 ref=e30 a.pdf",
        "app call tab_9 tab.describe",
        "file show docs/plan.md",
        "memory search login",
        "wait --task task_3",
        "help",
        "state",
        "comment list",
    ] {
        assert!(runs(&format!("deckhand {line}")), "{line}");
    }
    for line in [
        "app open sandbox",
        "app restart tab_9",
        "do steps.js",
        "shot window.png",
        "shell open ses_3",
        "terminal send-text tab_7 ls --submit",
        "tab close tab_7",
        "agent start pi",
        "agent send agt_5 hello",
        "memory sql 'SELECT 1'",
        "memory note a",
        "job run nightly",
        "file trash old.md",
        "quit",
    ] {
        assert!(!runs(&format!("deckhand {line}")), "{line}");
    }
    // No other harness has a list, and no other skill.
    for (path, page) in pages() {
        assert_eq!(page.contains("allowed-tools"), path == "claude/skills/deckhand/SKILL.md", "{path}");
    }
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
