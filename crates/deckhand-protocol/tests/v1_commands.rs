//! Every command of v1 is one of v2's, or something else that does its job, or the plan dropped it. The rows are
//! those of docs/plans/rust-core-parity.toml, one on each line; what they leave open is said here.

use std::{collections::BTreeMap, fs, path::Path};

use deckhand_protocol::{command::CommandName, view::ViewName};

/// How v1's own messages to itself, and what else has no command in v2, are done there.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Now {
    /// A command that the plan had no name for.
    Command(CommandName),
    /// A message that a client sends, by its `type`, and which kind of it.
    Message(&'static str, &'static str),
    /// A fact that an integration reports.
    Fact(&'static str),
    /// The core does it by itself, and this view shows the outcome.
    Core(ViewName),
    /// Nobody asks the core for it any more.
    Elsewhere(&'static str),
    /// The plan drops it, in this section.
    Dropped(&'static str),
}
use Now::{Command, Core, Dropped, Elsewhere, Fact, Message};

const OTHERS: &[(&str, Now)] = &[
    ("app_socket", Message("hello", "app")),
    ("app_update", Message("tab.report", "app")),
    ("browser_popup_open", Message("tab.report", "popup")),
    ("browser_update", Message("tab.report", "page")),
    ("claude_restore_history", Core(ViewName::History)),
    ("claude_status_dismiss", Command(CommandName::AgentDismissBanner)),
    ("claude_typed", Fact("turn_began")),
    ("core_handover", Elsewhere("the subcommand handover of deckhand-core-serve")),
    ("focus_release", Message("facts", "")),
    ("focus_take", Message("facts", "")),
    ("fs_changed", Message("tab.report", "files")),
    ("memory_forget_block", Dropped("§3.16 A")),
    ("memory_loaded", Dropped("§3.16")),
    ("memory_nap", Dropped("§3.16 A")),
    ("memory_recall", Dropped("§3.16 A")),
    ("memory_timeline", Dropped("§3.16 A")),
    ("program_status", Core(ViewName::Tabs)),
    ("restore_session", Core(ViewName::Sessions)),
    ("restore_sidebar", Core(ViewName::Projects)),
    ("set_last_harness", Core(ViewName::Start)),
    ("set_prompt_recall", Dropped("§3.16 A")),
    ("system_appearance", Message("facts", "")),
    ("tab_exited", Core(ViewName::Tabs)),
    ("update_env", Core(ViewName::Status)),
];

struct Row {
    status: String,
    plan: Option<String>,
    now: Option<String>,
}

fn rows() -> BTreeMap<String, Row> {
    let parity = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plans/rust-core-parity.toml");
    let field = |line: &str, name: &str| Some(line.split_once(&format!("{name} = \""))?.1.split_once('"')?.0.to_string());
    let text = fs::read_to_string(parity).unwrap();
    let rows = text.lines().filter_map(|line| {
        let id = field(line.trim().strip_prefix('{')?, " id")?.strip_prefix("command:")?.to_string();
        Some((id, Row { status: field(line, "status")?, plan: field(line, "plan"), now: field(line, "v2").or_else(|| field(line, "into")) }))
    });
    rows.collect()
}

fn is_there(word: &str) -> bool {
    CommandName::from_name(word).is_some() || word.strip_prefix("view.").is_some_and(|view| ViewName::from_name(view).is_some())
}

/// The names that the plan's list has for commands and views, all of them.
#[test]
fn every_name_in_the_plans_list_is_there() {
    let parity = fs::read_to_string(Path::new(env!("CARGO_MANIFEST_DIR")).join("../../docs/plans/rust-core-parity.toml")).unwrap();
    let known = parity.split_once("known = [").unwrap().1.split_once("\n]").unwrap().0;
    let known: Vec<_> = known.split('"').skip(1).step_by(2).collect();
    // (a name without a dot is an agent's tool; those come with the agent surface)
    let missing: Vec<_> = known.iter().filter(|name| name.contains('.') && !is_there(name)).collect();
    assert!(known.len() > 300 && missing.is_empty(), "{missing:?}");
}

#[test]
fn every_v1_command_has_its_place() {
    let (rows, others) = (rows(), BTreeMap::from_iter(OTHERS.iter().copied()));
    assert!(rows.len() > 400, "only {} rows were read", rows.len());
    let mut wrong = vec![];
    for (name, row) in &rows {
        let named = row.now.iter().flat_map(|now| now.split([',', ' ', ';'])).map(|word| word.trim_matches(|c: char| !c.is_ascii_alphanumeric()));
        let (found, unknown): (Vec<_>, Vec<_>) = named.filter(|word| word.contains('.') && word.starts_with(|c: char| c.is_ascii_lowercase()) || is_there(word)).partition(|word| is_there(word));
        wrong.extend(unknown.iter().map(|word| format!("{name} has {word}, which isn't in v2")));
        let found = !found.is_empty();
        let fits = match others.get(name.as_str()) {
            Some(_) if found => Err("has a command, and a line here, too"),
            Some(Dropped(section)) if row.status != "changed by plan" || !row.plan.as_ref().is_some_and(|plan| plan.contains(section)) => Err("is dropped, but not by the plan"),
            Some(_) => Ok(()),
            None if found || row.status == "legacy" => Ok(()),
            None => Err("has no command in v2"),
        };
        if let Err(why) = fits {
            wrong.push(format!("{name} {why}: {:?}", row.now));
        }
    }
    wrong.extend(others.keys().filter(|name| !rows.contains_key(**name)).map(|name| format!("{name} isn't one of v1's")));
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// What the lines above name is there.
#[test]
fn what_does_it_instead_exists() {
    use deckhand_protocol::{agent::Fact as Told, hello::Client, message::ClientMessage, message::TabNews};
    // An unknown name and a known one without its fields are refused with different words.
    fn knows<T: serde::de::DeserializeOwned>(tag: &str, name: &str) -> bool {
        match serde_json::from_value::<T>(serde_json::json!({ tag: name })) {
            Ok(_) => true,
            Err(why) => !why.to_string().contains("unknown variant"),
        }
    }
    assert!(!knows::<Told>("fact", "no_such_fact"));
    for (command, now) in OTHERS {
        let there = match *now {
            Message("hello", kind) => knows::<Client>("kind", kind),
            Message("tab.report", kind) => knows::<ClientMessage>("type", "tab.report") && knows::<TabNews>("kind", kind),
            Message(message, _) => knows::<ClientMessage>("type", message),
            Fact(fact) => knows::<Told>("fact", fact),
            Command(_) | Core(_) | Elsewhere(_) | Dropped(_) => true,
        };
        assert!(there, "{command}: {now:?}");
    }
}
