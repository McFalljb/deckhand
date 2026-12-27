//! The skills, prompts and roles that agents get as files: one text for each, in `templates/`, and each harness's own from
//! it. A file is read by whichever agent of the harness, so it names only what all of them have; what one agent may use is
//! told by `deckhand help`, when it is asked for (`catalogue::help`).
//!
//! A text begins with its head, the lines between `---`. One that begins with a harness's name, like `pi mode: writer`, is
//! for that harness's file alone. The rest is Markdown with references in it, a page of `catalogue::names`.
//!
//! **A file can't be narrowed for the one who reads it,** so its head says what it can't do without: `needs: shell, agent.start`,
//! or `needs: nothing`. No harness reads that line. Pi's extension has it in `pi.gen.ts`, and offers nobody a page that is about
//! what they haven't got ([`needs`]). Whatever else a page names stands in a sentence that can be left out by itself.
//! The part of a role that always holds is no file in Pi: it is made when an agent starts, for that one ([`always`]).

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
const ROLES: &[Template] = templates!("roles": "explorer" Role, "researcher" Role, "reviewer" Role, "simplifier" Role, "worker" Role);

/// What stands between a role's own text, which the user can replace, and what holds whatever they write there.
const ALWAYS: &str = "<!-- always -->\n";

/// Every page that is a file, by its path in `agent/`, as the harness's plugin has it below its own folder.
pub(super) fn files() -> Files {
    let mut files = Files::new();
    for harness in Harness::ALL.iter().copied().filter(|harness| *harness != Harness::Other) {
        let mut add = |path: String, text: String| assert!(files.insert(format!("{}/{path}", harness.name()), text).is_none(), "{path} is made twice");
        for skill in SKILLS.iter().filter(|skill| skill.of == For::Everybody || harness == Harness::Pi) {
            add(format!("skills/{}/SKILL.md", skill.name), whole(harness, skill));
        }
        if harness == Harness::Pi {
            PROMPTS.iter().for_each(|prompt| add(format!("prompts/{}.md", prompt.name), whole(harness, prompt)));
            ROLES.iter().for_each(|role| add(format!("lib/agent-defaults/{}.md", role.name), format!("{}{}", head(harness, role), told(harness, role, parts(role).0))));
        }
        if harness == Harness::Claude {
            // A native agents folder has no off switch. Don't install the opt-in role there.
            for role in ROLES.iter().filter(|role| role.name != "explorer") {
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
    let lines = split(template).0.lines().filter(|line| !line.starts_with(NEEDS)).filter_map(|line| match whose(line) {
        None => Some(line.to_string()),
        Some((of, line)) => (of == harness).then(|| if line.starts_with("tools:") { told(harness, template, &line).trim_end().replace('`', "") } else { line }),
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

const NEEDS: &str = "needs: ";

/// What a page can't do without.
#[derive(Debug, Clone, PartialEq, Default)]
pub(super) struct Needed {
    pub shell: bool,
    pub names: Vec<Names<'static>>,
}

/// What a page needs, by its head and by that of each skill to which it sends its reader. `Err`: what is wrong there.
fn needed(template: &Template) -> Result<Needed, String> {
    let (mut needed, mut read, mut at) = (Needed::default(), vec![template], 0);
    while let Some(one) = read.get(at) {
        let (head, text) = split(one);
        let line = head.lines().find_map(|line| line.strip_prefix(NEEDS)).ok_or(format!("the head of {} doesn't say what it needs", one.name))?;
        for thing in line.split(", ").filter(|thing| *thing != "nothing") {
            match Names::read(thing).map(Names::bare) {
                _ if thing == "shell" => needed.shell = true,
                Some(names) if needed.names.contains(&names) => {}
                Some(names) => needed.names.push(names),
                None => return Err(format!("it needs “{thing}”, and there is no such thing")),
            }
        }
        for name in text.split("skill `").skip(1).filter_map(|rest| rest.split('`').next()) {
            let skill = SKILLS.iter().find(|skill| skill.name == name).ok_or(format!("there is no skill “{name}”"))?;
            if read.iter().all(|one| one.text != skill.text) {
                read.push(skill);
            }
        }
        at += 1;
    }
    Ok(needed)
}

/// Every page that Pi has as a file, with what it needs: skills, prompts and roles, each by its name.
pub(super) fn needs() -> Vec<(&'static str, Vec<(&'static str, Needed)>)> {
    let of = |all: &'static [Template]| all.iter().map(|template| (template.name, needed(template).expect("held by `problems`"))).collect();
    vec![("skills", of(SKILLS)), ("prompts", of(PROMPTS)), ("roles", of(ROLES))]
}

/// The names of the roles.
pub fn roles() -> impl Iterator<Item = &'static str> {
    ROLES.iter().map(|role| role.name)
}
/// The part of a role that always holds, as it is written.
pub(super) fn always(role: &str) -> &'static str {
    parts(ROLES.iter().find(|one| one.name == role).unwrap_or_else(|| panic!("there is no role {role}"))).1
}
/// The same for one agent.
pub fn told_always(role: &str, agent: Agent<'_>) -> String {
    page(always(role), |names| Reader::Agent(agent).says(names, &[]))
}

/// Every call of a tool that a text shows, with its arguments as JSON.
pub(super) fn calls() -> Vec<(Tool, &'static str)> {
    let names = all().flat_map(|(_, template)| pieces(template.text));
    names.filter_map(|piece| if let Piece::Names(Names::Call(tool, given)) = piece { Some((tool, given)) } else { None }).collect()
}

/// Role instructions travel with the desk, not with whoever happened to write them.
fn portable(head: &str, text: &str) -> bool {
    let fixed = ["openai", "anthropic", "gpt", "claude", "gemini", "codex", "opus", "sonnet", "deepseek", "qwen", "npx", "ctx7", "ssh", "rg", "cargo", "npm", "python"];
    let text = format!("{}\n{text}", head.lines().filter(|line| !line.starts_with("claude tools:")).collect::<Vec<_>>().join("\n"));
    let mut words = text.split(|c: char| !c.is_ascii_alphanumeric());
    let mut programs = text.split('`').skip(1).step_by(2).filter_map(|code| code.split_whitespace().next());
    head.lines().filter(|line| line.contains("model:") || line.contains("Models:")).eq(["pi model: inherit"])
        && !["/Users/", "/home/", "~/", "$HOME", "${HOME}"].iter().any(|name| text.contains(name))
        && !words.any(|word| fixed.contains(&word.to_ascii_lowercase().as_str()))
        && programs.all(|first| matches!(first, "git" | "deckhand" | "No" | "VERDICT:" | "file:line" | "path" | "$DECKHAND_SCRATCH" | "keep-current" | "--deep" | "restore-keys"))
}

/// What is wrong with the texts: with a name in one, or a name that some of its readers haven't got.
pub(super) fn problems() -> Vec<String> {
    let mut found = vec![];
    for (kind, template) in all() {
        let (head, text) = split(template);
        if template.of == For::Role && !portable(head, text) {
            found.push(format!("the role {} must inherit its model and not name a provider, a home or an outside program", template.name));
        }
        let mut hold = |part: &str| {
            let wrong = of_text(part, About::Nothing, &[], Kind::Page);
            // (each text is a file for Pi, and there nothing is left out)
            let lacks = pieces(part).into_iter().filter_map(|piece| match piece {
                Piece::Names(names) if wrong.is_empty() && has(Harness::Pi, template.of, names).is_none() => Some(format!("not everybody who reads it has {names:?}: {part}")),
                _ => None,
            });
            found.extend(wrong.iter().cloned().chain(lacks).map(|problem| format!("the {kind} {}: {problem}", template.name)));
        };
        head.lines().filter(|line| !line.starts_with(NEEDS)).for_each(&mut hold);
        names::parts(text).iter().for_each(|(_, _, part)| hold(part));
        let wrong = needed(template).map_or_else(|why| vec![why], |needed| text.split(ALWAYS).flat_map(|text| hangs_on(text, &needed)).collect());
        found.extend(wrong.into_iter().map(|problem| format!("the {kind} {}: {problem}", template.name)));
    }
    found
}

/// What of a page would lose its sense for somebody who has all that it needs and no more.
pub(super) fn hangs_on(text: &str, needed: &Needed) -> Vec<String> {
    let mut found = vec![];
    if text.contains("```bash") && !needed.shell {
        found.push("it has lines for a shell, and doesn't say that it needs one".into());
    }
    fn named(text: &str) -> Vec<Names<'_>> {
        pieces(text).into_iter().filter_map(|piece| if let Piece::Names(names) = piece { Some(names.bare()) } else { None }).collect()
    }
    for (kind, _, part) in names::parts(text) {
        if kind == names::Kind::Code {
            found.extend(named(&part).into_iter().filter(|names| !needed.names.contains(names)).map(|names| format!("its example shows {names:?}, and it doesn't say that it needs that: {part}")));
        }
    }
    // Of everything else only its own sentences go.
    let lines = |text: String| text.lines().filter(|line| !line.is_empty()).map(String::from).collect::<Vec<_>>();
    for left_out in named(text).into_iter().filter(|names| !needed.names.contains(names)) {
        const MARK: &str = "\u{1}";
        let marked = page(text, |names| Some(if names.bare() == left_out { MARK } else { "it" }.into()));
        let kept =
            lines(marked).into_iter().filter_map(|line| Some(names::each_sentence(&line).filter(|sentence| !sentence.contains(MARK)).collect::<Vec<_>>().join(" ")).filter(|kept| !kept.is_empty()));
        let left = lines(page(text, |names| (names.bare() != left_out).then(|| "it".into())));
        if let Some(more) = kept.into_iter().find(|line| !left.contains(line)) {
            found.push(format!("it doesn't say that it needs {left_out:?}, and without that this goes, too: {more}"));
        }
    }
    found.dedup();
    found
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_role_does_not_pick_a_model_home_or_outside_program() {
        for bad in ["Use GPT-5", "via Anthropic", "in ~/work", "see /Users/a", "run `other --help`", "run `npx`"] {
            assert!(!portable("pi model: inherit", bad), "{bad}");
        }
        assert!(!portable("pi model: mine", "Read."));
        assert!(portable("pi model: inherit", "Read `git log`."));
    }

    /// What a page has to say that it needs, and what it can name without that.
    #[test]
    fn a_page_says_what_it_cant_do_without() {
        let wrong = |needs: &'static str, text: &str| hangs_on(text, &Needed { shell: needs == "shell", names: Names::read(needs).into_iter().collect() }).len();
        // A sentence behind others goes by itself.
        assert_eq!(wrong("", "- Ask your parent. Ask with {agent.send}. Then go on.\n"), 0);
        assert_eq!(wrong("", "Ask with {agent.send}.\n\nThen go on.\n"), 0);
        // Not so the first of a paragraph, which takes the rest with it, and what is typed.
        assert_eq!((wrong("", "- Ask with {agent.send}. Then go on.\n"), wrong("agent.send", "- Ask with {agent.send}. Then go on.\n")), (1, 0));
        assert_eq!((wrong("", "## A\n\nStart {agent.start}.\n\n## B\n\nThen go on.\n"), wrong("agent.start", "## A\n\nStart {agent.start}.\n\n## B\n\nThen go on.\n")), (1, 0));
        assert_eq!((wrong("", "```\n{agent.stop {\"agent\": \"agt_5\"}}\n```\n"), wrong("agent.stop", "```\n{agent.stop {\"agent\": \"agt_5\"}}\n```\n")), (1, 0));
        assert_eq!((wrong("", "```bash\ngit status\n```\n"), wrong("shell", "```bash\ngit status\n```\n")), (1, 0));
    }
}
