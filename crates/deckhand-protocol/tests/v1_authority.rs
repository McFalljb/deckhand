//! What v1 let each caller do, against what v2 lets them. `tests/authority/matrix.golden` is v1's own list of every
//! command and caller, `v1/confirms.txt` says which of them asked, and `v1/refuses.txt` what the handlers refused
//! after that. Each difference is named here with its reason, so none comes about by itself.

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
    policy::{Act, AgentRights, Decision, Level, Policies, Policy, Reach},
};
use serde_json::{Value, json};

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
    /// Atlas, as the machine sees it that another one's Atlas asks.
    AtlasAway,
    Job,
    Tab,
    Script,
    Content,
    Plugin,
}
use Who1::*;
const EVERYBODY: [Who1; 9] = [Here, Browser, Elsewhere, Atlas, Job, Tab, Script, Content, Plugin];

/// What a line of `refuses.txt` says when all of `when` is so.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Rule {
    Refuses,
    Asks,
    Class(Class),
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum When {
    Beyond(Reach),
    Foreign,
    TakenOver,
    Muted,
    OtherAccount,
    ToAtlas(bool),
    Guarded,
    Weakens,
    Window,
    Wide,
    Strict,
    StrictMemory,
    StrictSkills,
    SkillsBelowFree,
}
impl When {
    fn read(word: &str) -> Option<Self> {
        if let Some(reach) = word.strip_prefix("beyond ") {
            return Some(Self::Beyond(serde_json::from_value(serde_json::json!(reach)).unwrap()));
        }
        Some(match word {
            "always" => return None,
            "foreign" => Self::Foreign,
            "taken_over" => Self::TakenOver,
            "muted" => Self::Muted,
            "other_account" => Self::OtherAccount,
            "atlas" => Self::ToAtlas(true),
            "not atlas" => Self::ToAtlas(false),
            "guarded" => Self::Guarded,
            "weakens" => Self::Weakens,
            "window" => Self::Window,
            "wide" => Self::Wide,
            "level=strict" => Self::Strict,
            "memory=strict" => Self::StrictMemory,
            "skills=strict" => Self::StrictSkills,
            "skills<free" => Self::SkillsBelowFree,
            _ => panic!("{word}"),
        })
    }
    /// What a row has to be about to say whether this is so. None: any will do.
    fn needs(&self) -> Option<&'static [About]> {
        match self {
            Self::Foreign | Self::TakenOver => Some(&[About::Thing, About::Agent]),
            Self::Muted | Self::OtherAccount | Self::ToAtlas(true) => Some(&[About::Agent]),
            Self::Guarded => Some(&[About::Setting, About::HarnessSetting]),
            Self::Weakens => Some(&[About::HarnessSetting]),
            Self::Window => Some(&[About::Setting]),
            Self::Wide => Some(&[About::Extent]),
            _ => None,
        }
    }
    fn so(&self, at: Reach, is: &Is, settings: &Settings) -> bool {
        match self {
            Self::Beyond(reach) => at > *reach,
            Self::Foreign => matches!(is, Is::Thing { started: false, .. } | Is::Agent { started: false, .. }),
            Self::TakenOver => matches!(is, Is::Thing { taken_over: true, .. } | Is::Agent { taken_over: true, .. }),
            Self::Muted => matches!(is, Is::Agent { muted: true, .. }),
            Self::OtherAccount => matches!(is, Is::Agent { other_account: true, .. }),
            Self::ToAtlas(yes) => matches!(is, Is::Agent { atlas: true, .. }) == *yes,
            Self::Guarded => matches!(is, Is::Setting { guarded: true, .. } | Is::HarnessSetting { guarded: true, .. }),
            Self::Weakens => matches!(is, Is::HarnessSetting { weakens: true, .. }),
            Self::Window => matches!(is, Is::Setting { window: true, .. }),
            Self::Wide => matches!(is, Is::Extent { wide: true }),
            Self::Strict => settings.level == Level::Strict,
            Self::StrictMemory => settings.atlas_memory == Level::Strict,
            Self::StrictSkills => settings.atlas_skills == Level::Strict,
            Self::SkillsBelowFree => settings.atlas_skills < Level::Free,
        }
    }
}
struct Handler {
    who: Vec<Who1>,
    rule: Rule,
    when: Vec<When>,
}

struct V1 {
    may: BTreeMap<String, BTreeSet<Who1>>,
    class: BTreeMap<String, Class>,
    /// v2's commands, with v1's that each stands for.
    of: BTreeMap<CommandName, Vec<String>>,
    /// The capability a plugin needed. None: any would do.
    plugin: BTreeMap<String, Option<PluginCapability>>,
    /// What each command's handler does by itself, and `*` for all of them.
    handlers: BTreeMap<String, Vec<Handler>>,
}

/// `refuses.txt`, and the commands whose lines say how far a tab's agent went.
fn handlers() -> (BTreeMap<String, Vec<Handler>>, BTreeSet<String>) {
    let (mut all, mut of_tabs): (BTreeMap<String, Vec<Handler>>, _) = (BTreeMap::new(), BTreeSet::new());
    for line in read("tests/v1/refuses.txt").lines().filter(|line| !line.is_empty() && !line.starts_with('#')) {
        let parts: Vec<&str> = line.split(" | ").collect();
        assert!(parts[4].contains(".odin:"), "{line}");
        let who = parts[1].split(' ').flat_map(|word| match word {
            "others" => vec![Atlas, AtlasAway, Job, Tab, Script, Plugin],
            "everyone" => vec![Here, Browser, Elsewhere, Atlas, AtlasAway, Job, Tab, Script, Plugin],
            "here" => vec![Here],
            "browser" => vec![Browser],
            "elsewhere" => vec![Elsewhere],
            "atlas" => vec![Atlas],
            "atlas_away" => vec![AtlasAway],
            "job" => vec![Job],
            "tab" => vec![Tab],
            "script" => vec![Script],
            "plugin" => vec![Plugin],
            _ => panic!("{line}"),
        });
        let who: Vec<Who1> = who.collect();
        let rule = match parts[0].split_once(' ') {
            None if parts[0] == "refuses" => Rule::Refuses,
            None if parts[0] == "asks" => Rule::Asks,
            Some(("class", class)) => Rule::Class(serde_json::from_value(serde_json::json!(class)).unwrap()),
            // What the table can't know. Whose it is now is written at the end.
            _ => {
                assert!(parts[0] == "holds" && parts[5].starts_with('W'), "{line}");
                continue;
            }
        };
        for command in parts[2].split(' ') {
            if who == [Tab] || who.contains(&Tab) && parts[3] == "always" {
                of_tabs.insert(command.to_string());
            }
            if parts[3] != "nothing" {
                let when = parts[3].split(" & ").filter_map(When::read).collect();
                all.entry(command.into()).or_default().push(Handler { who: who.clone(), rule, when });
            }
        }
    }
    (all, of_tabs)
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
        may.insert(command.into(), [Here, Browser, Elsewhere, Atlas, AtlasAway, Job, Tab, Script].into());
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
    // (part of moving an agent there, and a command of its own here)
    of.entry(CommandName::ConversationReceiveCopy).or_default().push("pi_handoff_part".into());
    // (one command of v1's did two things, by an argument, and each is a command now)
    for (name, old, part) in [(CommandName::LibraryInstructionApply, "instruction_plan", "instruction_plan{apply}"), (CommandName::AtlasDraft, "session_info", "session_info{to:agent}")] {
        may.insert(part.into(), may[old].clone());
        of.insert(name, vec![part.into()]);
    }
    let (handlers, of_tabs) = handlers();
    let silent: Vec<_> = may.iter().filter(|(command, may)| may.contains(&Tab) && !of_tabs.contains(*command) && !command.contains('{')).map(|(command, _)| command.as_str()).collect();
    assert!(silent.is_empty(), "how far did a tab's agent get with these? {silent:?}");
    let unknown: Vec<_> = handlers.keys().filter(|command| *command != "*" && !may.contains_key(*command)).collect();
    assert!(unknown.is_empty(), "v1 has no such command: {unknown:?}");
    V1 { may, class: class.collect(), of, plugin, handlers }
}
fn cells_of_plugin(line: &str) -> &str {
    line.split_whitespace().last().unwrap()
}

/// Everything a command can be about, the most ordinary thing of its kind first. (A saved grant is left out: it
/// answers what would be asked, as it did in v1.)
fn all_facts(command: CommandName) -> Vec<Is> {
    let agent = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
    match row(command).about {
        About::Itself => vec![Is::Itself],
        About::Deckhand => vec![Is::Deckhand],
        About::Thing => [(false, false), (true, false), (true, true)].map(|(started, taken_over)| Is::Thing { started, taken_over }).into(),
        About::Shared => vec![Is::Shared],
        About::LibraryItem => vec![Is::LibraryItem { granted: false }],
        About::Agent => vec![
            agent,
            Is::Agent { started: true, taken_over: false, muted: false, other_account: false, atlas: false },
            Is::Agent { started: true, taken_over: true, muted: false, other_account: false, atlas: false },
            Is::Agent { started: false, taken_over: false, muted: true, other_account: false, atlas: false },
            Is::Agent { started: false, taken_over: false, muted: false, other_account: true, atlas: false },
            Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: true },
        ],
        About::NewAgent => {
            let all = [(false, false, false), (true, false, false), (false, true, false), (false, false, true)];
            // (only one that ended has an account before it is started)
            let there = all.into_iter().filter(|(.., other_account)| !other_account || command == CommandName::AgentResume);
            there.map(|(beside, started, other_account)| Is::NewAgent { beside, started, other_account }).collect()
        }
        About::Job => vec![Is::Job],
        About::JobText => [false, true].map(|beyond_author| Is::JobText { beyond_author }).into(),
        About::App => [true, false].map(|listed| Is::App { listed }).into(),
        About::Setting => [(false, false), (true, false), (true, true)].map(|(guarded, window)| Is::Setting { guarded, window }).into(),
        About::HarnessSetting => [(false, false), (false, true), (true, false)].map(|(guarded, weakens)| Is::HarnessSetting { guarded, weakens }).into(),
        About::Extent => [false, true].map(|wide| Is::Extent { wide }).into(),
    }
}

fn rights(policy: &Policy, role: AgentRole) -> AgentRights {
    Policies::new(policy.clone()).rights(None, role, Confinement::None, true).unwrap()
}

fn asks(who: Who1, policy: &Policy, agents: &[AgentRights; 3], command: CommandName, target: &Target) -> Verdict {
    let agent = |role: AgentRole| decide(Asker::Agent(&agents[role as usize]), command, target);
    match who {
        Here => decide(Asker::UserHere, command, target),
        Browser => decide(Asker::UserInBrowser, command, target),
        Elsewhere => decide(Asker::UserElsewhere, command, target),
        Atlas | AtlasAway => agent(AgentRole::Atlas),
        Job => agent(AgentRole::Job),
        Tab => agent(AgentRole::TabAgent),
        Script => decide(Asker::Script(policy), command, target),
        Content => decide(Asker::Content, command, target),
        Plugin => decide(Asker::Plugin(PluginCapability::ALL), command, target),
    }
}

/// The most v1 let anybody do with this command.
fn before(v1: &V1, old: &str, who: Who1, target: &Target, settings: &Settings) -> Decision {
    let here = before_at(v1, old, who, target.at, &target.is, settings);
    // Another machine's core looked at it once more, as at what came from a machine it is paired with.
    let there = match who {
        _ if target.at < Reach::PairedMachines => return here,
        Here | Browser => Elsewhere,
        Atlas => AtlasAway,
        _ => return here,
    };
    here.min(before_at(v1, old, there, Reach::AllLocal, &target.is, settings))
}

fn before_at(v1: &V1, old: &str, who: Who1, at: Reach, is: &Is, settings: &Settings) -> Decision {
    if !v1.may.get(old).is_some_and(|may| may.contains(&who)) {
        return Decision::Deny;
    }
    let (mut most, mut class) = (Decision::Allow, v1.class.get(old).copied());
    for handler in ["*", old].iter().filter_map(|command| v1.handlers.get(*command)).flatten() {
        if handler.who.contains(&who) && handler.when.iter().all(|when| when.so(at, is, settings)) {
            match handler.rule {
                Rule::Refuses => return Decision::Deny,
                Rule::Asks => most = Decision::Ask,
                Rule::Class(as_this) => class = Some(as_this),
            }
        }
    }
    let mode = |who: Who, class: Class| if settings.confirm[who as usize][class as usize] == Mode::Ask { Decision::Ask } else { Decision::Allow };
    let asks = match (class, who) {
        (None, _) | (_, Here | Browser | Elsewhere) => Decision::Allow,
        (Some(Class::Delete), Job) => Decision::Deny,
        (Some(class), Atlas | AtlasAway | Job) => mode(Who::Control, class),
        (Some(class), Tab) => mode(Who::Panel, class),
        (Some(class), Script) => mode(Who::Script, class),
        (Some(_), Plugin | Content) => Decision::Ask,
    };
    // Nobody is there to answer for a job.
    match most.min(asks) {
        Decision::Ask if who == Job => Decision::Deny,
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

/// The settings v1 could have that make a difference here: every level with every dial for notes and skills, each with
/// every table that is one mode all over (a command only ever looks at one cell of it); every level with every dial for
/// plugins; and v1's first table with every single cell changed.
fn all_settings() -> Vec<Settings> {
    let mut all = vec![];
    for level in Level::ALL {
        for (atlas_memory, atlas_skills) in Level::ALL.iter().flat_map(|one| Level::ALL.iter().map(move |other| (*one, *other))) {
            all.extend(Mode::ALL.iter().map(|mode| Settings { atlas_memory, atlas_skills, confirm: [[*mode; Class::ALL.len()]; Who::ALL.len()], ..Settings::level(*level) }));
        }
        all.extend(Level::ALL.iter().map(|mods| Settings { mods: *mods, ..Settings::level(*level) }));
    }
    let first = Settings::level(Level::Balanced);
    for (who, class) in Who::ALL.iter().flat_map(|who| Class::ALL.iter().map(move |class| (*who, *class))) {
        for mode in Mode::ALL.iter().filter(|mode| **mode != first.confirm[who as usize][class as usize]) {
            let mut changed = first.clone();
            changed.confirm[who as usize][class as usize] = *mode;
            all.push(changed);
        }
    }
    all
}

/// Every difference, with its reason. `more`: v1 refused or asked. `less`: v1 allowed it, as it came. `part`: one
/// command now does what several did, and v1 refused or asked for some of them. `new`: v1 had nothing like it. The third
/// column says about what and how far away, if it isn't everywhere (`place`); `@local` is all of this machine.
const NAMED: &[(&str, &[Who1], &str, &str, &str)] = &[
    // ---- more, for others than the user
    (
        "more",
        &[Atlas, Job],
        "@local",
        "agent.report panel.set panel.remove action_item.set comment.take",
        "§3.14 A, E: every agent reports for itself, whatever its harness. In v1 only a tab's bridge had a name of its own",
    ),
    ("more", &[Job], "@local", "agent.list agent.reply agent.inbox agent.mail_cancel", "§3.14 C: a job's agent has an id, and so an inbox. The nine tools are for every agent"),
    ("more", &[Atlas], "@paired_machines", "agent.list", "§3.13: the reach PairedMachines covers other agents"),
    ("more", &[Tab], "foreign muted @own_session..linked_projects, atlas @local", "agent.status", "§3.14 C: of the agents it sees in agent.list, which said as much in v1 (peer_list)"),
    ("more", &[Job, Tab], "@own_session..same_project", "memory.forget", "§3.16 A, C: an agent may remove notes of its own project"),
    ("more", &[Tab], "started @own_session..linked_projects", "agent.resume", "§3.14 C: it goes on with a child of its own, as v1's skills taught with the harness's own tools"),
    ("more", &[Tab, Plugin], "@local", "confirm.cancel", "§1, 4: a caller may end what it asked for. Only its own questions"),
    ("more", &[Atlas, Job, Tab, Script, Plugin], "@local", "request.cancel", "§1, 4: the same, for a request. v1 did it when the connection closed"),
    (
        "more",
        &[Atlas, Script],
        "@local",
        "notice.post plugin.bar_set plugin.style_set",
        "§3.8: `deckhand do` could, whoever but a job ran it, since `display` was among its three usual capabilities. Now they may themselves, and no more than that",
    ),
    ("more", &[Tab], "@own_session", "notice.post plugin.bar_set plugin.style_set", "the same, at its own session"),
    ("more", &[Atlas, Tab, Script], "@local", "plugin.bar_remove plugin.style_clear", "the same, for what is its own"),
    ("more", &[Atlas, Tab, Script], "@local", "agent.rule.set agent.rule.remove", "the same, with `--cap harness_overlay`"),
    // ---- more, for the user
    ("more", &[Elsewhere], "@local", "service.list service.logs service.start service.stop service.restart service.save plugin.approve", "§3.11, D10: from the window of a paired machine"),
    ("more", &[Here], "@paired_machines", "service.list service.logs service.start service.stop service.restart service.save plugin.approve", "the same, as this window sees it"),
    ("more", &[Browser], "", "memory.note skill.write", "§3.13: the settings are about agents. On Strict v1 refused whoever wasn't at the window"),
    ("more", &[Elsewhere], "@local", "memory.note skill.write", "the same"),
    ("more", &[Here], "@paired_machines", "memory.note skill.write", "the same"),
    ("more", &[Here, Browser], "", "agent.list agent.dismiss_banner request.cancel", "the user reads and closes what is theirs"),
    ("more", &[Elsewhere], "@local", "agent.list agent.dismiss_banner request.cancel", "the same"),
    ("more", &[Here], "@local", "holder.restart", "§3.4: the user may end the holder; v1 did it when it had to"),
    ("more", &[Here], "@local", "plugin.report", "§3.10 B: a panel's code runs in the window, and reports as it"),
    // ---- new
    ("new", &[Here, Browser], "", "request.outcome", "§3.4: what became of one's own request"),
    ("new", &[Elsewhere, Atlas, Job, Tab, Script, Plugin], "@local", "request.outcome", "the same"),
    ("new", &[Atlas, Job, Tab], "@local", "ask_user", "§3.14 C"),
    ("new", &[Atlas, Job, Tab], "@local", "action_item.list action_item.withdraw", "§3.14 C: v1's action_item, whose list Pi's integration kept"),
    ("new", &[Atlas, Job, Tab], "@local", "agent.unwatch", "§3.14 D: v1's desk_watch, which was Pi's integration's own"),
    ("new", &[Atlas], "atlas foreign muted started taken_over", "agent.watch", "the same: of the agents it may ask the status of"),
    ("new", &[Job], "atlas foreign muted started taken_over @local", "agent.watch", "the same"),
    ("new", &[Tab], "foreign muted started taken_over @own_session..linked_projects, atlas @local", "agent.watch", "the same"),
    ("new", &[Here], "@local", "standing_approval.add standing_approval.revoke", "§3.13, 4: what agents are told that the user approves"),
    ("new", &[Here], "@local", "plugin.approve_remote_panel plugin.revoke_remote_panel", "§3.10 E: v1 drew no panels of another machine's plugins"),
    ("new", &[Here, Atlas], "@local", "memory.pin", "§3.16 B: asks, except on Free"),
    ("new", &[Job, Tab], "@own_session..same_project", "memory.pin", "the same, and §3.16 C: for notes of its own project"),
    ("new", &[Here, Browser], "", "ask.answer confirm.accept doc.image", "the user's answers, and #633"),
    ("new", &[Elsewhere], "@local", "ask.answer confirm.accept doc.image", "the same"),
    // ---- one command for several
    ("part", &[Tab], "@own_session..linked_projects", "agent.start", "§3.7: v1's pi_tab_open, which a tab's agent had, and new_chat, which it hadn't. What it starts gets at most its own rights"),
    ("part", &[Plugin], "@local", "agent.start", "the same: new_chat, which plugins had, and pi_tab_open, which they hadn't"),
    ("part", &[Here, Browser], "", "agent.send wait comment.add agent.held", "§3.7: the user had the one of v1's commands, and the other was an agent's mail or the core's own step"),
    ("part", &[Elsewhere], "@local", "agent.send wait comment.add agent.held", "the same"),
    ("part", &[Here], "@local", "agent.install conversation.resume_copy", "§3.7: v1's install_agy, for every harness; and pi_handoff, whose second half was the other core's"),
    ("part", &[Browser], "", "memory.note", "§3.16 A: remember and memory_write, which they had, and memory_note, which they hadn't. It is one note"),
    ("part", &[Elsewhere], "@local", "memory.note", "the same"),
    ("part", &[Here], "@paired_machines", "memory.note", "the same"),
    ("part", &[Here], "window @local, guarded, plain @paired_machines", "setting.set", "§3.7: v1 had a command for each setting. Notifications are set at the machine's own window"),
    ("part", &[Browser], "guarded plain", "setting.set", "the same, and never notifications"),
    ("part", &[Elsewhere], "guarded plain @local", "setting.set", "the same"),
    ("part", &[Here], "guarded weakens @local", "agent.configure", "§3.7: what counts everywhere, and flags, which v1's command for the model didn't change"),
    ("part", &[Elsewhere], "@local", "agent.restart file.reveal_outside memory.search", "§3.7, §3.16 A: v1 let another machine do it by one of its commands, and not by the other"),
    ("part", &[Here, Browser], "@paired_machines", "agent.restart memory.search", "the same, as this machine sees it"),
    ("part", &[Here], "@paired_machines", "file.reveal_outside", "the same"),
    ("part", &[Tab], "started @own_session", "tab.close", "§3.7: app_close, for the app tabs it opened itself"),
    ("part", &[Atlas], "started taken_over, atlas foreign @paired_machines", "agent.send", "§3.7: peer_send, pi_tab_send and pi_prompt. On Strict each asks"),
    ("part", &[Job, Script, Plugin], "atlas foreign started taken_over @local", "agent.send", "the same"),
    ("part", &[Tab], "foreign started taken_over @own_session..linked_projects, atlas @local", "agent.send", "the same"),
    ("part", &[Job, Script, Plugin], "atlas foreign muted started taken_over @local", "wait", "§3.7: peer_wait and the waits for one's own agents"),
    (
        "part",
        &[Job, Script, Plugin],
        "atlas foreign muted started taken_over @local",
        "agent.restart",
        "§3.7: pi_restart, with restart_session and its likes, which only Atlas had. Each asks as pi_restart did",
    ),
    ("part", &[Atlas], "atlas foreign muted started taken_over @paired_machines", "agent.restart", "the same: from another machine it had only pi_restart"),
    ("part", &[Tab], "foreign muted started taken_over @own_session..linked_projects, atlas @local", "wait", "the same, for the agents it sees"),
    ("part", &[Atlas], "atlas foreign muted started taken_over @paired_machines", "wait", "the same"),
    (
        "part",
        &[Atlas],
        "plain weakens @local",
        "agent.configure",
        "§3.7: the model and its thinking, and one project's flags and account (`Is::harness_setting`). The flags for every project were the user's",
    ),
    ("part", &[Atlas], "plain", "setting.set", "§3.7: how things look. The others are `guarded`"),
    ("part", &[Job, Script, Plugin], "plain @local", "setting.set", "the same"),
    ("part", &[Atlas], "", "plugin.action", "§3.10 B: it runs as the plugin, whoever asks"),
    ("part", &[Job, Script, Plugin], "@local", "plugin.action", "the same"),
    ("part", &[Atlas], "@paired_machines", "file.reveal_outside memory.search", "§3.7, §3.16 A: it had one of the two from another machine"),
    ("part", &[Job, Script], "@local", "file.reveal_outside", "§3.7: reveal and reveal_in_finder"),
    ("part", &[Script, Plugin], "@local", "memory.search", "§3.16 A: a list without words is a search, too. What is found depends on the caller, as in v1"),
    ("part", &[Job, Tab], "@own_session..linked_projects", "memory.search", "the same"),
    ("part", &[Plugin], "@local", "memory.open doc.save doc.keep", "§3.7: v1 had an older and a newer command for each, and plugins had the older"),
    ("part", &[Plugin], "foreign started @local", "doc.reload", "the same"),
    // ---- less
    ("less", &[Atlas], "@local", "service.save", "§3.13: approving a service is the trust root's"),
    ("less", &[Atlas], "@local", "memory.lock", "§3.16 C: what is locked is the user's"),
    ("less", &[Browser], "", "update.install", "§3.13: updating Deckhand is the trust root's"),
    ("less", &[Elsewhere], "@local", "update.install", "the same"),
    ("less", &[Here], "@paired_machines", "update.install", "the same: another machine is updated by machine.update"),
    ("less", &[Elsewhere], "@local", "conversation.resume_copy", "§3.7: from the machine it leaves. The other core's part is conversation.receive_copy"),
    ("less", &[Browser], "", "memory.sql", "§3.16 A: for the user at the window, and Atlas"),
    ("less", &[Elsewhere, Job, Script], "@local", "memory.sql", "the same"),
    ("less", &[Tab], "@own_session..linked_projects", "memory.sql", "the same"),
    ("less", &[Here, Atlas], "@paired_machines", "memory.sql", "the same: each machine's own"),
    ("less", &[Atlas], "@paired_machines", "memory.note", "§3.16 C: an agent of another machine changes no notes"),
    ("less", &[Script], "@local", "memory.note", "§3.16 C: nor does a script"),
    ("less", &[Job, Tab], "@linked_projects..all_local", "memory.note", "§3.16 C: only notes of its own project. In v1 a project was only a word in the note"),
    ("less", &[Job], "@all_local", "memory.search memory.open", "§3.16 C: a job's agent sees what an agent of its project sees"),
    ("less", &[Atlas], "@paired_machines", "help confirm.cancel", "an agent asks these of its own machine, about whatever machine"),
    ("less", &[Atlas], "", "doc.save", "§3.7: doc_save asked outside the agent's own project, and the older save_file didn't"),
    ("less", &[Job, Script], "@local", "doc.save", "the same"),
    ("less", &[Atlas], "beyond_author", "job.create", "D19: outside its author's limits it asks, except on Free"),
    ("less", &[Script, Plugin], "beyond_author @local", "job.create", "the same"),
    ("less", &[Atlas], "beyond_author @local", "job.save", "the same"),
    ("less", &[Atlas], "taken_over", "tab.close session.close doc.reload", "§3.13: once the user has typed there, only they close it. v1 had this for pi_tab_close alone"),
    ("less", &[Script, Plugin], "taken_over @local", "tab.close session.close doc.reload", "the same"),
    ("less", &[Atlas], "muted other_account", "agent.send", "§3.13: a muted tab is left alone, and another account's agents aren't seen. v1 had this for mail, and not for pi_prompt"),
    ("less", &[Job, Script, Plugin], "muted other_account @local", "agent.send", "the same"),
    ("less", &[Atlas], "other_account", "wait agent.status conversation.rename agent.reload agent.restart", "the same"),
    ("less", &[Job, Script], "other_account @local", "wait agent.status", "the same"),
    ("less", &[Plugin], "other_account @local", "wait", "the same"),
    ("less", &[Tab], "other_account @local, foreign muted started taken_over @all_local", "wait", "the same, and §3.13: it sees agents as far as it reaches"),
    ("less", &[Job, Script, Plugin], "other_account @local", "conversation.rename", "the same"),
    ("less", &[Script, Plugin], "other_account @local", "agent.restart agent.reload", "the same"),
    ("less", &[Atlas], "atlas foreign muted other_account", "agent.stop", "§3.7: v1 only ended agents that an agent had started. For any other it asks, as closing its tab did"),
    ("less", &[Job, Script], "atlas foreign muted other_account @local", "agent.stop", "the same"),
    ("less", &[Atlas], "other_account", "agent.resume", "the same, once it has ended, too"),
    ("less", &[Job, Script, Plugin], "other_account @local", "agent.resume", "the same"),
    ("less", &[Tab], "@all_local", "agent.start", "§3.13: it starts one no farther away than it reaches"),
    ("less", &[Tab], "started taken_over @all_local", "agent.send agent.status", "the same"),
    ("less", &[Tab], "started @all_local", "agent.stop", "the same"),
    ("less", &[Tab], "@same_project..all_local", "file.show", "§3.13: a file outside its own session's folder takes more control"),
    ("less", &[Tab], "foreign taken_over @own_session", "tab.close", "§3.13: a tab it didn't open itself takes more control"),
    ("less", &[Here, Script], "@local", "agent.report", "§3.14 A: only the agent's own integration knows. v1's own tests used it"),
    ("less", &[Script], "@local", "comment.take", "the same"),
];

/// What sets this one apart from the first of its kind.
fn fact(is: &Is) -> &'static str {
    match is {
        Is::Thing { taken_over: true, .. } | Is::Agent { taken_over: true, .. } => "taken_over",
        Is::Thing { started: true, .. } | Is::Agent { started: true, .. } => "started",
        Is::Agent { muted: true, .. } => "muted",
        Is::Agent { other_account: true, .. } => "other_account",
        Is::Agent { atlas: true, .. } => "atlas",
        Is::Thing { .. } | Is::Agent { .. } => "foreign",
        Is::NewAgent { beside: true, .. } => "beside",
        Is::NewAgent { started: true, .. } => "started",
        Is::NewAgent { other_account: true, .. } => "other_account",
        Is::JobText { beyond_author: true } => "beyond_author",
        Is::App { listed: false } => "unlisted",
        Is::Setting { window: true, .. } => "window",
        Is::Setting { guarded: true, .. } | Is::HarnessSetting { guarded: true, .. } => "guarded",
        Is::HarnessSetting { weakens: true, .. } => "weakens",
        Is::Extent { wide: true } => "wide",
        _ => "plain",
    }
}

/// Where a difference is: nothing if it is everywhere, else about what and how far away.
fn place(command: CommandName, found: &BTreeSet<(Reach, &'static str)>) -> String {
    let all: BTreeSet<&str> = all_facts(command).iter().map(fact).collect();
    let mut places: BTreeMap<Vec<Reach>, Vec<&str>> = BTreeMap::new();
    for it in &all {
        let ats: Vec<Reach> = found.iter().filter(|(_, fact)| fact == it).map(|(at, _)| *at).collect();
        if !ats.is_empty() {
            places.entry(ats).or_default().push(it);
        }
    }
    let name = |at: &Reach| serde_json::to_value(at).unwrap().as_str().unwrap().to_string();
    let texts = places.iter().map(|(ats, facts)| {
        let about = if facts.len() < all.len() { facts.join(" ") } else { String::new() };
        let (first, last) = (&ats[0], &ats[ats.len() - 1]);
        assert_eq!(ats.len(), *last as usize - *first as usize + 1, "with a gap: {found:?}");
        let far = match (ats.len(), last) {
            _ if ats.len() == Reach::ALL.len() => String::new(),
            (1, _) => format!("@{}", name(first)),
            (_, Reach::AllLocal) if *first == Reach::OwnSession => "@local".into(),
            _ => format!("@{}..{}", name(first), name(last)),
        };
        format!("{about} {far}").trim().to_string()
    });
    let texts = texts.collect::<Vec<_>>().join(", ");
    if texts.is_empty() { texts } else { format!(" {texts}") }
}

#[test]
fn every_difference_from_v1_is_named() {
    let v1 = v1();
    assert!(v1.may.len() > 450 && v1.class.len() > 60 && v1.of.len() > 330, "{} {} {}", v1.may.len(), v1.class.len(), v1.of.len());
    assert!(NAMED.iter().all(|(.., why)| why.len() > 7));
    let named: BTreeSet<String> = NAMED
        .iter()
        .flat_map(|(word, who, place, commands, _)| {
            let place = if place.is_empty() { String::new() } else { format!(" {place}") };
            commands.split_whitespace().flat_map(move |command| {
                let place = place.clone();
                who.iter().map(move |who| format!("{word} {who:?} {command}{place}"))
            })
        })
        .collect();
    type Asked = (&'static str, Who1, CommandName);
    let mut found: BTreeMap<Asked, BTreeSet<(Reach, &'static str)>> = BTreeMap::new();
    let usual = Settings::level(Level::Balanced);
    for settings in all_settings() {
        let policy = settings.policy();
        let agents = [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job].map(|role| rights(&policy, role));
        for command in CommandName::ALL {
            let olds = v1.of.get(command).map_or(&[][..], Vec::as_slice);
            for (at, is) in Reach::ALL.iter().flat_map(|at| all_facts(*command).into_iter().map(move |is| (*at, is))) {
                let target = Target::new(at, is);
                for who in EVERYBODY {
                    let now = now(&asks(who, &policy, &agents, *command, &target));
                    let (mut most, mut least) = (Decision::Deny, Decision::Allow);
                    for old in olds {
                        let then = before(&v1, old, who, &target, &settings);
                        (most, least) = (most.max(then), least.min(then));
                    }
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
                    found.entry((word, who, *command)).or_default().insert((at, fact(&is)));
                }
            }
        }
    }
    let found: BTreeSet<String> = found.iter().map(|((word, who, command), at)| format!("{word} {who:?} {command}{}", place(*command, at))).collect();
    let unnamed: Vec<_> = found.difference(&named).map(String::as_str).collect();
    let gone: Vec<_> = named.difference(&found).map(String::as_str).collect();
    assert!(unnamed.is_empty() && gone.is_empty(), "not named:\n{}\nnamed, and not there:\n{}", unnamed.join("\n"), gone.join("\n"));
}

/// A refusal of v1 that depends on what the target is counts for nothing above if the row knows no such thing.
#[test]
fn a_row_knows_what_v1_refused_on() {
    let v1 = v1();
    let policy = Settings::level(Level::Free).policy();
    let agents = [AgentRole::Atlas, AgentRole::TabAgent, AgentRole::Job].map(|role| rights(&policy, role));
    let (mut looked, mut blind) = (0, BTreeSet::new());
    for (command, olds) in &v1.of {
        let about = row(*command).about;
        for (old, handler) in olds.iter().flat_map(|old| v1.handlers.get(old).into_iter().flatten().map(move |handler| (old, handler))) {
            let unknown = handler.when.iter().filter_map(When::needs).any(|needs| !needs.contains(&about));
            looked += usize::from(handler.when.iter().any(|when| when.needs().is_some()));
            let may = |who: &Who1| {
                let targets = Reach::ALL.iter().flat_map(|at| all_facts(*command).into_iter().map(move |is| Target::new(*at, is)));
                targets.into_iter().any(|target| now(&asks(*who, &policy, &agents, *command, &target)) > Decision::Deny)
            };
            if unknown && handler.who.iter().any(may) {
                blind.insert(format!("{command} {old}"));
            }
        }
    }
    assert!(looked > 20 && blind.is_empty(), "{looked}: {blind:#?}");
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
        // (and §3.10 C gives each plugin a store, one without a panel included; and what it asked for itself it may take back)
        let merged = matches!(command, CommandName::ConfirmCancel | CommandName::RequestCancel | CommandName::SettingSet | CommandName::PluginStore);
        assert!(now == needed || merged || needed.len() > 1 && now.is_subset(&needed), "{command}: {needed:?} before, {now:?} now");
        looked += now.len();
    }
    assert!(looked > 120, "{looked}");
}

/// The `settings` of a workspace file as v1 writes it (`persist.odin`): only what differs from the level.
fn saved(settings: &Settings) -> Value {
    let usual = Settings::level(settings.level);
    let mut file = json!({ "theme": "graphite", "confirm": {}, "confirm_close": {} });
    if settings.level != Level::Balanced {
        file["permission_level"] = json!(settings.level);
    }
    let dials = [("dial_mods", settings.mods), ("dial_atlas_memory", settings.atlas_memory), ("dial_atlas_skills", settings.atlas_skills)];
    let mixed = dials.iter().any(|(_, dial)| *dial != settings.level);
    for (name, dial) in dials.iter().filter(|(_, dial)| mixed || *dial != Level::Balanced) {
        file[*name] = json!(dial);
    }
    for (who, class) in Who::ALL.iter().flat_map(|who| Class::ALL.iter().map(move |class| (*who, *class))) {
        let mode = settings.confirm[who as usize][class as usize];
        if mode != usual.confirm[who as usize][class as usize] {
            file["confirm"][json!(who).as_str().unwrap()][json!(class).as_str().unwrap()] = json!(mode);
        }
    }
    file
}

/// What v1 wrote is read as v1 read it. What each caller may do with it is compared with v1 for all of `all_settings`, in
/// `every_difference_from_v1_is_named`: together they say that nobody gets more than they had.
#[test]
fn a_file_of_v1s_says_what_it_said_to_v1() {
    let mut seen = 0;
    for dials in 0..27 {
        let [mods, atlas_memory, atlas_skills] = [1, 3, 9].map(|by| Level::ALL[dials / by % 3]);
        // (v1's level is always what its dials say)
        let level = mods.min(atlas_memory).min(atlas_skills);
        for cell in 0..Who::ALL.len() * Class::ALL.len() {
            for mode in Mode::ALL {
                let mut settings = Settings { mods, atlas_memory, atlas_skills, ..Settings::level(level) };
                settings.confirm[cell / Class::ALL.len()][cell % Class::ALL.len()] = *mode;
                let file = saved(&settings);
                assert_eq!(Settings::read(&file), settings, "{file}");
                seen += file["confirm"].as_object().unwrap().len();
            }
        }
    }
    assert!(seen > 1000, "{seen}");
    // Files older than the level (v1's own cases, `ledger_test.odin`), and what nobody can read.
    for (file, level, dials) in [
        (json!({ "dial_mods": "free", "dial_atlas_memory": "free", "dial_atlas_skills": "free" }), Level::Free, [Level::Free; 3]),
        (json!({ "dial_mods": "free", "dial_atlas_memory": "strict", "dial_atlas_skills": "free" }), Level::Strict, [Level::Free, Level::Strict, Level::Free]),
        (json!({ "dial_mods": "free", "dial_atlas_memory": "balanced", "dial_atlas_skills": "free" }), Level::Balanced, [Level::Free, Level::Balanced, Level::Free]),
        (json!({ "permission_level": "strict" }), Level::Strict, [Level::Strict; 3]),
        (json!({}), Level::Balanced, [Level::Balanced; 3]),
        (json!({ "permission_level": "anything", "dial_mods": 7, "confirm": { "control": { "delete": "always" }, "panel": [], "ghost": {} } }), Level::Balanced, [Level::Balanced; 3]),
        (json!(null), Level::Balanced, [Level::Balanced; 3]),
    ] {
        let [mods, atlas_memory, atlas_skills] = dials;
        assert_eq!(Settings::read(&file), Settings { mods, atlas_memory, atlas_skills, ..Settings::level(level) }, "{file}");
    }
    // By hand comes last: over Free, one thing that asks.
    let by_hand = Settings::read(&json!({ "permission_level": "free", "confirm": { "control": { "delete": "ask", "tab_close": "trusted" } } }));
    let atlas = &by_hand.policy().roles[&AgentRole::Atlas];
    assert_eq!([Act::Delete, Act::CloseTab, Act::Quit, Act::WriteFiles].map(|act| atlas.acts[&act]), [Decision::Ask, Decision::Allow, Decision::Ask, Decision::Allow]);
}

/// v1 saved a template and wrote it into every project that follows it in one go, by the stricter of two permissions
/// (`setup_template_save{sync}` beside the plain one). Now these are two commands, and whoever wants both is asked as often.
#[test]
fn a_template_that_is_saved_and_written_out_takes_both_permissions() {
    let v1 = v1();
    let [save, sync] = ["setup_template_save", "setup_template_save{sync}"].map(|command| v1.class[command]);
    let mut seen = BTreeSet::new();
    for level in Level::ALL {
        for (one, other) in Mode::ALL.iter().flat_map(|one| Mode::ALL.iter().map(move |other| (*one, *other))) {
            let mut settings = Settings::level(*level);
            (settings.confirm[Who::Control as usize][save as usize], settings.confirm[Who::Control as usize][sync as usize]) = (one, other);
            let atlas = rights(&settings.policy(), AgentRole::Atlas);
            let gets = |command, is| now(&decide(Asker::Agent(&atlas), command, &Target::new(Reach::OwnSession, is)));
            let both = gets(CommandName::LibraryTemplateSave, Is::LibraryItem { granted: false }).min(gets(CommandName::LibraryTemplateSync, Is::Extent { wide: true }));
            assert_eq!(both, if one == Mode::Ask || other == Mode::Ask { Decision::Ask } else { Decision::Allow }, "{one:?} {other:?}");
            seen.insert(both);
        }
    }
    assert_eq!(seen, [Decision::Ask, Decision::Allow].into());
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
