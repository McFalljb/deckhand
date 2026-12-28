//! What v1 let each caller do: `tests/authority/matrix.golden` is its own list of every command and caller, `confirms.txt`
//! says which of them asked, and `refuses.txt` what the handlers refused after that. And where v2 differs, each time with
//! its reason. Read by the tests of the protocol, of what the table says, and by those of the core, of what then happens.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

use deckhand_protocol::{
    authority::{About, Is, Target, row},
    command::CommandName,
    plugin::PluginCapability,
    policy::{Decision, Level, Reach},
};
use serde_json::{Value, json};

/// What the import makes of v1's settings.
#[path = "../../../../deckhand-serve/src/import_v1/rights.rs"]
#[allow(dead_code, reason = "the core's tests read the rest")]
pub mod rights;
use rights::{Class, Mode, Settings, Who};

pub fn read(path: &str) -> String {
    let path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../deckhand-protocol").join(path);
    fs::read_to_string(&path).unwrap_or_else(|why| panic!("{}: {why}", path.display()))
}

/// v1's callers that v2 has, too.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Who1 {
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
pub const EVERYBODY: [Who1; 9] = [Here, Browser, Elsewhere, Atlas, Job, Tab, Script, Content, Plugin];

/// What a line of `refuses.txt` says when all of `when` is so.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Rule {
    Refuses,
    Asks,
    Class(Class),
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum When {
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
    One,
    Several,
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
            "one" => Self::One,
            "several" => Self::Several,
            "level=strict" => Self::Strict,
            "memory=strict" => Self::StrictMemory,
            "skills=strict" => Self::StrictSkills,
            "skills<free" => Self::SkillsBelowFree,
            _ => panic!("{word}"),
        })
    }
    /// What a row has to be about to say whether this is so. None: any will do.
    pub fn needs(&self) -> Option<&'static [About]> {
        match self {
            Self::Foreign | Self::TakenOver => Some(&[About::Thing, About::Agent]),
            Self::Muted | Self::OtherAccount | Self::ToAtlas(true) => Some(&[About::Agent]),
            Self::Guarded => Some(&[About::Setting, About::HarnessSetting]),
            Self::Weakens => Some(&[About::HarnessSetting]),
            Self::Window => Some(&[About::Setting]),
            Self::Wide => Some(&[About::Extent]),
            Self::One | Self::Several => Some(&[About::Reload, About::Restart]),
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
            Self::One => matches!(is, Is::Reload { several: false, .. } | Is::Restart { several: false, .. }),
            Self::Several => matches!(is, Is::Reload { several: true, .. } | Is::Restart { several: true, .. }),
            Self::Strict => settings.level == Level::Strict,
            Self::StrictMemory => settings.atlas_memory == Level::Strict,
            Self::StrictSkills => settings.atlas_skills == Level::Strict,
            Self::SkillsBelowFree => settings.atlas_skills < Level::Free,
        }
    }
}
pub struct Handler {
    pub who: Vec<Who1>,
    rule: Rule,
    pub when: Vec<When>,
}

pub struct V1 {
    pub may: BTreeMap<String, BTreeSet<Who1>>,
    pub class: BTreeMap<String, Class>,
    /// v2's commands, with v1's that each stands for.
    pub of: BTreeMap<CommandName, Vec<String>>,
    /// The capability a plugin needed. None: any would do.
    pub plugin: BTreeMap<String, Option<PluginCapability>>,
    /// What each command's handler does by itself, and `*` for all of them.
    pub handlers: BTreeMap<String, Vec<Handler>>,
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

pub fn v1() -> V1 {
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
    of.entry(CommandName::ConversationResumeCopy).or_default().retain(|old| old != "pi_handoff_part");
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
pub fn all_facts(command: CommandName) -> Vec<Is> {
    let agent = Is::Agent { started: false, taken_over: false, muted: false, other_account: false, atlas: false };
    match row(command).about {
        About::Itself => vec![Is::Itself],
        About::Deckhand => vec![Is::Deckhand],
        About::Thing => [(false, false), (true, false), (true, true)].map(|(started, taken_over)| Is::Thing { started, taken_over }).into(),
        About::Shared => vec![Is::Shared],
        About::NewNote => [false, true].map(|pinned| Is::NewNote { pinned }).into(),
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
        About::Reload => [(false, false), (true, false), (false, true)].map(|(several, other_account)| Is::Reload { several, other_account }).into(),
        About::Restart => [(false, false), (true, false), (false, true)].map(|(several, other_account)| Is::Restart { several, other_account }).into(),
        About::Job => vec![Is::Job],
        About::JobText => [false, true].map(|beyond_author| Is::JobText { beyond_author }).into(),
        About::App => [true, false].map(|listed| Is::App { listed }).into(),
        About::Setting => [(false, false), (true, false), (true, true)].map(|(guarded, window)| Is::Setting { guarded, window }).into(),
        About::HarnessSetting => [(false, false), (false, true), (true, false)].map(|(guarded, weakens)| Is::HarnessSetting { guarded, weakens }).into(),
        About::Extent => [false, true].map(|wide| Is::Extent { wide }).into(),
    }
}

/// What the core finds when somebody sends this. To make or move files in one's own project is `harmless`, as in v1, and so
/// is one that goes on: v1 gave it no prompt. And what
/// is about several agents of a harness names nobody of another machine, so it is never passed on.
pub fn target(who: Who1, command: CommandName, at: Reach, is: Is) -> Target {
    use CommandName::*;
    let harmless = matches!(who, Atlas | Job | Tab) && at <= Reach::SameProject && matches!(command, FileCreate | FileCreateFolder | FileMove | FileCopy) || command == AgentResume;
    let several = matches!(is, Is::Reload { several: true, .. } | Is::Restart { several: true, .. });
    Target { harmless, ..Target::new(if several { at.min(Reach::AllLocal) } else { at }, is) }
}
/// The most v1 let anybody do with this command.
pub fn before(v1: &V1, old: &str, who: Who1, target: &Target, settings: &Settings) -> Decision {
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

/// The settings v1 could have that make a difference here: every level with every dial for notes and skills, each with
/// every table that is one mode all over (a command only ever looks at one cell of it); every level with every dial for
/// plugins; and v1's first table with every single cell changed.
pub fn all_settings() -> Vec<Settings> {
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

/// Every difference, with its reason. `more`: v1 refused or asked. `less`: v1 allowed it, as it came. `less on Strict`, `less on
/// Free`: the same on that preset, and not on Balanced. `part`: one command now does what several did, and v1 refused or asked for
/// some of them. `new`: v1 had nothing like it. The third column says about what and how far away, if it isn't everywhere (`place`); `@local` is all of this machine.
///
/// **Nobody may less than in v1 unless the plan says so.** So the reason for what is `less` is the sentence of the plan that takes it
/// away, word for word, or two of them with a `+` (`TO_BE_DECIDED`: there is none, and it can't be given back here).
const TRUST_ROOT: &str =
    "Changing permission or scope settings, pairing machines or browsers, approving plugins or service specs, weakening sandbox profiles, copying control tokens, and self-updating.";
const ACCOUNTS: &str = "agents of the same harness on different accounts don't see each other";
const TYPED: &str = "once the user has typed in such a tab, only the user closes it";
const REACH: &str = "how far from its own session an agent may go";
const SQL: &str = "is for the user and Atlas only";
const NOBODYS_NOTES: &str =
    "A plugin, a script without an agent's token, an agent of another machine, a run that has ended | Nothing, unless the matrix gives it memory, and then notes and skills for everyone | Nothing |";
const AT_THE_WINDOW: &str = "It can neither pin a note nor undo a change: that takes this machine's window | + The window's Memory page has all of this, plus undo through the ledger, pin, lock, move to another owner, and *rebuild index*.";
const BEYOND_AUTHOR: &str = "So creating or changing one asks the user, except on `Free` (D19).";
const SETUP: &str = "Only this machine's window can open or dismiss Setup (`setup.open`) or see the installer terminal, which can show local paths and password prompts.";
pub const TO_BE_DECIDED: &str = "to be decided";
pub const NAMED: &[(&str, &[Who1], &str, &str, &str)] = &[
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
    ("more", &[Job, Tab, Script, Plugin], "@local", "request.cancel", "§1, 4: the same, for a request. v1 did it when the connection closed"),
    ("more", &[Atlas], "", "request.cancel", "the same"),
    ("more", &[Atlas], "atlas foreign muted", "agent.status", "§3.14 C: of the agents it sees in agent.list. v1's pi_tab_status was only for tabs that an agent had opened"),
    ("more", &[Job], "atlas foreign muted @local", "agent.status", "the same"),
    ("more", &[Script], "atlas foreign muted other_account @local", "agent.status", "the same: get_state told it of every tab"),
    ("more", &[Atlas], "atlas foreign muted", "agent.stop", "§3.7: v1's pi_tab_close was only for tabs that an agent had opened. For any other it asks, as closing its tab did"),
    ("more", &[Job], "atlas foreign muted @local", "agent.stop", "the same, if the user lets jobs close tabs"),
    ("more", &[Script], "atlas foreign muted other_account @local", "agent.stop", "the same: it asks"),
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
    ("more", &[Browser], "", "skill.write", "§3.13: the settings are about agents. On Strict v1 refused whoever wasn't at the window"),
    ("more", &[Elsewhere], "@local", "skill.write", "the same"),
    ("more", &[Here], "@paired_machines", "skill.write", "the same"),
    ("more", &[Browser], "plain", "memory.note", "the same"),
    ("more", &[Elsewhere], "plain @local", "memory.note", "the same"),
    ("more", &[Here], "plain @paired_machines", "memory.note", "the same"),
    ("more", &[Here, Browser], "", "agent.list agent.dismiss_banner request.cancel", "the user reads and closes what is theirs"),
    ("more", &[Elsewhere], "@local", "agent.list agent.dismiss_banner request.cancel", "the same"),
    ("more", &[Here], "@local", "holder.restart", "§3.4: the user may end the holder; v1 did it when it had to"),
    ("more", &[Here], "@local", "plugin.report", "§3.10 B: a panel's code runs in the window, and reports as it"),
    // ---- new
    ("new", &[Here], "@local", "ui.look.set", "§3.10: only the local window selects package looks"),
    ("new", &[Here, Browser], "", "request.outcome", "§3.4: what became of one's own request"),
    ("new", &[Atlas], "", "request.outcome", "the same"),
    ("new", &[Elsewhere, Job, Tab, Script, Plugin], "@local", "request.outcome", "the same"),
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
    ("new", &[Here], "@local", "memory.export", "§3.16 B: an export writes Markdown for reading, and is never read back"),
    ("new", &[Here, Atlas], "@local", "memory.undo", "§3.16 B: every change of a note can be undone, at this window as a pin is, and by an agent only what the user didn't decide"),
    ("new", &[Job, Tab], "@own_session..same_project", "memory.undo", "the same, and §3.16 C: for notes of its own project"),
    ("new", &[Here, Browser], "", "ask.answer confirm.accept doc.image", "the user's answers, and #633"),
    ("new", &[Elsewhere], "@local", "ask.answer confirm.accept doc.image", "the same"),
    ("new", &[Here, Browser], "", "agent.interrupt", "§3.14 E: ends a turn of a stdio agent or an integration that supports it"),
    ("new", &[Atlas], "atlas foreign started taken_over", "agent.interrupt", "the same, with agent.send's rights"),
    ("new", &[Job], "atlas foreign started taken_over @local", "agent.interrupt", "the same"),
    ("new", &[Elsewhere, Script, Plugin], "@local", "agent.interrupt", "the same"),
    ("new", &[Tab], "foreign started taken_over @own_session..linked_projects, atlas @local", "agent.interrupt", "the same"),
    // ---- one command for several
    ("part", &[Tab], "@own_session..linked_projects", "agent.start", "§3.7: v1's pi_tab_open, which a tab's agent had, and new_chat, which it hadn't. What it starts gets at most its own rights"),
    ("part", &[Plugin], "@local", "agent.start", "the same: new_chat, which plugins had, and pi_tab_open, which they hadn't"),
    ("part", &[Here, Browser], "", "agent.send wait comment.add agent.held", "§3.7: the user had the one of v1's commands, and the other was an agent's mail or the core's own step"),
    ("part", &[Elsewhere], "@local", "agent.send wait comment.add agent.held", "the same"),
    ("part", &[Here], "@local", "agent.install", "§3.7: v1's install_agy, for every harness"),
    ("part", &[Here], "window @local, guarded, plain @paired_machines", "setting.set", "§3.7: v1 had a command for each setting. Notifications are set at the machine's own window"),
    ("part", &[Browser], "guarded plain", "setting.set", "the same, and never notifications"),
    ("part", &[Elsewhere], "guarded plain @local", "setting.set", "the same"),
    ("part", &[Here], "guarded weakens @local", "agent.configure", "§3.7: what counts everywhere, and flags, which v1's command for the model didn't change"),
    ("part", &[Elsewhere], "@local", "file.reveal_outside memory.search", "§3.7, §3.16 A: v1 let another machine do it by one of its commands, and not by the other"),
    ("part", &[Here, Browser], "@paired_machines", "memory.search", "the same, as this machine sees it"),
    ("part", &[Here], "@paired_machines", "file.reveal_outside", "the same"),
    ("part", &[Tab], "started @own_session", "tab.close", "§3.7: app_close, for the app tabs it opened itself"),
    ("part", &[Atlas], "atlas foreign started taken_over", "agent.send", "§3.7: peer_send, pi_tab_send and pi_prompt"),
    ("part", &[Job], "atlas foreign started taken_over @local", "agent.send", "the same"),
    ("part", &[Script, Plugin], "@local", "agent.send", "the same. (What agents may not to each other, §3.13, isn't about these)"),
    ("part", &[Tab], "foreign started taken_over @own_session..linked_projects, atlas @local", "agent.send", "the same"),
    ("part", &[Script, Plugin], "@local", "wait", "the same"),
    ("part", &[Job], "atlas foreign muted started taken_over @local", "wait", "§3.7: peer_wait and the waits for one's own agents"),
    ("part", &[Atlas], "several @local, plain", "agent.reload", "§3.7: pi_reload for one, and pi_reload_all for several, about which it was asked each time and still is"),
    ("part", &[Job], "plain @local", "agent.reload", "the same, and nobody is there to say yes to a job"),
    ("part", &[Script, Plugin, Elsewhere], "@local", "agent.reload", "the same, by their own settings"),
    ("part", &[Here, Browser], "several @local, other_account plain", "agent.reload", "the same"),
    ("part", &[Here, Browser], "@local", "agent.restart", "§3.7: restart_session for one, and claude_restart_changed and pi_restart_updated for several"),
    ("part", &[Elsewhere], "several @local", "agent.restart", "the same: of these it had claude_restart_changed"),
    ("part", &[Script, Plugin], "several @local", "agent.restart", "the same, and it asks each time, as that did"),
    (
        "part",
        &[Atlas],
        "plain several @local",
        "agent.restart",
        "the same. It goes by its settings, as pi_restart_updated did. About Claude's tabs v1 asked it each time, on Free, too, where it could restart them one by one without a question",
    ),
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
    ("part", &[Plugin], "@local", "memory.open doc.keep", "§3.7: v1 had an older and a newer command for each, and plugins had the older"),
    ("part", &[Plugin], "@local", "doc.reload doc.save", "the same"),
    ("part", &[Atlas], "@linked_projects..paired_machines", "doc.save", "§3.7: doc_save asked it outside its own folders, and the older save_file didn't"),
    ("part", &[Job], "@linked_projects..all_local", "doc.save", "the same"),
    // ---- less
    ("less", &[Browser], "", "setup.open", SETUP),
    ("less", &[Elsewhere], "@local", "setup.open", SETUP),
    ("less", &[Elsewhere], "@local", "plugin.action", "then runs the action as `Caller::Plugin(plugin_id)` under that machine's rules"),
    ("less", &[Here], "@paired_machines", "setup.open", SETUP),
    ("less", &[Atlas], "@local", "service.save", TRUST_ROOT),
    ("less", &[Atlas], "@local", "service.logs", "Browsers, phones, agents, plugins and jobs stay refused"),
    ("less", &[Browser], "", "update.install", TRUST_ROOT),
    ("less", &[Elsewhere], "@local", "update.install", TRUST_ROOT),
    ("less", &[Here], "@paired_machines", "update.install", TRUST_ROOT),
    ("less", &[Atlas], "@local", "memory.lock", "| The user, in the window | Everything | Everything, locks included |"),
    ("less", &[Job, Script], "@local", "memory.sql", SQL),
    ("less", &[Tab], "@own_session..linked_projects", "memory.sql", SQL),
    ("less", &[Atlas], "@paired_machines", "memory.sql", NOBODYS_NOTES),
    (
        "less",
        &[Atlas],
        "pinned, plain @paired_machines",
        "memory.note",
        "**Pinning by an agent asks the user,** except on `Free`, like D19. + an agent of another machine, a run that has ended | Nothing",
    ),
    ("less", &[Script], "@local", "memory.note", NOBODYS_NOTES),
    ("less", &[Browser], "pinned", "memory.note", AT_THE_WINDOW),
    ("less", &[Elsewhere], "pinned @local", "memory.note", AT_THE_WINDOW),
    ("less", &[Here], "pinned @paired_machines", "memory.note", AT_THE_WINDOW),
    (
        "less",
        &[Job, Tab],
        "pinned @local, plain @linked_projects..all_local",
        "memory.note",
        "**Pinning by an agent asks the user,** except on `Free`, like D19. + Notes of its own project that aren't locked",
    ),
    ("less", &[Job], "@all_local", "memory.search memory.open memory.timeline", "| A job's agent | As an agent of the job's project."),
    ("less", &[Job], "@linked_projects..all_local", "memory.log memory.nap", "| A job's agent | As an agent of the job's project."),
    ("less", &[Atlas], "beyond_author", "job.create", BEYOND_AUTHOR),
    ("less", &[Script, Plugin], "beyond_author @local", "job.create", BEYOND_AUTHOR),
    ("less", &[Atlas], "beyond_author @local", "job.save job.set_enabled job.set_owner", BEYOND_AUTHOR),
    ("less", &[Atlas], "taken_over", "tab.close session.close", TYPED),
    ("less", &[Script, Plugin], "taken_over @local", "tab.close session.close", TYPED),
    ("less", &[Tab], "taken_over @own_session", "tab.close", TYPED),
    ("less", &[Atlas], "muted other_account", "agent.send", "agents of the same harness on different accounts don't see each other; a muted tab is left alone"),
    ("less", &[Job], "muted other_account @local", "agent.send", "agents of the same harness on different accounts don't see each other; a muted tab is left alone"),
    ("less", &[Atlas], "other_account", "wait conversation.rename agent.reload agent.resume", ACCOUNTS),
    ("less", &[Atlas], "other_account @local", "agent.restart", ACCOUNTS),
    ("less", &[Job], "other_account @local", "wait conversation.rename agent.resume", ACCOUNTS),
    (
        "less",
        &[Tab],
        "other_account @local, foreign muted started taken_over @all_local",
        "wait",
        "agents of the same harness on different accounts don't see each other + how far from its own session an agent may go",
    ),
    ("less", &[Tab], "@all_local", "agent.start", REACH),
    ("less", &[Tab], "started taken_over @all_local", "agent.send agent.status", REACH),
    ("less", &[Tab], "started @all_local", "agent.stop", REACH),
    ("less", &[Here, Script], "@local", "agent.report", "Pi, Claude Code, Codex, Antigravity and Copilot send facts through one `activity::report`"),
    ("less", &[Script], "@local", "comment.take", TO_BE_DECIDED),
    // ---- less on one preset
    ("less on Strict", &[Atlas], "atlas", "agent.send", "on `Strict`, no agent can message Atlas"),
    ("less on Strict", &[Job], "atlas @local", "agent.send", "on `Strict`, no agent can message Atlas"),
    ("less on Free", &[Job], "other_account @local", "agent.reload", ACCOUNTS),
];

/// What sets this one apart from the first of its kind.
pub fn fact(is: &Is) -> &'static str {
    match is {
        Is::Thing { taken_over: true, .. } | Is::Agent { taken_over: true, .. } => "taken_over",
        Is::Thing { started: true, .. } | Is::Agent { started: true, .. } => "started",
        Is::Agent { muted: true, .. } => "muted",
        Is::Agent { other_account: true, .. } => "other_account",
        Is::Agent { atlas: true, .. } => "atlas",
        Is::Thing { .. } | Is::Agent { .. } => "foreign",
        Is::NewAgent { beside: true, .. } => "beside",
        Is::NewAgent { started: true, .. } => "started",
        Is::NewAgent { other_account: true, .. } | Is::Reload { other_account: true, .. } | Is::Restart { other_account: true, .. } => "other_account",
        Is::Reload { several: true, .. } | Is::Restart { several: true, .. } => "several",
        Is::JobText { beyond_author: true } => "beyond_author",
        Is::NewNote { pinned: true } => "pinned",
        Is::App { listed: false } => "unlisted",
        Is::Setting { window: true, .. } => "window",
        Is::Setting { guarded: true, .. } | Is::HarnessSetting { guarded: true, .. } => "guarded",
        Is::HarnessSetting { weakens: true, .. } => "weakens",
        Is::Extent { wide: true } => "wide",
        _ => "plain",
    }
}

/// Where a difference is: nothing if it is everywhere, else about what and how far away.
pub fn place(command: CommandName, found: &BTreeSet<(Reach, &'static str)>) -> String {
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

/// The `settings` of a workspace file as v1 writes it (`persist.odin`): only what differs from the level.
pub fn saved(settings: &Settings) -> Value {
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
