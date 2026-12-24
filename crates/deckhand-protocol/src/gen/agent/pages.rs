//! The skills, prompts and roles that agents get as files: one text for each, in `templates/`, and each harness's own from
//! it. A file is read by whichever agent of the harness, so it names only what all of them have; what one agent may use is
//! told by `deckhand help`, when it is asked for (`catalogue::help`).
//!
//! A text begins with its head, the lines between `---`. One that begins with a harness's name, like `pi mode: writer`, is
//! for that harness's file alone. The rest is Markdown with references in it, a page of `catalogue::names`.

use super::{
    super::Files,
    texts::{About, Kind, of_text},
    tools::with_all,
};
use crate::{
    authority::{Agents, row},
    catalogue::{
        given::Named,
        names::{self, Names, Piece, Reader, page, pieces},
        tools::{Agent, Harness, Profile, Tool},
    },
    command::CommandName,
    policy::Control,
};

/// Whose agents read a page, and so what it can name.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum For {
    /// Every agent there is, in every harness: only what no setting takes away.
    Everybody,
    /// An ordinary agent in Pi that was given all of its tools.
    Pi,
    Atlas,
    /// An agent of its own in Pi, or one inside of Claude, which has none of Deckhand's tools.
    Role,
}

struct Template {
    name: &'static str,
    of: For,
    text: &'static str,
}

macro_rules! templates {
    ($folder:literal: $($name:literal $of:ident),* $(,)?) => {
        &[$(Template { name: $name, of: For::$of, text: include_str!(concat!("../../../templates/", $folder, "/", $name, ".md")) }),*]
    };
}
const SKILLS: &[Template] = templates!("skills": "deckhand" Everybody, "deckhand-atlas" Atlas, "adversarial-review" Pi, "delegate" Pi, "research" Pi, "simplify" Pi, "worktree-discipline" Pi);
const PROMPTS: &[Template] = templates!("prompts": "delegate" Pi, "research" Pi, "review" Pi, "simplify" Pi);
const ROLES: &[Template] = templates!("roles": "researcher" Role, "reviewer" Role, "simplifier" Role, "worker" Role);

/// What stands between a role's own text, which the user can replace, and what holds whatever they write there.
const ALWAYS: &str = "<!-- always -->\n";

/// Every page, by its path in `agent/`, as the harness's plugin has it below its own folder.
pub(super) fn files() -> Files {
    let mut files = Files::new();
    for harness in Harness::ALL.iter().copied().filter(|harness| *harness != Harness::Other) {
        let mut add = |path: String, text: String| assert!(files.insert(format!("{}/{path}", harness.name()), text).is_none(), "{path} is made twice");
        for skill in SKILLS.iter().filter(|skill| skill.of == For::Everybody || harness == Harness::Pi) {
            add(format!("skills/{}/SKILL.md", skill.name), whole(harness, skill));
        }
        if harness == Harness::Pi {
            PROMPTS.iter().for_each(|prompt| add(format!("prompts/{}.md", prompt.name), whole(harness, prompt)));
            for role in ROLES {
                let (own, always) = parts(role);
                add(format!("lib/agent-defaults/{}.md", role.name), format!("{}{}", head(harness, role), told(harness, role, own)));
                add(format!("lib/agent-footers/{}.md", role.name), told(harness, role, always));
            }
        }
        if harness == Harness::Claude {
            for role in ROLES {
                let (own, always) = parts(role);
                add(format!("agents/{}.md", role.name), format!("{}{}\n{}", head(harness, role), told(harness, role, own), told(harness, role, always)));
            }
        }
    }
    files
}

fn whole(harness: Harness, template: &Template) -> String {
    format!("{}\n{}", head(harness, template), told(harness, template, split(template).1))
}

fn split(template: &Template) -> (&'static str, &'static str) {
    template.text.strip_prefix("---\n").and_then(|text| text.split_once("\n---\n")).unwrap_or_else(|| panic!("{} has no head", template.name))
}
fn parts(role: &Template) -> (&'static str, &'static str) {
    split(role).1.split_once(ALWAYS).unwrap_or_else(|| panic!("{} doesn't say what always holds", role.name))
}

/// The head of a harness's file, with what it is told about its tools.
fn head(harness: Harness, template: &Template) -> String {
    let whose = |line: &str| Harness::ALL.iter().find_map(|harness| Some((*harness, line.strip_prefix(harness.name())?.strip_prefix(' ')?.to_string())));
    let lines = split(template).0.lines().filter_map(|line| match whose(line) {
        None => Some(line.to_string()),
        Some((of, line)) => (of == harness).then_some(line),
    });
    // (what lets an agent do without a question is for a page that every agent has)
    let unasked = if harness == Harness::Claude && template.of == For::Everybody { unasked() } else { vec![] };
    let allowed = unasked.iter().map(|rule| format!("  - {rule}"));
    let title = (!unasked.is_empty()).then(|| "allowed-tools:".to_string());
    format!("---\n{}\n---\n", lines.chain(title).chain(allowed).collect::<Vec<_>>().join("\n"))
}

/// Whether some setting lets an ordinary tab's agent use it. What looks after Deckhand itself isn't for one.
fn an_ordinary_one_may(named: Named) -> bool {
    let Named::Command(command) = named else { return true };
    !matches!(row(command).agents, Agents::Never | Agents::May { control: Control::Deckhand, .. })
}

/// What Claude doesn't ask its user about, as rules for its shell: `Does::unasked`, for an ordinary tab's agent. ` *` stands
/// for whatever follows, and for nothing. Claude takes a line apart at `;`, `&&` and the like, and asks about a file that a
/// line writes to, so no rule lets more pass than its command.
pub fn unasked() -> Vec<String> {
    let named = Named::all().filter(|named| named.entry().does.unasked() && an_ordinary_one_may(*named));
    named.map(|named| format!("Bash({}{})", names::line(named, ""), if named.args().is_empty() { "" } else { " *" })).collect()
}

/// A text, as every reader of the harness's file is told it.
fn told(harness: Harness, template: &Template, text: &str) -> String {
    page(text, |names| has(harness, template.of, names))
}

/// How a reader is told a name. `None`: some of them haven't got it.
fn has(harness: Harness, of: For, names: Names<'_>) -> Option<String> {
    let theirs = |named: Named| match (of, named) {
        (For::Everybody, Named::Command(command)) => matches!(row(command).agents, Agents::Itself),
        (For::Everybody, Named::Own(_)) => false,
        (For::Atlas, _) => true,
        (For::Pi | For::Role, named) => an_ordinary_one_may(named),
    };
    with_all(Profile { harness, shell: true }, |agent| {
        let may: Vec<CommandName> = agent.may.iter().copied().filter(|command| theirs(Named::Command(*command))).collect();
        let without_tools = of == For::Everybody || of == For::Role && harness == Harness::Claude;
        let agent = Agent { given: if without_tools { &[] } else { agent.given }, may: &may, ..agent };
        let own = matches!(names, Names::Named(named @ Named::Own(_)) | Names::Line(named @ Named::Own(_), _) if !theirs(named));
        Reader::Agent(agent).says(names, &[]).filter(|_| !own)
    })
}

fn all() -> impl Iterator<Item = (&'static str, &'static Template)> {
    [("skill", SKILLS), ("prompt", PROMPTS), ("role", ROLES)].into_iter().flat_map(|(kind, all)| all.iter().map(move |template| (kind, template)))
}

/// Every call of a tool that a text shows, with its arguments as JSON.
pub(super) fn calls() -> Vec<(Tool, &'static str)> {
    let names = all().flat_map(|(_, template)| pieces(template.text));
    names.filter_map(|piece| if let Piece::Names(Names::Call(tool, given)) = piece { Some((tool, given)) } else { None }).collect()
}

/// What is wrong with the texts: with a name in one, or a name that some of its readers haven't got.
pub(super) fn problems() -> Vec<String> {
    let mut found = vec![];
    for (kind, template) in all() {
        let (head, text) = split(template);
        let mut hold = |part: &str| {
            let wrong = of_text(part, About::Nothing, &[], Kind::Page);
            // (each text is a file for Pi, and there nothing is left out)
            let lacks = pieces(part).into_iter().filter_map(|piece| match piece {
                Piece::Names(names) if wrong.is_empty() && has(Harness::Pi, template.of, names).is_none() => Some(format!("not everybody who reads it has {names:?}: {part}")),
                _ => None,
            });
            found.extend(wrong.iter().cloned().chain(lacks).map(|problem| format!("the {kind} {}: {problem}", template.name)));
        };
        head.lines().for_each(&mut hold);
        names::parts(text).iter().for_each(|(_, _, part)| hold(part));
    }
    found
}
