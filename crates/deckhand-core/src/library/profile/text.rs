//! The texts a profile can begin from and changes of individual fields in the user's file.

use std::sync::LazyLock;

use super::{
    super::{
        head::{self, Field, Head, Of, ProfileSays, Value},
        scope::Scope,
    },
    bad,
};
use crate::{engine::Cx, ledger::Image, model::place::Place};
use deckhand_protocol::{
    command::library::{AgentProfileCreate, ProfileFields, ProfileTemplate},
    error::{ErrorCode, Refusal},
    text::{Line, Sha256},
    which::OrAll,
};

pub(super) const BASE: Field = Field(&["deckhandBase"]);
const MAX_BYTES: usize = 64 * 1024;

pub(in crate::library) struct Role {
    pub name: &'static str,
    pub is_on: bool,
    pub text: &'static str,
    pub fields: ProfileFields,
    hash: Sha256,
}
impl Role {
    /// The generated, editable part alone. The rules that hold even after edits belong to the start.
    fn new(name: &'static str, is_on: bool, text: &'static str) -> Self {
        let says = ProfileSays::read(text, name, &Place::new("/").expect("root"));
        assert!(says.problems.is_empty() && says.fields.mode.is_some() && says.scope == Ok(Scope::default()));
        Self { name, is_on, text, fields: says.fields, hash: hash(text) }
    }
    /// An unchanged copy from a previous version follows the shipped text, not the old bytes on the disk.
    pub fn edited(&self, text: &str) -> bool {
        if text == self.text {
            return false;
        }
        let Some(base) = base(text) else { return true };
        let original = Head::read(text, Of::Profile).expect("it has a base").with(BASE, None);
        hash(&original) != base
    }
    /// The first differing line for the list. The editor gets both whole texts for the full comparison.
    pub fn update(&self, text: &str, show: bool) -> Option<Line> {
        if base(text)? == self.hash {
            return None;
        }
        let mut why = String::from("A newer starting point is available.");
        if show {
            let original = Head::read(text, Of::Profile).ok()?.with(BASE, None);
            let same = original.lines().zip(self.text.lines()).take_while(|(a, b)| a == b).count();
            let first = |text: &str| deckhand_files::secrets::hidden(text).lines().nth(same).unwrap_or_default().chars().take(120).collect::<String>();
            why.push_str(&format!(" Line {}: - {}  + {}", same + 1, first(&original), first(self.text)));
        }
        Some(Line::cleaned(&why))
    }
    /// The first edit pins the starting point. Further edits keep that pin across updates.
    pub fn marked(&self, was: Option<&str>, text: &str) -> Result<String, Refusal> {
        let previous = was.filter(|it| self.edited(it)).and_then(base).unwrap_or(self.hash);
        let started = if text == self.text { self.hash } else { previous };
        changed(text, BASE, Some(Value::Plain(started.to_string())))
    }
}
fn hash(text: &str) -> Sha256 {
    Image::of_text(text.as_bytes()).hash()
}
fn base(text: &str) -> Option<Sha256> {
    Head::read(text, Of::Profile).ok()?.one_line(BASE).ok()??.parse().ok()
}

pub(in crate::library) static ROLES: LazyLock<[Role; 5]> = LazyLock::new(|| {
    macro_rules! shipped {
        ($name:literal, $on:literal) => {
            Role::new($name, $on, include_str!(concat!(env!("CARGO_MANIFEST_DIR"), "/../../schema/v2/agent/pi/lib/agent-defaults/", $name, ".md")))
        };
    }
    [shipped!("worker", true), shipped!("reviewer", true), shipped!("researcher", true), shipped!("simplifier", true), shipped!("explorer", false)]
});
pub(in crate::library) fn role(name: &str) -> Option<&'static Role> {
    ROLES.iter().find(|it| it.name == name)
}

/// Omission of the mode in an override keeps the starting point's mode. A bad one has already become read-only.
pub(in crate::library) fn fields(name: &str, file: Option<&ProfileSays>) -> ProfileFields {
    let Some(role) = role(name) else { return file.map(|it| it.fields.clone()).unwrap_or_default() };
    let Some(file) = file else { return role.fields.clone() };
    let mut fields = file.fields.clone();
    fields.mode = fields.mode.or_else(|| role.fields.mode.clone());
    fields.thinking = fields.thinking.or_else(|| role.fields.thinking.clone());
    fields.other_provider = fields.other_provider.or(role.fields.other_provider);
    fields
}

/// A create template is a suggestion, not a role or a source of rights after the file is made.
fn starters() -> Vec<(ProfileTemplate, &'static str)> {
    use head::{READS, WRITES};
    let make = |name, title, description, mode, thinking: Option<&str>, tools: &[&str], body| {
        let tools: Vec<_> = tools.iter().map(|it| Line::cleaned(it)).collect();
        let fields = ProfileFields {
            description: Some(Line::cleaned(description)),
            mode: Some(Line::cleaned(mode)),
            thinking: thinking.map(Line::cleaned),
            model: Some(Line::cleaned("inherit")),
            tools: tools.try_into().ok().map(|tools| OrAll::This(deckhand_protocol::which::TheseTools { tools })),
            ..ProfileFields::default()
        };
        (ProfileTemplate { template: Line::cleaned(name), title: Line::cleaned(title), fields }, body)
    };
    let mut all = vec![make("blank", "Blank", "A new profile.", WRITES, None, &[], "Describe the task, its limits and how to report the result.")];
    for role in ROLES.iter() {
        let template = ProfileTemplate { template: Line::cleaned(role.name), title: Line::cleaned(role.name), fields: role.fields.clone() };
        all.push((template, Head::read(role.text, Of::Profile).expect("a shipped profile").body()));
    }
    let writes = &["read", "search", "edit", "execute"];
    let mut audit = make(
        "security-auditor",
        "Security auditor",
        "Review trust boundaries.",
        READS,
        Some("high"),
        &["read", "search", "execute"],
        "Review trust boundaries and report evidenced findings with locations and severity.",
    );
    audit.0.fields.other_provider = Some(true);
    all.extend([
        audit,
        make(
            "test-writer",
            "Test writer",
            "Test changes and edge cases.",
            WRITES,
            Some("medium"),
            writes,
            "Reproduce the failure first. Write deterministic checks for the contract and report their results.",
        ),
        make(
            "3d-artist",
            "3D artist",
            "Work on geometry, materials and lighting.",
            WRITES,
            Some("medium"),
            &[],
            "Inspect the scene, scale and lighting before editing. Verify the result and list the objects changed.",
        ),
        make(
            "docs-writer",
            "Documentation writer",
            "Keep documentation accurate.",
            WRITES,
            Some("medium"),
            &["read", "search", "edit"],
            "Check every command, option and example against the source. Explain the result concisely.",
        ),
        make("migration-worker", "Migration worker", "Migrate incrementally.", WRITES, Some("high"), writes, "Work in compatible steps. Check each one and report remaining risks."),
    ]);
    all
}
pub(in crate::library) fn templates() -> Vec<ProfileTemplate> {
    starters().into_iter().map(|(it, _)| it).collect()
}

pub(super) fn create(cx: &Cx<'_>, request: &AgentProfileCreate) -> Result<String, Refusal> {
    request.check().map_err(bad)?;
    let name = request.template.as_ref().map_or("blank", Line::as_str);
    let (template, body) = starters().into_iter().find(|(it, _)| it.template.as_str() == name).ok_or_else(|| bad("There is no such profile template."))?;
    let body = request.body.as_ref().map_or(body, |it| it.as_str());
    let named = changed("", Field::NAME, Some(Value::Text(request.role.to_string())))?;
    let text = patch(cx, &named, &template.fields, None)?;
    let text = patch(cx, &text, request.fields.as_ref().expect("checked"), None)?;
    Ok(text + body)
}

pub(super) fn changed(text: &str, key: Field, value: Option<Value>) -> Result<String, Refusal> {
    Ok(Head::read(text, Of::Profile).map_err(bad)?.with(key, value.as_ref()))
}

/// Only selected fields are touched. An empty server list means none; no list means the adapter decides.
pub(super) fn patch(cx: &Cx<'_>, raw: &str, fields: &ProfileFields, was: Option<&Scope>) -> Result<String, Refusal> {
    let mut text = raw.to_owned();
    let mut set = |key, value| -> Result<(), Refusal> {
        text = changed(&text, key, value)?;
        Ok(())
    };
    for (key, word) in [(Field::DESCRIPTION, &fields.description), (Field::MODE, &fields.mode), (Field::MODEL, &fields.model), (Field::THINKING, &fields.thinking)] {
        if let Some(it) = word {
            if key == Field::MODE && !matches!(it.as_str(), head::READS | head::WRITES) {
                return Err(bad("The mode must be writer or read-only."));
            }
            set(key, (!it.as_str().is_empty()).then(|| Value::Text(it.to_string())))?;
        }
    }
    for (key, flag) in [(Field::BACKGROUND, fields.background), (Field::OTHER_PROVIDER, fields.other_provider), (Field::MAY_START_AGENTS, fields.may_start_agents)] {
        if let Some(flag) = flag {
            set(key, Some(Value::Plain(flag.to_string())))?;
        }
    }
    if let Some(ms) = fields.timeout_ms {
        set(Field::TIMEOUT_MS, (ms.get() > 0).then(|| Value::Plain(ms.get().to_string())))?;
    }
    let list = |items: &[Line]| Value::List(items.iter().map(ToString::to_string).collect());
    for (key, items) in [(Field::FALLBACK_MODELS, &fields.fallback_models), (Field::WITHOUT_TOOLS, &fields.without_tools), (Field::MCP_SERVERS, &fields.mcp_servers)] {
        if let Some(items) = items {
            set(key, Some(list(items)))?;
        }
    }
    if let Some(skills) = &fields.skills {
        set(Field::SKILLS, Some(Value::List(skills.iter().map(ToString::to_string).collect())))?;
    }
    if let Some(tools) = &fields.tools {
        set(
            Field::TOOLS,
            match tools {
                OrAll::All(_) => None,
                OrAll::This(these) => Some(list(these.tools.as_slice())),
            },
        )?;
    }
    if let Some(harnesses) = &fields.harnesses {
        set(
            Field::HARNESSES,
            match harnesses {
                OrAll::All(_) => None,
                OrAll::This(these) => Some(Value::List(these.harnesses.as_slice().iter().map(ToString::to_string).collect())),
            },
        )?;
    }
    if let Some(projects) = &fields.projects {
        set(Field::FOLDERS, Scope::profile_folders(cx, projects, was)?)?;
    }
    Ok(text)
}

pub(super) fn check(cx: &Cx<'_>, role: &str, text: &str, was: Option<&ProfileSays>) -> Result<(), Refusal> {
    size(text)?;
    let home = cx.model.engine.home().ok_or_else(|| bad("No home folder."))?;
    let says = ProfileSays::read(text, role, home);
    if let Some(problem) = says.problems.iter().find(|problem| !was.is_some_and(|old| old.problems.contains(problem))) {
        return Err(bad(problem));
    }
    Ok(())
}

pub(super) fn size(text: &str) -> Result<(), Refusal> {
    if text.len() > MAX_BYTES {
        return Err(Refusal::new(ErrorCode::TooLarge, "A profile is at most 64 KiB."));
    }
    Ok(())
}
