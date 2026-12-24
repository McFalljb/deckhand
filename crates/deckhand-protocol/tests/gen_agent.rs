//! What agents are given, held on the files as they are written: one meaning in every spelling, the budgets kept, and no
//! name in a text that its reader can't use. `tests/formal/smt/tool_calls.mjs` holds the same files with a real validator.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
    sync::LazyLock,
};

use deckhand_protocol::{
    agent::Confinement,
    authority::{Asker, Effect, offers, row},
    caller::AgentRole,
    catalogue::{
        self, Does, Entry, GROUPS, Own, Takes,
        given::{self, Edge, Given, Named},
        help::{commands, help, list},
        mcp,
        names::{self, Reader},
        tools::{Agent, DEFINITIONS_BYTES_MAX, Harness, INSTRUCTIONS, Local, Profile, TOOLS_MAX, Tool},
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
            texts::{About, Kind, of_text},
        },
    },
    json::Json,
    policy::{AgentRights, Capability, Decision, Level, Policies, Policy, PolicyCapability, PolicyChange},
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
const CALL: Giving = Giving(Reader::Agent(Agent { profile: Profile { harness: Harness::Claude, shell: false }, given: &[], may: &[] }));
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

/// Agents of each role and level, with a shell and without one, by what the authority table lets them do. And one in an
/// ordinary tab whom the user keeps from the desk and from other agents.
fn each_agent() -> Vec<(String, bool, AgentRights)> {
    let mut all = vec![];
    for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(|level| (*role, *level))) {
        let mut denied = Policies::new(Policy::preset(level));
        for capability in [Capability::Workspace, Capability::Agents] {
            denied.change(None, PolicyChange::Capability(PolicyCapability { role, capability, decision: Decision::Deny })).unwrap();
        }
        for (what, policies) in [("", Policies::new(Policy::preset(level))), (", kept from the desk", denied)] {
            all.extend([true, false].iter().filter_map(|shell| Some((format!("{role:?} on {level:?}{what}"), *shell, policies.rights(None, role, Confinement::None, *shell)?))));
        }
    }
    all
}

/// Every name in what an agent is told is one of a tool that it has or of a command that it may use, spelled as its
/// harness has it, and nothing is left of a reference. How many there are.
fn hold(agent: Agent<'_>, texts: &[String], who: &str) -> usize {
    let mut named = 0;
    let shown: BTreeSet<_> = agent.given.iter().map(|tool| agent.profile.shows(*tool).split('`').nth(1).unwrap().to_string()).collect();
    let prefix = agent.profile.harness.prefix().unwrap_or("");
    for text in texts {
        assert!(!["{agent", "{--", "{deckhand", "{wait"].iter().any(|reference| text.contains(reference)), "{text}");
        for word in text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_') {
            // (`wait` is a word like any other, but between backticks)
            let is_tool = word.starts_with("mcp__") || word.contains('_') && Tool::all().iter().any(|tool| word == tool.name() || word == format!("{prefix}{}", tool.name()));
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
    let (mut named, mut agents, agents_there) = (0, 0, each_agent());
    let every: Vec<_> = catalogue::commands().map(|(command, _)| command).collect();
    let mut told = |profile: Profile, given: &[Tool], may: &[CommandName], who: &str| {
        let agent = Agent { profile, given, may };
        named += hold(agent, &all_told(agent), &format!("{who}, {profile:?}"));
        agents += 1;
    };
    for profile in Profile::all() {
        let tools = profile.tools();
        told(profile, &tools, &every, "one with everything");
        told(profile, &tools, &[Help, AgentInbox, ActionItemSet], "one that may do nothing");
        for tool in &tools {
            told(profile, &profile.offered(|other| other != *tool), &every, &format!("one without {}", tool.name()));
            told(profile, &profile.offered(|other| other == *tool), &every, &format!("one with only {}", tool.name()));
        }
        for (who, _, rights) in agents_there.iter().filter(|(_, shell, _)| *shell == profile.shell) {
            let may: Vec<_> = every.iter().filter(|command| offers(Asker::Agent(rights), **command)).copied().collect();
            // (Deckhand's own helpers and read-only jobs don't get the two that take a line)
            for lines in [true, false] {
                let offered = profile.offered(|tool| if let Tool::Command(command) = tool { may.contains(&command) } else { lines || !matches!(tool, Tool::Read | Tool::Run) });
                told(profile, &offered, &may, who);
            }
        }
    }
    println!("{agents} agents, {named} names");
    assert!(agents > 400 && named > 10_000);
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
        ("What {bg_shell} started.", Is(Tool::Local(Local::Workflow)), Kind::Is, "not everybody who reads it has `bg_shell`"),
        ("As {app.list} has it.", click, Kind::Arg, "not everybody who reads it has `app list`"),
        ("As in {deckhand browser.read tab_7}.", click, Kind::Arg, "`browser read` is another command, so say it in a sentence of its own"),
        // And an argument's text no tool at all, since each harness has another name for one.
        ("What {bg_shell} started.", bg_control, Kind::Arg, "not everybody who reads it has `bg_shell`"),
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

/// What an agent has to know before it plays with an app. Which facts, and not in which words.
#[test]
fn the_page_of_app_input_has_what_it_takes() {
    let page = |words: &str| help(&given::split(words).unwrap(), |_| true).unwrap();
    let input = page("app input");
    for fact in ["logical pixels", "top left", "`move` (`x`, `y`)", "`scroll` (`dx`, `dy`, `x`, `y`)", "`enter`", "`left_shift`", "`down` or `up`", "release"] {
        assert!(input.contains(fact), "{fact} isn't in:\n{input}");
    }
    assert!(page("app screenshot").contains("ended") && page("app screenshot").contains("last frame"));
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
    // And no page sends anybody to what isn't theirs.
    let page = |may: bool| help(&["agent".into(), "send".into()], |named| may || named != Named::Command(Wait)).unwrap();
    assert!(page(true).contains("With `--expects-reply`, give the id that you get back to `deckhand wait`.") && !page(false).contains("deckhand wait") && page(false).contains("--expects-reply"));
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
