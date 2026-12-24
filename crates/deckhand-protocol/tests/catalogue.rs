//! The catalogue is what the commands are, and a mistake in it is found.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    authority::{Is, Plugins, row},
    catalogue::{
        Arg, Does, Entry, Need, Offer, Own,
        given::{self, Named},
        mistake,
        tools::{self, DEFINITIONS_BYTES_MAX, Harness, Profile, TOOLS_MAX, Tool},
    },
    command::{
        CommandName::{self, *},
        agents::ImageData,
    },
    error::{ErrorCode, Then},
    r#gen::catalogue::{calls, check, definition, of_tools, problems},
    plugin::PluginCapability,
    settings::SettingName,
};
use serde_json::Value;

#[test]
fn the_catalogue_agrees_with_the_commands() {
    let found = problems();
    assert!(found.is_empty(), "{} problems:\n{}", found.len(), found.join("\n"));
}

#[test]
fn every_profile_keeps_its_budget() {
    let mut most = (0, 0);
    for profile in Profile::all() {
        let tools = profile.tools();
        let bytes: usize = tools.iter().map(|tool| definition(*tool).to_string().len()).sum();
        println!("{profile:?}: {} tools, {bytes} bytes", tools.len());
        most = (most.0.max(tools.len()), most.1.max(bytes));
    }
    assert!(most.0 <= TOOLS_MAX && most.1 <= DEFINITIONS_BYTES_MAX, "{most:?}");
    let pi: BTreeSet<_> = Profile { harness: Harness::Pi, shell: true }.tools().into_iter().map(Tool::name).collect();
    let nine = ["agent_reply", "agent_send", "agent_start", "agent_status", "agent_stop", "app_screenshot", "ask_user", "browser_screenshot", "wait"];
    assert_eq!(pi, nine.into_iter().chain(["bg_shell", "bg_control", "workflow"]).map(String::from).collect());
}

fn entry(command: CommandName) -> Entry {
    command.entry().unwrap()
}

/// Every kind of mistake, planted in an entry that has none.
#[test]
fn a_mistake_in_an_entry_is_found() {
    let click = entry(BrowserClick);
    assert_eq!(check(BrowserClick, &click), [""; 0]);
    let args = |change: &dyn Fn(&mut Vec<Arg>)| {
        let mut args = click.args.to_vec();
        change(&mut args);
        check(BrowserClick, &Entry { args: args.leak(), ..click })
    };
    let at = |name: &str| click.args.iter().position(|arg| arg.name == name).unwrap();
    // One more argument, made from one that is there.
    let more = |command: CommandName, from: &str, change: &dyn Fn(&mut Arg)| {
        let mut args = entry(command).args.to_vec();
        let mut new = *args.iter().find(|arg| arg.name == from).unwrap();
        change(&mut new);
        args.push(new);
        check(command, &Entry { args: args.leak(), ..entry(command) })
    };
    for (planted, found) in [
        ("no example", (check(BrowserClick, &Entry { example: "", ..click }), "its example doesn't work: `tab` is missing")),
        ("an example of another command", (check(BrowserClick, &Entry { example: "tab_7 --dy 5", ..click }), "There is no argument `dy`")),
        ("a second name for a tab", (args(&|args| args[at("tab")].name = "window"), "`window` is a TabId, which is called `tab` everywhere else")),
        ("a name that means something else", (args(&|args| args[at("button")].name = "session"), "`session` is a ")),
        ("a field that nobody can give", (args(&|args| args.retain(|arg| arg.name != "double")), "nobody can give `double`")),
        ("a field that isn't there", (args(&|args| args[at("double")].into = "twice"), "`double` goes to `twice`, which the command doesn't have")),
        ("a needed one that may be left out", (args(&|args| args[at("tab")].need = Need::May("the one in front")), "`tab` can't be left out")),
        ("one that may be left out, and it doesn't say so", (args(&|args| args[at("button")].need = Need::Must), "`button` can be left out")),
        ("words that the type hasn't", (args(&|args| args[at("button")].about = "`left`, `middle`, `right` or `thumb`"), "`button` can't be `thumb`, as it says")),
        ("a word that it doesn't say", (args(&|args| args[at("button")].about = "`left` or `right`"), "`button` can be `middle`, and doesn't say so")),
        ("nothing about what happens without it", (args(&|args| args[at("button")].need = Need::May("")), "it has to say what it is and what happens without it")),
        ("one of the CLI's own names", (args(&|args| args[at("button")].name = "json"), "the CLI has that name for itself")),
        ("the same name twice", (args(&|args| args[at("button")].name = "tab"), "it is there twice")),
        ("a second name for the same place", (more(AgentStart, "title", &|arg| arg.name = "label"), "`label` goes where `title` goes, so it is a second name for it")),
        (
            "two that exclude each other, and don't say so",
            (more(AgentStart, "reason", &|arg| (arg.name, arg.beside) = ("why_so", Some(("kind", "tab")))), "`place` and `why_so` exclude each other, and neither says so"),
        ),
        (
            "a list and its items, neither of which names the other",
            (more(LibraryToolActivate, "choices", &|arg| (arg.name, arg.about, arg.need) = ("several", "more", Need::May("one"))), "`tool` and `several` exclude each other, and neither says so"),
        ),
        (
            "a path that doesn't say from where",
            (more(FileShow, "path", &|arg| (arg.name, arg.about) = ("folder", "a folder")), "`folder` is from the folder of the `session` if there is one, and doesn't say so"),
        ),
    ] {
        assert!(found.0.iter().any(|problem| problem.contains(found.1)), "{planted}: {:?}", found.0);
    }
}

/// `setting.set` names the settings that the core lets agents set, and no other.
#[test]
fn the_settings_that_are_named_are_an_agents() {
    let name = entry(SettingSet).args[0];
    for setting in SettingName::ALL {
        let guarded = matches!(Is::setting(*setting), Is::Setting { guarded: true, .. });
        assert_eq!(name.about.contains(&format!("`{setting}`")), !guarded, "{setting}");
    }
}

/// What the compiler is asked of every command (`mistake`), with each answer.
#[test]
fn an_entry_that_contradicts_its_row_doesnt_compile() {
    let (click, trusted) = (entry(BrowserClick), row(PolicySet));
    assert_eq!(mistake(&row(BrowserClick), &Offer::Agents(click)), None);
    for (row, offer, why) in [
        (trusted, Offer::Agents(click), "no row lets an agent use it"),
        (trusted, Offer::Integration, "no row lets an agent use it"),
        (row(BrowserClick), Offer::Never, "agents may use it, so they get an entry"),
        (row(BrowserClick), Offer::Agents(Entry { budget: 0, ..click }), "an answer needs some room"),
        (row(FileTrash), Offer::Agents(click), "its row says that it changes something"),
        (row(ShellOpen), Offer::Agents(click), "its row says that it changes something"),
        // What reading may change is an agent's own, and nothing else is.
        (row(MemoryNote), Offer::Agents(entry(AgentInbox)), "its row says that it changes something"),
        (row(ProjectRename), Offer::Agents(entry(AgentInbox)), "its row says that it changes something"),
    ] {
        assert_eq!(mistake(&row, &offer), Some(why));
    }
}

#[test]
fn a_profile_with_a_mistake_is_found() {
    let pi = Profile { harness: Harness::Pi, shell: true }.tools();
    assert_eq!(of_tools("pi", &pi), [""; 0]);
    let with = |tool: Tool| of_tools("pi", &[&pi[..], &[tool]].concat()).join("\n");
    assert!(with(Tool::Command(BrowserClick)).contains("pi: 13 tools, and 12 are the most"));
    // One that is neither a command that agents have nor one of the harness's own.
    assert!(with(Tool::Command(PolicySet)).contains("policy_set: a tool is a command that agents may use, or one of the harness's own"));
    assert!(with(Tool::Command(PanelSet)).contains("panel_set: a tool is a command that agents may use"));
    let large = of_tools("pi", &[Tool::Command(AgentStart); TOOLS_MAX]).join("\n");
    assert!(large.contains("bytes of definitions, and 16384 are the most") && large.contains("two tools of one name"), "{large}");
}

/// Commands that v1 let a plugin use only with `run_process`, or that make Deckhand run a program in v1's source
/// (`changes_run`, `worktrees`, `login_env`, `usage_codex`, `jobs_run`, `services_run`, `skill_verify`, `pty`, `term`), and
/// that aren't marked: what runs then isn't of the caller's choice.
const STARTS_NOTHING_OF_THE_CALLERS: &[(&str, &[CommandName])] = &[
    ("git, with no hook and no program of the repository's", &[ProjectRescan, WorktreeList, WorktreeRemove, ChangesOpen, ChangesList, ChangesDiffFile]),
    (
        "a harness that the user installed, without flags of the caller's, and with no more rights than the caller",
        &[AgentStart, AgentResume, AgentRestart, AgentReload, SessionOpen, WorktreeSession, AtlasStart],
    ),
    ("the user's own login shell, which is asked for its environment", &[SetupRefreshShellEnv]),
    ("a harness that is asked for its limits", &[UsageRefresh]),
    ("it only ends or moves what is there", &[SessionClose, TabClose, TabMove, PaneClose, PaneResize, PaneEqualize, AgentStop, JobStop, JobPause, ServiceStop]),
    ("the app does it, and it runs already", &[AppCall]),
    ("Deckhand does it itself", &[MemoryRebuild]),
    ("a plugin does it, with what the user approved it for", &[PluginAction]),
    ("Finder shows the folder", &[FileRevealOutside]),
];

/// `deckhand_read` and `deckhand_run` go by the mark in a command's row. So none may lack it.
#[test]
fn a_command_that_can_start_a_program_is_marked() {
    let unmarked: BTreeSet<_> = STARTS_NOTHING_OF_THE_CALLERS.iter().flat_map(|(_, commands)| *commands).map(|command| command.as_str()).collect();
    let mut marked = 0;
    for command in CommandName::ALL.iter().filter(|command| command.entry().is_some()) {
        let (row, name) = (row(*command), command.as_str());
        marked += usize::from(row.can_start_programs());
        if row.can_start_programs() {
            assert!(!unmarked.contains(name), "{name} is marked");
        } else if row.plugins == Plugins::With(PluginCapability::RunProcess) {
            assert!(unmarked.contains(name), "{name} runs a process for a plugin. Mark it, or say what it starts");
        }
        // An agent gives no harness flags of its own, which would make it one.
        assert!(name != "agent.start" || entry(*command).args.iter().all(|arg| arg.into != "flags"));
    }
    println!("{marked} are marked");
    assert!(marked >= 13);
}

/// Whatever a refusal tells an agent to call, that agent can call. The rest it is told to ask the user for.
#[test]
fn a_next_step_is_one_its_reader_can_take() {
    let (mut named, mut asked) = (0, 0);
    // All that its harness can have, nothing at all, and all but one.
    let lists = |profile: Profile| {
        let all = profile.tools();
        let but_one = all.iter().map(|without| all.iter().filter(|tool| *tool != without).copied().collect()).collect::<Vec<Vec<Tool>>>();
        [all, vec![]].into_iter().chain(but_one)
    };
    for (code, profile, given) in ErrorCode::ALL.iter().flat_map(|code| Profile::all().flat_map(move |profile| lists(profile).map(move |given| (*code, profile, given)))) {
        let (step, text) = (code.next_step(), profile.next_step(code, &given));
        for tool in profile.tools() {
            assert!(given.contains(&tool) || !text.contains(&profile.shows(tool)), "{code}, {profile:?}: it wasn't given `{}`: {text}", tool.name());
        }
        assert!(!text.contains(['{', '}']), "{code}: {text}");
        for command in step.commands {
            // (as an agent takes it from there: the command after `deckhand`, or the tool)
            let line = format!("deckhand {}", command.words());
            let example = command.entry().map(|entry| format!("{line} {}", entry.example));
            let can = |tool| given.contains(&tool) && tools::line(tool, example.as_ref().unwrap(), Some("a text"), &Nowhere).is_ok();
            if text.contains(&format!("{line}`")) {
                let entry = command.entry().unwrap_or_else(|| panic!("{code}: agents don't have {command}: {text}"));
                let tool = if entry.does == Does::Reads && given.contains(&Tool::Read) { Tool::Read } else { Tool::Run };
                assert!(profile.shell || text.contains(&tool.name()) && can(tool), "{code}, {profile:?}: it can't do {command}: {text}");
                named += 1;
            } else if text.contains(&format!("{}`", command.tool_name())) {
                assert!(given.contains(&Tool::Command(*command)), "{code}, {profile:?}: it has no such tool: {text}");
                named += 1;
            } else {
                assert!(text.contains("Ask the user to "), "{code}, {profile:?}: {command} is lost: {text}");
                let native = command.entry().is_some_and(|entry| entry.native);
                let itself = if native { given.contains(&Tool::Command(*command)) } else { command.entry().is_some() && (profile.shell || can(Tool::Run) || can(Tool::Read)) };
                assert!(!itself, "{code}, {profile:?}: it could do {command} itself: {text}");
                asked += 1;
            }
            // (one that is the user's alone is no way on for an agent by itself)
            assert!(step.then == Then::AskUser || command.entry().is_some(), "{code}: agents don't have {command}");
        }
    }
    println!("{named} named, {asked} asked for");
    assert!(named > 300 && asked > 20);
}

/// What a harness has to let through (`tests/formal/smt/tool_calls.mjs` holds each of these against its schema), Deckhand
/// takes, and under another name of an argument as the same.
#[test]
fn every_call_that_is_shown_is_taken() {
    let shown: BTreeMap<String, Value> = serde_json::from_str(&calls()).unwrap();
    let (mut names, mut aliased) = (BTreeSet::new(), 0);
    for tool in Profile::all().flat_map(Profile::tools).filter(|tool| names.insert(tool.name())) {
        let mut taken = vec![];
        for call in shown[&tool.name()]["calls"].as_array().unwrap() {
            let given = given::named(tool.args(), serde_json::from_str(&call.to_string()).unwrap()).unwrap();
            let all = given.into_iter().map(|(name, value)| (name.to_string(), value.read::<Value>().unwrap()));
            let all: BTreeMap<_, _> = all.collect();
            let given = serde_json::from_value(serde_json::to_value(&all).unwrap());
            match tool {
                Tool::Command(command) => drop(given::command(command, given.unwrap(), &Nowhere).unwrap()),
                Tool::Read | Tool::Run => drop(tools::line(tool, all["command"].as_str().unwrap(), all.get("input").and_then(Value::as_str), &Nowhere).unwrap()),
                Tool::Local(_) => {}
            }
            aliased += usize::from(taken.contains(&all));
            taken.push(all);
        }
    }
    assert_eq!(names, shown.into_keys().collect());
    assert!(aliased >= 9, "{aliased}");
}

struct Nowhere;
impl given::Edge for Nowhere {
    fn whole(&self, path: &str) -> String {
        path.into()
    }
    fn input(&self) -> Result<String, String> {
        Ok("a text".into())
    }
    fn picture(&self, _: &str) -> Result<ImageData, String> {
        Err("there is none".into())
    }
    fn folder(&self, _: &str) -> Result<BTreeMap<String, String>, String> {
        Ok(BTreeMap::new())
    }
}

/// *Stop* and *Take over* are two things, and an agent goes on after them in two ways.
#[test]
fn stop_isnt_take_over() {
    let steps = [ErrorCode::Stopped, ErrorCode::UserHasControl].map(ErrorCode::next_step);
    assert!(steps.iter().all(|step| step.then == Then::AskUser) && steps[0].say != steps[1].say);
    assert!(steps[1].say.contains("hands it back") && !steps[0].say.contains("hands it back"));
    // Whatever can be refused for the one can be for the other.
    for command in CommandName::ALL.iter().filter(|command| command.entry().is_some()) {
        let errors = entry(*command).errors;
        assert_eq!(errors.contains(&ErrorCode::Stopped), errors.contains(&ErrorCode::UserHasControl), "{command}");
    }
}

/// `deckhand_read` changes nothing: no command that it takes has a row which says that something lasts, but for one, and
/// both the tool and that command say what it is.
#[test]
fn reading_changes_nothing_but_what_counts_as_read() {
    let reads = CommandName::ALL.iter().copied().filter(|command| command.entry().is_some_and(|entry| entry.does == Does::Reads));
    let lasting: Vec<_> = reads.filter(|command| row(*command).lasts()).collect();
    assert_eq!(lasting, [AgentInbox]);
    assert!([AgentInbox.about(), Tool::Read.about()].iter().all(|text| text.contains("counts as read")));
}

/// How many a list has, and how long an answer is, is said as the number that it is.
#[test]
fn numbers_are_said() {
    let mut lists = BTreeMap::new();
    for named in Named::all() {
        let budget = if let Named::Command(command) = named { entry(command).budget } else { 0 };
        for arg in named.args() {
            let (Need::May(says) | Need::OneOf(says) | Need::Usually(says)) = arg.need else { continue };
            assert!(
                !["as many as", "usual"].iter().any(|vague| says.contains(vague)) && (!says.contains("one answer") || says.contains(&format!("{} KB", budget >> 10))),
                "{}: `{}`: {says}",
                named.words(),
                arg.name
            );
            if arg.name == "limit" {
                lists.insert(named.words(), says);
            }
        }
    }
    let usual = [
        ("app events", "100"),
        ("browser console", "100"),
        ("browser network", "100"),
        ("file find", "100"),
        ("job runs", "10"),
        ("ledger list", "50"),
        ("memory search", "5"),
        ("memory sql", "50"),
        ("notice list", "20"),
        ("proposal list", "all of them"),
    ];
    assert_eq!(lists, usual.map(|(words, number)| (words.to_string(), number)).into());
}

/// `may` decides about every tool, the two that take a line included.
#[test]
fn a_tool_that_isnt_allowed_isnt_offered() {
    for profile in Profile::all() {
        assert_eq!(profile.offered(|_| false), []);
        assert_eq!(profile.offered(|_| true), profile.tools());
        for tool in profile.tools() {
            assert!(!profile.offered(|other| other != tool).contains(&tool));
        }
    }
    let live = Own::Shot.entry().args.iter().find(|arg| arg.name == "live").unwrap();
    assert!(live.about.contains("as far as you may see it"));
}

#[test]
fn a_command_is_named_as_the_harness_shows_it() {
    let may_say = |harness, shell, command| {
        let profile = Profile { harness, shell };
        profile.says(command, &profile.tools())
    };
    let says = |harness, shell, command| may_say(harness, shell, command).unwrap();
    assert_eq!(says(Harness::Pi, true, Wait), "`wait`");
    assert_eq!(says(Harness::Claude, true, Wait), "`mcp__plugin_deckhand_deckhand__wait`");
    assert_eq!(says(Harness::Codex, false, Wait), "`mcp__deckhand__wait`");
    assert_eq!(says(Harness::Copilot, true, AgentStart), "Deckhand's tool `agent_start`");
    assert_eq!(says(Harness::Claude, true, BrowserRead), "`deckhand browser read`");
    assert_eq!(says(Harness::Codex, false, BrowserRead), "`mcp__deckhand__deckhand_read` with `deckhand browser read`");
    assert_eq!(says(Harness::Codex, false, BrowserClick), "`mcp__deckhand__deckhand_run` with `deckhand browser click`");
    // What only the user can do isn't named as if the agent could.
    assert_eq!(may_say(Harness::Pi, true, MachineUpdate), None);
    // Nor what starts a program, to an agent whose shell is off.
    assert_eq!(says(Harness::Codex, true, AppRestart), "`deckhand app restart`");
    assert_eq!(may_say(Harness::Codex, false, AppRestart), None);
}
