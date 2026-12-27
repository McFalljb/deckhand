//! Claude Code's status line in a tab of Deckhand's. Claude Code tells it how much of the plan is used, and nobody else: so Deckhand's own
//! stands there, which passes that on (`deckhand statusline`) and shows the user's own in its place.
//!
//! **Nothing is written into the user's settings.** It is a flag of the start (`--settings`), and whose status line it would have been is
//! read from the same files as Claude Code reads, as they go one over the other: the account's, the project's, its local ones, then the
//! flag, and what the company manages over all of them. Where Claude Code would run none, or the user chose one in a flag, theirs stays.

use deckhand_files::parsers::shell;
use serde_json::{Map, Value, json};

use crate::{
    engine::io::files::{Files, Kind, Over, Thing},
    model::place::{Place, Way},
};

type Object = Map<String, Value>;

/// What stands in the tab's environment for the status line of the user's, if this core doesn't answer: always, also empty, so that none is
/// inherited.
pub const USERS_FOOTER: &str = "DECKHAND_STATUSLINE_USER";
/// What is larger isn't looked into.
const FILE_MAX: usize = 1 << 20;
/// Files in `managed-settings.d`.
const MANAGED_MAX: usize = 32;

/// A tab of Claude Code's, as it is started.
#[derive(Debug, Clone, Copy)]
pub struct ClaudeTab<'a> {
    /// The user's, with those that they have for all tabs.
    pub flags: &'a [String],
    /// `CLAUDE_CODE_RESTRICTED`, as its environment will have it.
    pub restricted: Option<&'a str>,
    /// Its account's.
    pub home: &'a Place,
    pub folder: Option<&'a Place>,
    /// Where the company's settings are on this system.
    pub managed: Option<&'a Place>,
    /// The program that shows Deckhand's.
    pub program: &'a Place,
}
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum StatusLine {
    /// Deckhand's stands there: with these flags in place of the tab's, and this for `USERS_FOOTER`.
    Ours { flags: Vec<String>, users_own: String },
    /// Nothing is changed, and nobody hears of its limits.
    Theirs(WhyTheirs),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyTheirs {
    /// The company set one, or lets only its own hooks run.
    Managed,
    /// `disableAllHooks`: then there is no status line either.
    HooksOff,
    /// The user's own `--settings` have one, or are a file, or can't be read.
    OwnSettings,
    /// Claude Code will refuse the `--setting-sources`.
    BadSources,
}

pub fn footer_at_start(files: &mut dyn Files, tab: &ClaudeTab<'_>) -> StatusLine {
    match wraps(files, tab) {
        Ok(flags) => StatusLine::Ours { flags, users_own: users_footer(files, tab).unwrap_or_default() },
        Err(why) => StatusLine::Theirs(why),
    }
}
/// The command of the user's own status line, as their settings are now. A tab that began with Deckhand's shows it for as long as it runs,
/// also once nobody listens to its limits any more.
pub fn users_footer(files: &mut dyn Files, tab: &ClaudeTab<'_>) -> Option<String> {
    Some(command_of(&settings_of(files, tab)?)?.to_owned()).filter(|command| command.trim() != ours(tab) && !command.contains('\0'))
}

fn wraps(files: &mut dyn Files, tab: &ClaudeTab<'_>) -> Result<Vec<String>, WhyTheirs> {
    let sources = Sources::of(tab).ok_or(WhyTheirs::BadSources)?;
    let managed = tab.managed.map(|folder| managed(files, folder)).unwrap_or_default();
    if managed.iter().any(|it| it.contains_key("statusLine") || is_set(it, "allowManagedHooksOnly") == Some(true)) {
        return Err(WhyTheirs::Managed);
    }
    let own = last_value(tab.flags, "--settings");
    let flag = match &own {
        // (one that is a path is Claude Code's to read)
        Some(given) => Some(given.value.and_then(|value| parse(value.as_bytes())).filter(|it| !it.contains_key("statusLine")).ok_or(WhyTheirs::OwnSettings)?),
        None => None,
    };
    let of_files = sources.files(tab).into_iter().rev().filter_map(|file| read(files, &file)).collect::<Vec<_>>();
    let is_off = managed.iter().any(|it| is_set(it, "disableAllHooks") == Some(true)) || flag.iter().chain(&of_files).find_map(|it| is_set(it, "disableAllHooks")) == Some(true);
    if is_off {
        return Err(WhyTheirs::HooksOff);
    }
    let mut settings = flag.unwrap_or_default();
    settings.insert("statusLine".into(), Value::Object(as_it_was(settings_of(files, tab).unwrap_or_default(), &ours(tab))));
    let settings = Value::Object(settings).to_string();
    let mut flags = tab.flags.to_vec();
    match own {
        Some(Given { at, is_joined: true, .. }) => flags[at] = format!("--settings={settings}"),
        Some(Given { at, .. }) => flags[at + 1] = settings,
        None => drop(flags.splice(0..0, ["--settings".into(), settings])),
    }
    Ok(flags)
}
/// Deckhand's status line with what the user's says of its place, so that the footer stays where it was.
fn as_it_was(users: Object, command: &str) -> Object {
    let mut it = Object::from_iter([("type".into(), json!("command")), ("command".into(), json!(command))]);
    if command_of(&users).is_none() {
        return it;
    }
    let number = |key: &str| users.get(key).and_then(Value::as_f64);
    let padding = number("padding").map(|it| json!(it.clamp(-1000.0, 1000.0) as i64));
    let refresh = number("refreshInterval").filter(|it| *it >= 1.0).map(|it| json!(it.min(86400.0) as i64));
    let hides = is_set(&users, "hideVimModeIndicator").map(|it| json!(it));
    for (key, value) in [("padding", padding), ("refreshInterval", refresh), ("hideVimModeIndicator", hides)] {
        it.extend(value.map(|value| (key.into(), value)));
    }
    it
}
fn ours(tab: &ClaudeTab<'_>) -> String {
    format!("{} statusline", shell::quote(tab.program.told().as_str()))
}
fn command_of(status_line: &Object) -> Option<&str> {
    let is_command = status_line.get("type").and_then(Value::as_str) == Some("command");
    status_line.get("command").and_then(Value::as_str).filter(|command| is_command && !command.trim().is_empty())
}
/// `statusLine` as the user's files have it together: each key of a later one goes over the same of one before.
fn settings_of(files: &mut dyn Files, tab: &ClaudeTab<'_>) -> Option<Object> {
    let mut all: Option<Object> = None;
    for file in Sources::of(tab)?.files(tab) {
        if let Some(Value::Object(its)) = read(files, &file).and_then(|mut it| it.remove("statusLine")) {
            all.get_or_insert_default().extend(its);
        }
    }
    all
}

/// Which of the user's files Claude Code reads for a tab.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Sources {
    user: bool,
    project: bool,
    local: bool,
}
impl Sources {
    /// `None`: Claude Code would refuse what the flag says, so nobody knows.
    fn of(tab: &ClaudeTab<'_>) -> Option<Self> {
        let none = Self { user: false, project: false, local: false };
        let mut it = Self { user: true, project: true, local: true };
        if let Some(given) = last_value(tab.flags, "--setting-sources") {
            it = none;
            for source in given.value?.split(',').map(str::trim) {
                match source {
                    "user" => it.user = true,
                    "project" => it.project = true,
                    "local" => it.local = true,
                    "" if given.value.is_some_and(|all| all.trim().is_empty()) => {}
                    _ => return None,
                }
            }
        }
        let is_truthy = |it: &str| ["1", "true", "yes", "on"].contains(&&*it.trim().to_lowercase());
        let is_restricted = tab.restricted.is_some_and(is_truthy) || tab.flags.iter().any(|flag| flag == "--restricted");
        Some(if is_restricted { none } else { it })
    }
    /// In the order in which each goes over those before.
    fn files(self, tab: &ClaudeTab<'_>) -> Vec<Place> {
        let in_folder = |name: &str| tab.folder.and_then(|folder| folder.inside(name));
        let user = tab.home.inside("settings.json").filter(|_| self.user);
        let project = in_folder(".claude/settings.json").filter(|_| self.project);
        let local = in_folder(".claude/settings.local.json").filter(|_| self.local);
        [user, project, local].into_iter().flatten().collect()
    }
}

struct Given<'a> {
    at: usize,
    /// `None`: nothing comes after the flag.
    value: Option<&'a str>,
    /// `--flag=value`
    is_joined: bool,
}
/// The last one counts.
fn last_value<'a>(flags: &'a [String], name: &str) -> Option<Given<'a>> {
    let joined = |flag: &'a String| flag.strip_prefix(name).and_then(|rest| rest.strip_prefix('='));
    let (mut found, mut at) = (None, 0);
    while let Some(flag) = flags.get(at) {
        if flag == name {
            found = Some(Given { at, value: flags.get(at + 1).map(String::as_str), is_joined: false });
            at += 1;
        } else if let Some(value) = joined(flag) {
            found = Some(Given { at, value: Some(value), is_joined: true });
        }
        at += 1;
    }
    found
}
fn managed(files: &mut dyn Files, folder: &Place) -> Vec<Object> {
    let more = folder.inside("managed-settings.d").and_then(|folder| Some((files.page(&folder, None, 1000).ok()?, folder)));
    let more = more.into_iter().flat_map(|(page, folder)| {
        let is_one = |(name, is): &(Way, Thing)| is.kind == Kind::File && name.text().is_some_and(|name| name.ends_with(".json") && !name.starts_with('.'));
        page.entries.into_iter().filter(is_one).filter_map(move |(name, _)| name.from(&folder)).take(MANAGED_MAX).collect::<Vec<_>>()
    });
    let all: Vec<_> = folder.inside("managed-settings.json").into_iter().chain(more).collect();
    all.iter().filter_map(|file| read(files, file)).collect()
}
/// A link is followed: many keep their settings elsewhere. What isn't a file isn't waited for, and what isn't JSON says nothing.
fn read(files: &mut dyn Files, file: &Place) -> Option<Object> {
    parse(&files.read(file, FILE_MAX, Over::Refuse).ok()?.bytes)
}
fn parse(json: &[u8]) -> Option<Object> {
    serde_json::from_slice(json).ok()
}
fn is_set(of: &Object, key: &str) -> Option<bool> {
    of.get(key)?.as_bool()
}
