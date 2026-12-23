//! What v1 let each caller do, against what v2 lets them: `tests/authority/matrix.golden` is v1's own list of every
//! command and caller. Each difference is named here with its reason, so none comes about by itself.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use deckhand_protocol::{
    agent::Confinement,
    authority::{
        About, Asker, Is, Plugins, Target, Verdict, decide, row,
        v1::{Class, Mode, Settings, Who},
    },
    caller::AgentRole,
    command::CommandName,
    plugin::PluginCapability,
    policy::{AgentRights, Decision, Level, Policy, Reach},
};

fn read(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join(path);
    fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

/// v1's callers that v2 has, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Who1 {
    Here,
    Browser,
    Elsewhere,
    Atlas,
    /// Atlas, about something on another machine.
    AtlasAway,
    Job,
    JobAway,
    Tab,
    TabAway,
    Script,
    ScriptAway,
    Content,
    Plugin,
    PluginAway,
}
use Who1::*;
const EVERYBODY: [Who1; 14] = [Here, Browser, Elsewhere, Atlas, AtlasAway, Job, JobAway, Tab, TabAway, Script, ScriptAway, Content, Plugin, PluginAway];

struct V1 {
    may: BTreeMap<String, BTreeSet<Who1>>,
    class: BTreeMap<String, Class>,
    /// v2's commands, with v1's that each stands for.
    of: BTreeMap<CommandName, Vec<String>>,
    /// The capability a plugin needed. None: any would do.
    plugin: BTreeMap<String, Option<PluginCapability>>,
}

fn v1() -> V1 {
    const JOBS: &[&str] = &[
        "job_create",
        "job_save",
        "job_delete",
        "job_set_enabled",
        "job_owner_reassign",
        "job_run_now",
        "job_stop",
        "jobs_pause",
        "jobs_resume",
        "job_mark_read",
        "job_follow_up",
        "job_sheet",
        "set_pi_path",
        "set_job_limits",
    ];
    let (mut may, mut plugin) = (BTreeMap::new(), BTreeMap::new());
    let mut columns: Vec<String> = vec![];
    for line in read("../../tests/authority/matrix.golden").lines() {
        if let Some(head) = line.strip_prefix("# command ") {
            columns = head.split_whitespace().map(String::from).collect();
            continue;
        }
        let mut words = line.split_whitespace();
        let Some(command) = words.next().filter(|word| !word.starts_with('#')) else { continue };
        let cells: BTreeMap<&str, &str> = columns.iter().map(String::as_str).zip(words).collect();
        let yes = |column: &str| cells.get(column) == Some(&"Y");
        // (the rows about reach have other columns, and a command's arguments in the name)
        if !cells.contains_key("ui") {
            continue;
        }
        let who = cells["who"];
        let job = yes("job") || (yes("ctl") && !cells.contains_key("job") && who != "user_control" && !JOBS.contains(&command) && !command.starts_with("peer_"));
        let cells = [
            (Here, yes("ui")),
            (Browser, yes("web")),
            (Elsewhere, yes("hub")),
            (Atlas, yes("ctl") || yes("atlas")),
            (AtlasAway, yes("ctlhub")),
            (Job, job),
            // (a job's commands went out as Atlas's did)
            (JobAway, job && yes("ctlhub")),
            (Tab, yes("panel") || yes("claude")),
            (Script, yes("script")),
            (Content, yes("app") || yes("host")),
            (Plugin, cells["mod"] != "."),
        ];
        may.insert(command.to_string(), cells.iter().filter(|(_, yes)| *yes).map(|(who, _)| *who).collect::<BTreeSet<_>>());
        let words = cells_of_plugin(line);
        if words != "." {
            let one = serde_json::from_value(serde_json::json!(if words == "harness_overlay" { "harness_rules" } else { words })).ok();
            assert!(one.is_some() || words.contains('+'), "{words}");
            plugin.insert(command.to_string(), one);
        }
    }
    // Asked of v1 with arguments, further down in the same file.
    for command in ["memory_search", "memory_sessions", "memory_query", "memory_describe"] {
        may.insert(command.into(), [Here, Browser, Elsewhere, Atlas, AtlasAway, Job, JobAway, Tab, Script].into());
    }
    may.get_mut("memory_search").unwrap().insert(Plugin);
    plugin.insert("memory_search".into(), Some(PluginCapability::ReadState));

    let confirms = read("tests/v1/confirms.txt");
    let class = confirms.lines().filter(|line| !line.starts_with('#')).map(|line| {
        let (command, class) = line.split_once(' ').unwrap();
        // (v1 has an underscore in the name of a class, and so have these)
        (command.to_string(), serde_json::from_value(serde_json::json!(class)).unwrap_or_else(|_| panic!("{class}")))
    });
    let mut of: BTreeMap<CommandName, Vec<String>> = BTreeMap::new();
    let field = |line: &str, name: &str| Some(line.split_once(&format!("{name} = \""))?.1.split_once('"')?.0.to_string());
    for line in read("../../docs/plans/rust-core-parity.toml").lines() {
        let Some(id) = field(line, " id").and_then(|id| id.strip_prefix("command:").map(String::from)) else { continue };
        let now = field(line, "v2").or_else(|| field(line, "into")).unwrap_or_default();
        let named = now.split([',', ' ', ';']).filter_map(|word| CommandName::from_name(word.trim_matches(|c: char| !c.is_ascii_alphanumeric())));
        named.for_each(|name| of.entry(name).or_default().push(id.clone()));
    }
    of.entry(CommandName::AgentDismissBanner).or_default().push("claude_status_dismiss".into());
    V1 { may, class: class.collect(), of, plugin }
}
fn cells_of_plugin(line: &str) -> &str {
    line.split_whitespace().last().unwrap()
}

/// About the most ordinary thing of its kind.
fn target(command: CommandName, at: Reach, started: bool) -> Target {
    let is = match row(command).about {
        About::Itself => Is::Itself,
        About::Deckhand => Is::Deckhand,
        About::Thing => Is::Thing { started, taken_over: false },
        About::Shared => Is::Shared,
        About::LibraryItem => Is::LibraryItem { granted: false },
        About::Agent => Is::Agent { started, taken_over: false, muted: false, other_account: false, atlas: false },
        About::NewAgent => Is::NewAgent { beside: true },
        About::Job => Is::Job,
        About::JobText => Is::JobText { beyond_author: false },
        About::App => Is::App { listed: true },
        About::Setting => Is::Setting { guarded: false, window: false },
        About::Extent => Is::Extent { wide: false },
    };
    Target::new(at, is)
}

fn rights(policy: &Policy, role: AgentRole) -> AgentRights {
    policy.rights(role, Confinement::None, true).unwrap()
}

fn asks(who: Who1, policy: &Policy, command: CommandName, started: bool) -> Verdict {
    let here = target(command, Reach::OwnSession, started);
    let there = target(command, Reach::PairedMachines, started);
    let agent = |role, target: &Target| decide(Asker::Agent(&rights(policy, role)), command, target);
    match who {
        Here => decide(Asker::UserHere, command, &here),
        Browser => decide(Asker::UserInBrowser, command, &here),
        Elsewhere => decide(Asker::UserElsewhere, command, &here),
        Atlas => agent(AgentRole::Atlas, &here),
        AtlasAway => agent(AgentRole::Atlas, &there),
        Job => agent(AgentRole::Job, &here),
        JobAway => agent(AgentRole::Job, &there),
        Tab => agent(AgentRole::TabAgent, &here),
        TabAway => agent(AgentRole::TabAgent, &there),
        Script => decide(Asker::Script(&policy.scripts), command, &here),
        ScriptAway => decide(Asker::Script(&policy.scripts), command, &there),
        PluginAway => decide(Asker::Plugin(PluginCapability::ALL), command, &there),
        Content => decide(Asker::Content, command, &here),
        Plugin => decide(Asker::Plugin(PluginCapability::ALL), command, &here),
    }
}

/// The most v1 let anybody do with this command: what its handlers decided on top of the matrix, too.
fn before(v1: &V1, old: &str, who: Who1, settings: &Settings) -> Decision {
    let user = matches!(who, Here | Browser | Elsewhere);
    // machine_route.odin: on another machine only the user and what Deckhand itself started for them.
    if matches!(who, TabAway | ScriptAway | PluginAway) {
        return Decision::Deny;
    }
    if !v1.may.get(old).is_some_and(|may| may.contains(&who)) {
        return Decision::Deny;
    }
    let unless_strict = |dial| if dial == Level::Strict { Decision::Deny } else { Decision::Allow };
    let level = match old {
        // customization.odin: customization_caller_may_mutate, customization_gate_or_queue
        "skill_set_scope" | "skill_trust_assets" | "skills_trust_all" | "skill_adopt" | "skills_adopt_all" | "instructions_set" | "instructions_adopt" => match who {
            Here => Decision::Allow,
            Browser | Elsewhere | AtlasAway => Decision::Deny,
            _ if settings.atlas_skills == Level::Free => Decision::Allow,
            _ => Decision::Ask,
        },
        // worktrees.odin and dry_dock.odin: asked for in a browser, and agreed to at the window
        "worktree_cleanup" | "dry_dock_create" | "dry_dock_add_resource" | "dry_dock_remove_resource" | "dry_dock_recipe_save" | "dry_dock_recipe_delete" if who == Browser => Decision::Ask,
        _ if user => Decision::Allow,
        "worktree_cleanup" if !matches!(who, Atlas) => Decision::Deny,
        // harness_overlay.odin: apply_harness_overlay_set, apply_harness_overlay_remove
        "harness_overlay_set" | "harness_overlay_remove" if who != Plugin => Decision::Deny,
        // skills.odin and memory_tree.odin: a write on Strict
        "skill_write" => unless_strict(settings.atlas_skills),
        "memory_note" | "memory_write" | "remember" => unless_strict(settings.atlas_memory),
        // peer_mail.odin: Awaiting_Approval
        "peer_send" | "peer_ask" if settings.level == Level::Strict => Decision::Ask,
        // claude_reload.odin and reload.odin: force_ask
        "claude_restart_changed" => Decision::Ask,
        "pi_reload_all" if matches!(who, Atlas | AtlasAway | Job | JobAway) => Decision::Ask,
        _ => Decision::Allow,
    };
    // dead_tab.odin asks for these two, and the command table doesn't say so.
    let class = if matches!(old, "pi_restart" | "claude_restart") { Some(Class::SessionRestart) } else { v1.class.get(old).copied() };
    let mode = |who: Who, class: Class| if settings.confirm[who as usize][class as usize] == Mode::Ask { Decision::Ask } else { Decision::Allow };
    let asks = match (class, who) {
        (None, _) | (_, Here | Browser | Elsewhere) => Decision::Allow,
        (Some(Class::Delete), Job | JobAway) => Decision::Deny,
        (Some(class), Atlas | AtlasAway | Job | JobAway) => mode(Who::Control, class),
        (Some(class), Tab | TabAway) => mode(Who::Panel, class),
        (Some(class), Script | ScriptAway) => mode(Who::Script, class),
        (Some(_), Plugin | PluginAway | Content) => Decision::Ask,
    };
    // Nobody is there to answer for a job.
    match level.min(asks) {
        Decision::Ask if matches!(who, Job | JobAway) => Decision::Deny,
        all => all,
    }
}

fn now(verdict: &Verdict) -> Decision {
    match verdict {
        Verdict::Allow | Verdict::Granted => Decision::Allow,
        Verdict::Ask => Decision::Ask,
        Verdict::Refuse(_) => Decision::Deny,
    }
}

/// Every setting v1 could have for these: all levels and dials, each with every table that is one mode all over
/// (a command only ever looks at one cell of it), and each level's own table with every single cell changed.
fn all_settings() -> Vec<Settings> {
    let mut all = vec![];
    for (level, mods) in pairs() {
        for (atlas_memory, atlas_skills) in pairs() {
            all.extend(Mode::ALL.iter().map(|mode| Settings { level, mods, atlas_memory, atlas_skills, confirm: [[*mode; Class::ALL.len()]; Who::ALL.len()] }));
        }
    }
    for level in Level::ALL {
        let own = Settings::level(*level);
        all.push(own.clone());
        for (who, class) in Who::ALL.iter().flat_map(|who| Class::ALL.iter().map(move |class| (*who, *class))) {
            for mode in Mode::ALL {
                let mut changed = own.clone();
                changed.confirm[who as usize][class as usize] = *mode;
                all.push(changed);
            }
        }
    }
    all
}
fn pairs() -> Vec<(Level, Level)> {
    Level::ALL.iter().flat_map(|one| Level::ALL.iter().map(move |other| (*one, *other))).collect()
}

/// Every difference, with its reason. `more`: v1 refused or asked. `less`: v1 allowed it, as it came. `part`: one
/// command now does what several did, and v1 refused or asked for some of them. `new`: v1 had nothing like it.
const NAMED: &[(&str, &[Who1], &str, &str)] = &[
    // ---- more, for others than the user
    (
        "more",
        &[Atlas, Job],
        "agent.report panel.set panel.remove action_item.set comment.take",
        "§3.14 A, E: every agent reports for itself, whatever its harness. In v1 only a tab's bridge had a name of its own",
    ),
    ("more", &[Job], "agent.list agent.reply agent.inbox agent.mail_cancel", "§3.14 C: a job's agent has an id, and so an inbox. The nine tools are for every agent"),
    ("more", &[AtlasAway, JobAway], "agent.list", "§3.13: the reach PairedMachines covers other agents"),
    ("more", &[Tab, Job], "memory.forget", "§3.16 A, C: an agent may remove notes of its own project"),
    ("more", &[Tab], "confirm.cancel", "§1, 4: a caller may end what it asked for. Only its own questions"),
    ("more", &[Atlas, Job, Tab, Script, Plugin], "request.cancel", "§1, 4: the same, for a request. v1 did it when the connection closed"),
    // ---- more, for the user
    ("more", &[Elsewhere], "service.list service.logs service.start service.stop service.restart service.save plugin.approve", "§3.11, D10: from the window of a paired machine"),
    ("more", &[Here, Browser, Elsewhere], "agent.list agent.dismiss_banner request.cancel", "the user reads and closes what is theirs"),
    ("more", &[Here], "holder.restart", "§3.4: the user may end the holder; v1 did it when it had to"),
    // ---- new
    ("new", &[Here, Browser, Elsewhere, Atlas, Job, Tab, Script, Plugin], "request.outcome", "§3.4: what became of one's own request"),
    ("new", &[Atlas, Job, Tab], "ask_user", "§3.14 C"),
    ("new", &[Here, Atlas, Job, Tab], "memory.pin", "§3.16 B: asks, except on Free"),
    ("new", &[Here, Browser, Elsewhere], "ask.answer confirm.accept doc.image", "the user's answers, and #633"),
    // ---- one command for several
    (
        "part",
        &[Tab, Plugin],
        "agent.start",
        "§3.7: v1's pi_tab_open, which a tab's agent had, and new_chat, which it hadn't. What it starts gets at most its own rights, and it can't start one farther than it reaches",
    ),
    // ---- the same, for the user
    ("part", &[Here, Browser, Elsewhere], "agent.send wait comment.add agent.held", "§3.7: the user had the one of v1's commands, and the other was an agent's mail or the core's own step"),
    ("part", &[Here], "agent.install", "§3.7: as v1's install_agy, for every harness"),
    ("part", &[Browser, Elsewhere], "memory.note", "§3.16 A: remember and memory_write, which they had, and memory_note, which they hadn't. It is one note"),
    ("part", &[Browser, Elsewhere], "setting.set", "§3.7: v1's set_notifications and set_notify were the window's, and still are: `Setting { window }`"),
    ("part", &[Elsewhere], "agent.restart file.reveal memory.search", "§3.7, §3.16 A: v1 let another machine do it by one of its commands, and not by the other"),
    ("part", &[Tab], "tab.close", "§3.7: app_close, for the app tabs it opened itself. Others take more control"),
    ("part", &[Atlas, AtlasAway, JobAway, Job, Tab, Script, Plugin], "agent.send", "§3.7: peer_send, pi_tab_send and pi_prompt. On Strict each asks"),
    ("part", &[Job, Tab, Script, Plugin], "wait", "§3.7: peer_wait and the waits for one's own agents"),
    ("part", &[AtlasAway, JobAway, Job, Script, Plugin], "agent.restart", "§3.7: pi_restart, with restart_session and its likes, which only Atlas had. Each asks as pi_restart did"),
    ("part", &[Atlas], "agent.configure", "§3.7: the flags and the account stay the user's: `Setting { guarded }`"),
    ("part", &[Atlas, AtlasAway, JobAway, Job, Script, Plugin], "setting.set", "§3.7: how things look. The others are `guarded`"),
    ("part", &[Atlas, AtlasAway, JobAway, Job, Script, Plugin], "plugin.action", "§3.10 B: it runs as the plugin, whoever asks"),
    ("part", &[AtlasAway, JobAway, Job, Script], "file.reveal", "§3.7: reveal and reveal_in_finder"),
    ("part", &[AtlasAway, JobAway, Job, Tab, Script, Plugin], "memory.search", "§3.16 A: a list without words is a search, too. What is found depends on the caller, as in v1"),
    ("part", &[Plugin], "memory.open doc.save doc.reload doc.keep", "§3.7: v1 had an older and a newer command for each, and plugins had the older"),
    // ---- less
    ("less", &[Atlas], "service.save", "§3.13: approving a service is the trust root's"),
    ("less", &[Atlas], "memory.lock", "§3.16 C: what is locked is the user's"),
    ("less", &[Browser, Elsewhere], "update.install", "§3.13: updating Deckhand is the trust root's"),
    ("less", &[Browser, Elsewhere], "agent.move", "§3.7: from the machine it leaves. The other core's part isn't a command"),
    ("less", &[AtlasAway, Job, JobAway, Tab, Script, Browser, Elsewhere], "memory.sql", "§3.16 A: for the user and Atlas"),
    ("less", &[AtlasAway, JobAway, Script], "memory.note", "§3.16 C: neither a script nor an agent of another machine changes notes"),
    ("less", &[AtlasAway, JobAway], "help wait confirm.cancel", "an agent asks these of its own machine, about whatever machine"),
    ("less", &[Atlas, AtlasAway, JobAway, Job, Script], "doc.save", "§3.7: doc_save asked outside the agent's own project, and the older save_file didn't"),
    ("less", &[Here, Script], "agent.report", "§3.14 A: only the agent's own integration knows. v1's own tests used it"),
    ("less", &[Script], "comment.take", "the same"),
    ("less", &[Browser, Elsewhere], "agent.rule_set agent.rule_remove", "v1's handler refused them, too (apply_harness_overlay_set)"),
    ("less", &[Atlas, AtlasAway, JobAway, Browser, Elsewhere, Job, Script, Tab], "plugin.report_error", "§3.10 B: a plugin's own"),
    (
        "less",
        &[Here, Browser, Elsewhere, Atlas, AtlasAway, JobAway, Job, Tab, Script],
        "plugin.bar_set plugin.bar_remove plugin.style_set plugin.style_clear plugin.register_action plugin.prompt plugin.exec plugin.exec_status plugin.exec_cancel plugin.store",
        "§3.10 B, C: a plugin's own, by its token",
    ),
];

#[test]
fn every_difference_from_v1_is_named() {
    let v1 = v1();
    assert!(v1.may.len() > 450 && v1.class.len() > 60 && v1.of.len() > 330, "{} {} {}", v1.may.len(), v1.class.len(), v1.of.len());
    assert!(NAMED.iter().all(|(.., why)| why.len() > 7));
    let named: BTreeSet<String> =
        NAMED.iter().flat_map(|(word, who, commands, _)| commands.split_whitespace().flat_map(move |command| who.iter().map(move |who| format!("{word} {who:?} {command}")))).collect();
    let mut found = BTreeSet::new();
    let usual = Settings::level(Level::Balanced);
    for settings in all_settings() {
        let policy = settings.policy();
        for command in CommandName::ALL {
            let olds = v1.of.get(command).map_or(&[][..], Vec::as_slice);
            for who in EVERYBODY {
                let now = now(&asks(who, &policy, *command, true));
                let olds: Vec<Decision> = olds.iter().map(|old| before(&v1, old, who, &settings)).collect();
                let most = olds.iter().max().copied().unwrap_or(Decision::Deny);
                let least = olds.iter().min().copied().unwrap_or(Decision::Deny);
                let word = if olds.is_empty() {
                    if now > Decision::Deny { "new" } else { continue }
                } else if now > most {
                    "more"
                } else if now > least {
                    // v1 had several commands for it, and not each was for this caller.
                    "part"
                } else if now < most && settings == usual {
                    "less"
                } else {
                    continue;
                };
                found.insert(format!("{word} {who:?} {command}"));
            }
        }
    }
    let unnamed: Vec<_> = found.difference(&named).map(String::as_str).collect();
    let gone: Vec<_> = named.difference(&found).map(String::as_str).collect();
    assert!(unnamed.is_empty() && gone.is_empty(), "not named:\n{}\nnamed, and not there:\n{}", unnamed.join("\n"), gone.join("\n"));
}

#[test]
fn a_plugin_needs_the_capability_it_needed() {
    let v1 = v1();
    let mut looked = 0;
    for (command, olds) in &v1.of {
        let needed: BTreeSet<Option<PluginCapability>> = olds.iter().filter_map(|old| v1.plugin.get(old)).copied().collect();
        let now = match row(*command).plugins {
            Plugins::Never => BTreeSet::new(),
            Plugins::Itself => [None].into(),
            Plugins::With(capability) => [Some(capability)].into(),
        };
        // (which command replaced which decides for these: nothing of v1's can do all the new one does)
        let merged = matches!(command, CommandName::RequestCancel | CommandName::SettingSet);
        assert!(now == needed || merged || needed.len() > 1 && now.is_subset(&needed), "{command}: {needed:?} before, {now:?} now");
        looked += now.len();
    }
    assert!(looked > 120, "{looked}");
}

/// The rows of v1's list that say which project's chats and notes a caller may search.
#[test]
fn memory_reaches_as_far_as_it_did() {
    let policy = Policy::preset(Level::Balanced);
    let (mut linked, mut looked) = (None, 0);
    for line in read("../../tests/authority/matrix.golden").lines() {
        if let Some(rest) = line.strip_prefix("# scope: projects linked ") {
            linked = Some(rest == "true");
        }
        // (the rows before are the big table's, with other columns)
        let Some(linked) = linked else { continue };
        let words: Vec<_> = line.split_whitespace().collect();
        let Some(asked) = words[..].first().and_then(|command| command.strip_prefix("memory_search{")) else { continue };
        // The columns: who, panel (of project 1), panel2 (2), panel0 and panelx (none), Atlas.
        let at = |own: &str| match asked {
            "project_id=0}" => Reach::SameProject,
            _ if asked.contains("project_id=") && asked.contains(own) => Reach::SameProject,
            "project_id=1}" | "project_id=2}" if linked => Reach::LinkedProjects,
            // (in that test there are two projects, so linked ones are all)
            "all_projects=true}" if linked => Reach::LinkedProjects,
            _ => Reach::AllLocal,
        };
        for (column, role, own) in [(2, AgentRole::TabAgent, "=1"), (3, AgentRole::TabAgent, "=2"), (6, AgentRole::Atlas, "=1")] {
            let verdict = decide(Asker::Agent(&rights(&policy, role)), CommandName::MemorySearch, &Target::new(at(own), Is::Shared));
            assert_eq!(verdict == Verdict::Allow, words[column] == "Y", "{line}: {role:?}{own}, linked: {linked}: {verdict:?}");
            looked += 1;
        }
    }
    assert_eq!(looked, 30);
}
