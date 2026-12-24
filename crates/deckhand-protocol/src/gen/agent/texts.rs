//! Every text that an agent reads of the catalogue, and whether each name in it is a reference that all who read it can
//! follow. With that no text has to be made anew when an agent gets fewer tools than its harness can have.

use std::collections::BTreeSet;

use crate::{
    agent::Confinement,
    authority::{Asker, offers},
    caller::AgentRole,
    catalogue::{
        Arg, GROUPS, Need, Own, Takes,
        given::{self, Named},
        names::{Names, Piece, pieces},
        tools::{self, INSTRUCTIONS, Profile, Tool},
    },
    command::CommandName,
    error::ErrorCode,
    r#gen::catalogue::{Nowhere, cached},
    policy::{Act, AgentRights, Capability, Control, Decision, Level, Policies, Policy, PolicyAct, PolicyCapability, PolicyChange, PolicyControl, PolicyReach, Reach},
};

/// Who reads a text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum For {
    /// Whoever asks for help on it. A command that they may not use is still one that there is.
    Help,
    /// Every agent that is offered the tool.
    Tool(Tool),
    /// Whoever is told what to do next. What they can't do is left out, or said of the user.
    Each,
}

pub fn problems() -> Vec<String> {
    let mut found = vec![];
    let mut hold = |of: &str, text: &str, about: Option<Tool>, args: &[Arg], reader: For| found.extend(of_text(text, about, args, reader).into_iter().map(|problem| format!("{of}: {problem}")));
    for named in Named::all() {
        let about = if let Named::Command(command) = named { Some(Tool::Command(command)) } else { None };
        texts(named.about(), &[], named.args()).for_each(|text| hold(&named.words(), text, about, named.args(), For::Help));
    }
    for (group, about) in GROUPS.iter().flat_map(|(_, groups)| *groups) {
        hold(group, about, None, &[], For::Help);
    }
    let mut names = BTreeSet::new();
    for tool in Profile::all().flat_map(Profile::tools).filter(|tool| names.insert(tool.name())) {
        texts(tool.about(), tool.advice(), tool.args()).for_each(|text| hold(&format!("the tool {}", tool.name()), text, Some(tool), tool.args(), For::Tool(tool)));
    }
    hold("the instructions", INSTRUCTIONS, None, &[], For::Each);
    for code in ErrorCode::ALL {
        hold(code.as_str(), code.next_step().say, None, &[], For::Each);
    }
    found
}

fn texts(about: &'static str, advice: &'static [&'static str], args: &'static [Arg]) -> impl Iterator<Item = &'static str> {
    let of_arg = |arg: &'static Arg| {
        let without = if let Need::May(says) | Need::OneOf(says) = arg.need { Some(says) } else { None };
        [arg.about].into_iter().chain(without)
    };
    [about].into_iter().chain(advice.iter().copied()).chain(args.iter().flat_map(of_arg))
}

/// What is wrong with a text about something that has these arguments.
pub fn of_text(text: &str, about: Option<Tool>, args: &[Arg], reader: For) -> Vec<String> {
    let mut found = vec![];
    for piece in pieces(text) {
        match piece {
            Piece::Text(_) => {}
            Piece::Nothing(name) => found.push(format!("“{name}” names nothing in: {text}")),
            Piece::Names(Names::Arg(name)) if args.iter().any(|arg| arg.name == name) => {}
            Piece::Names(Names::Arg(name)) => found.push(format!("it has no argument “{name}”, as it says in: {text}")),
            Piece::Names(names) => found.extend(unfit(names, reader).map(|why| format!("{why}: {text}"))),
        }
    }
    found.extend(by_hand(text, args, &values(about, args)).into_iter().map(|name| format!("“{name}” is written by hand in: {text}")));
    found
}

/// Why not everybody who reads it can use what is named.
fn unfit(names: Names<'_>, reader: For) -> Option<String> {
    let line = if let Names::Line(named, rest) = names { Some((named, rest)) } else { None };
    if let Some((named, rest)) = line
        && let Err(why) = works(named, rest)
    {
        return Some(format!("the line for `{}` doesn't work: {why}", named.words()));
    }
    let named = match (names, reader) {
        (Names::Named(Named::Command(command)) | Names::Line(Named::Command(command), _), _) if command.entry().is_none() && reader != For::Each => {
            return Some(format!("agents don't have `{command}`"));
        }
        (Names::Tool(tool), For::Help) => return Some(format!("`{}` is no command", tool.name())),
        (_, For::Help | For::Each) => return None,
        (Names::Named(Named::Command(command)), _) if command.entry().is_some_and(|entry| entry.native) => Tool::Command(command),
        // Its name is another text with a shell than without one.
        (Names::Named(named), _) => return Some(format!("`{0}` is no tool, so give the whole line: {{deckhand {0} …}}", named.words())),
        (Names::Tool(tool), _) => tool,
        (Names::Line(Named::Command(command), _), _) => Tool::Command(command),
        (Names::Line(Named::Own(own), _), _) => return Some(format!("`deckhand {}` takes a shell", own.word())),
        (Names::Arg(_), _) => return None,
    };
    let For::Tool(tool) = reader else { return None };
    let has = |profile: Profile, named| profile.tools().contains(&named) || line.is_some() && (profile.shell || tools::line(Tool::Run, &typed(line), Some("a text"), &Nowhere).is_ok());
    let lacks = Profile::all().find(|profile| profile.tools().contains(&tool) && !has(*profile, named));
    let lacks = lacks.map(|profile| format!("{profile:?}")).or_else(|| kept_from(tool, named));
    lacks.map(|who| format!("not everybody who has {} can use {}: {who}", tool.name(), named.name()))
}

fn typed(line: Option<(Named, &str)>) -> String {
    line.map_or(String::new(), |(named, rest)| crate::catalogue::names::line(named, rest))
}

fn works(named: Named, rest: &str) -> Result<(), String> {
    let given = given::split(rest).and_then(|typed| given::words(named.args(), &typed, &Nowhere));
    let sent = given.and_then(|given| if let Named::Command(command) = named { given::command(command, given, &Nowhere).map(drop) } else { Ok(()) });
    sent.map_err(|why| why.message().into())
}

/// Somebody who is offered the one tool and not the other, whatever the user or whoever started them has set.
fn kept_from(tool: Tool, other: Tool) -> Option<String> {
    let may = |rights: &AgentRights, tool: Tool| match tool {
        Tool::Command(command) => offers(Asker::Agent(rights), command),
        // (the harness's own: `Profile::tools` says who has them)
        Tool::Read | Tool::Run | Tool::Local(_) => true,
    };
    each_agent().iter().find(|(_, rights)| may(rights, tool) && !may(rights, other)).map(|(who, _)| who.clone())
}

/// Agents of each role, level and confinement, and each of them with one thing less. Whatever refuses a command refuses it
/// by itself, so several things less take away nothing that one of them doesn't.
fn each_agent() -> &'static [(String, AgentRights)] {
    static ALL: std::sync::LazyLock<Vec<(String, AgentRights)>> = std::sync::LazyLock::new(|| {
        let mut all = vec![];
        for (role, level) in AgentRole::ALL.iter().flat_map(|role| Level::ALL.iter().map(|level| (*role, *level))) {
            for change in std::iter::once(None).chain(changes(role).map(Some)) {
                let mut policies = Policies::new(Policy::preset(level));
                let who = format!("{role:?} on {level:?} with {change:?}");
                if let Some(change) = change {
                    policies.change(None, change).expect("each of these can be set everywhere");
                }
                for (confinement, shell) in Confinement::ALL.iter().flat_map(|confinement| [(*confinement, true), (*confinement, false)]) {
                    all.extend(policies.rights(None, role, confinement, shell).map(|rights| (format!("{who}, {confinement:?}, shell: {shell}"), rights)));
                }
            }
        }
        all
    });
    &ALL
}

fn changes(role: AgentRole) -> impl Iterator<Item = PolicyChange> {
    let capabilities = Capability::ALL.iter().flat_map(|capability| Decision::ALL.iter().map(|decision| (*capability, *decision)));
    let acts = Act::ALL.iter().flat_map(|act| Decision::ALL.iter().map(|decision| (*act, *decision)));
    (capabilities.map(move |(capability, decision)| PolicyChange::Capability(PolicyCapability { role, capability, decision })))
        .chain(acts.map(move |(act, decision)| PolicyChange::Act(PolicyAct { role, act, decision })))
        .chain(Control::ALL.iter().map(move |control| PolicyChange::Control(PolicyControl { role, control: *control })))
        .chain(Reach::ALL.iter().map(move |reach| PolicyChange::Reach(PolicyReach { role, reach: *reach })))
}

/// Names that aren't references: a line, a flag, a tool, and in backticks a command or an argument, too.
fn by_hand(text: &str, args: &[Arg], values: &BTreeSet<String>) -> Vec<String> {
    let plain = |name: &str| name.replace(['.', '_', '-'], " ");
    let mut found = vec![];
    for piece in pieces(text) {
        let Piece::Text(text) = piece else { continue };
        let lines = text.match_indices("deckhand ").filter(|(at, _)| text[at + 9..].starts_with(|c: char| c.is_ascii_lowercase()));
        found.extend(lines.map(|(at, _)| text[at..].split(['`', ',', '.', ':', ';']).next().unwrap_or_default().into()));
        let words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
        found.extend(words.filter(|word| word.contains('_') && is_tool(word) || word.strip_prefix("--").is_some_and(|flag| flag.starts_with(|c: char| c.is_ascii_lowercase()))).map(Into::into));
    }
    let named = |word: &str| args.iter().any(|arg| arg.name == word) || is_tool(word) || word.contains([' ', '.']) && Named::all().any(|named| plain(&named.words()) == plain(word));
    // (what stands in backticks)
    found.extend(text.split('`').skip(1).step_by(2).filter(|word| named(word) && !values.contains(*word)).map(Into::into));
    found.sort();
    found.dedup();
    found
}

/// What the arguments can be, and the fields of those that are JSON: words of their own, whatever else is called so.
fn values(about: Option<Tool>, args: &[Arg]) -> BTreeSet<String> {
    let mut values = BTreeSet::new();
    for arg in args {
        if let Takes::Word(words) = arg.takes {
            values.extend(words.iter().map(ToString::to_string));
        }
        if let Some(Tool::Command(command)) = about {
            let at = cached().at(cached().command(command), arg.into);
            values.extend(cached().words(arg, &at));
            if arg.takes == Takes::Json {
                values.extend(at.iter().flat_map(|at| cached().inside(at.schema)));
            }
        }
    }
    values
}

fn is_tool(name: &str) -> bool {
    CommandName::ALL.iter().any(|command| command.entry().is_some_and(|entry| entry.native) && command.tool_name() == name)
        || Profile::all().flat_map(Profile::tools).any(|tool| tool.name() == name)
        || Own::ALL.iter().any(|own| own.word() == name)
}
