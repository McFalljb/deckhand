//! The catalogue is what the commands are, and a mistake in it is found.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_protocol::{
    authority::{Is, Plugins, row},
    catalogue::{
        Arg, EVERYWHERE, Entry, Need, Offer, mistake, offer,
        tools::{DEFINITIONS_BYTES_MAX, Harness, Profile, TOOLS_MAX, Tool},
    },
    command::CommandName::{self, *},
    error::{ErrorCode, Then},
    r#gen::catalogue::{check, definition, of_tools, problems},
    plugin::PluginCapability,
    settings::SettingName,
};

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

/// Every refusal says what an agent can do about it, with commands that it has.
#[test]
fn a_next_step_is_one_an_agent_can_take() {
    let of_entries = CommandName::ALL.iter().filter_map(|command| command.entry()).flat_map(|entry| entry.errors);
    let codes: BTreeMap<_, ErrorCode> = EVERYWHERE.iter().chain(of_entries).map(|code| (code.as_str(), *code)).collect();
    println!("{} codes", codes.len());
    for (name, code) in codes {
        let step = code.next_step();
        for command in step.commands {
            // (what the user has to do is told, and not named as if the agent had it)
            assert!(step.then == Then::AskUser || matches!(offer(*command), Offer::Agents(_)), "{name}: agents don't have {command}");
        }
        for profile in Profile::all() {
            let text = step.text(|command| profile.says(command));
            assert!(!text.is_empty() && !text.contains('{'), "{name}: {text}");
        }
    }
}

#[test]
fn a_command_is_named_as_the_harness_shows_it() {
    let says = |harness, shell, command| Profile { harness, shell }.says(command);
    assert_eq!(says(Harness::Pi, true, Wait), "`wait`");
    assert_eq!(says(Harness::Claude, true, Wait), "`mcp__plugin_deckhand_deckhand__wait`");
    assert_eq!(says(Harness::Codex, false, Wait), "`mcp__deckhand__wait`");
    assert_eq!(says(Harness::Copilot, true, AgentStart), "Deckhand's tool `agent_start`");
    assert_eq!(says(Harness::Claude, true, BrowserRead), "`deckhand browser read`");
    assert_eq!(says(Harness::Codex, false, BrowserRead), "`mcp__deckhand__deckhand_read` with `deckhand browser read`");
    assert_eq!(says(Harness::Codex, false, BrowserClick), "`mcp__deckhand__deckhand_run` with `deckhand browser click`");
    // What only the user can do isn't named as if the agent could.
    assert_eq!(says(Harness::Pi, true, MachineUpdate), "“Update Deckhand on a paired machine”");
}
