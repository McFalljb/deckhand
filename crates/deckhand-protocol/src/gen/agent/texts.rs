//! Every text that an agent reads of the catalogue, and whether each name in it is a reference that leads somewhere. Who can
//! be told what isn't asked here: that is seen when a text is told (`catalogue::names`). What is held here is that a text
//! can be told at all: what a thing is said to be names only the thing itself, and an example works where it stands.

use std::collections::BTreeSet;

use crate::{
    catalogue::{
        Arg, GROUPS, Need, Own, Takes,
        given::{self, Named},
        help::{GUIDES, guide, help},
        names::{self, Names, Piece, pieces},
        tools::{self, INSTRUCTIONS, TOGETHER, Tool},
    },
    command::CommandName,
    error::ErrorCode,
    r#gen::{
        agent::{calls, pages, readers},
        catalogue::{TYPED, cached},
    },
};

/// What a text is about.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum About {
    /// A command, as such and as a tool.
    Named(Named),
    /// A tool that isn't a command.
    Tool(Tool),
    /// Deckhand, or a refusal.
    Nothing,
}

/// What a text may name.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Kind {
    /// What the thing is: it names the thing itself, the lines that it takes, and what is always there with it.
    Is,
    /// What an argument is: arguments, and lines that the thing takes. A schema has these texts, and is the same in every
    /// harness, whatever each puts before a tool's name.
    Arg,
    /// Sentences by themselves, each told to whoever has what it names: whatever agents can have.
    Sentences,
    /// The same, and what only the user can do.
    NextStep,
    /// What a line prints: commands, and lines of those that are tools, too. No tool, since the text is the same for whoever
    /// has none.
    Guide,
    /// A file for the agents of a harness: sentences, and calls of its tools.
    Page,
}

pub fn problems() -> Vec<String> {
    let mut found = vec![];
    let mut hold = |of: &str, text: &str, about: About, args: &[Arg], kind: Kind| found.extend(of_text(text, about, args, kind).into_iter().map(|problem| format!("{of}: {problem}")));
    let named = Named::all().map(|named| (named.words(), About::Named(named), named.about(), named.entry().advice, named.args()));
    let tools = Tool::all().into_iter().filter(|tool| !matches!(tool, Tool::Command(_)));
    let tools = tools.map(|tool| (format!("the tool {}", tool.name()), About::Tool(tool), tool.about(), tool.advice(), tool.args()));
    for (of, about, is, advice, args) in named.chain(tools) {
        hold(&of, is, about, args, Kind::Is);
        let then = if let About::Named(named) = about { named.entry().then } else { None };
        advice.iter().copied().chain(then.map(|(_, text)| text)).for_each(|text| hold(&of, text, about, args, Kind::Sentences));
        for arg in args {
            let without = if let Need::May(says) | Need::OneOf(says) = arg.need { Some(says) } else { None };
            [arg.about].into_iter().chain(without).for_each(|text| hold(&of, text, about, args, Kind::Arg));
        }
    }
    for group in GROUPS.iter().flat_map(|(_, groups)| *groups) {
        hold(group.name, &group.about(|_| true), About::Nothing, &[], Kind::Is);
    }
    for (group, text) in GUIDES {
        for (_, _, part) in names::parts(text) {
            hold(&format!("the guide of {group}"), &part, About::Nothing, &[], Kind::Guide);
        }
    }
    hold("the instructions", INSTRUCTIONS, About::Nothing, &[], Kind::Sentences);
    for code in ErrorCode::ALL {
        hold(code.as_str(), code.next_step().say, About::Nothing, &[], Kind::NextStep);
    }
    for one in readers::all() {
        for (group, text) in GUIDES {
            let left = guide(group, |named| one.may(named)).map_or(vec![], |told| left_over(text, &told, |named| one.may(named)));
            found.extend(left.into_iter().map(|left| format!("the guide of {group}, for {}: {left}", one.who)));
        }
    }
    found.extend(pages::problems());
    found
}

/// What a guide still says to somebody for whom it isn't: a section of it whose first name they may not use, or one without
/// a name behind such a one, and a list whose numbers have a gap. Read from the two texts, and not from how one is made.
pub fn left_over(text: &str, told: &str, may: impl Fn(Named) -> bool) -> Vec<String> {
    let mut found = vec![];
    let mut subject = None;
    for section in text.split("\n## ").skip(usize::from(!text.starts_with("## "))) {
        let heading = section.lines().next().unwrap_or_default().trim_start_matches("## ");
        let first = pieces(section).into_iter().find_map(|piece| if let Piece::Names(Names::Named(named) | Names::Line(named, _)) = piece { Some(named) } else { None });
        subject = first.or(subject);
        if let Some(named) = subject.filter(|named| !may(*named) && told.lines().any(|line| line.strip_prefix("## ") == Some(heading))) {
            found.push(format!("“{heading}” is left, and it is about `{}`", named.words()));
        }
    }
    let mut before = 0;
    for (number, line) in told.lines().filter_map(|line| Some((line.split_once(". ")?.0.parse::<u32>().ok()?, line))) {
        if number != 1 && number != before + 1 {
            found.push(format!("the step before is left out: {line}"));
        }
        before = number;
    }
    found
}

/// What is wrong with a text about something that has these arguments.
pub fn of_text(text: &str, about: About, args: &[Arg], kind: Kind) -> Vec<String> {
    let mut found = vec![];
    for piece in pieces(text) {
        match piece {
            Piece::Text(_) => {}
            Piece::Nothing(name) => found.push(format!("“{name}” names nothing in: {text}")),
            Piece::Names(names) => found.extend(unfit(names, about, args, kind).map(|why| format!("{why}: {text}"))),
        }
    }
    found.extend(by_hand(text, args, &values(about, args), kind).into_iter().map(|name| format!("“{name}” is written by hand in: {text}")));
    found
}

/// Why this can't be named here.
fn unfit(names: Names<'_>, about: About, args: &[Arg], kind: Kind) -> Option<String> {
    let itself = |tool: Tool| match about {
        About::Tool(about) => tool == about || TOGETHER.contains(&tool) && TOGETHER.contains(&about),
        About::Named(_) | About::Nothing => false,
    };
    let of_its_own = |name: String| Some(format!("not everybody who reads it has `{name}`, so say it in a sentence of its own"));
    match (names, kind) {
        (Names::Arg(name), _) => (!args.iter().any(|arg| arg.name == name)).then(|| format!("it has no argument “{name}”")),
        (Names::Named(Named::Command(command)) | Names::Line(Named::Command(command), _), _) if command.entry().is_none() => (kind != Kind::NextStep).then(|| format!("agents don't have `{command}`")),
        (Names::Line(named, rest), Kind::Is | Kind::Arg) => taken(about, named, rest).err(),
        // (the two tools that take lines give no advice that they can't follow)
        (Names::Line(named, rest), _) if matches!(about, About::Tool(Tool::Read | Tool::Run)) => taken(about, named, rest).err(),
        (Names::Tool(_) | Names::Call(..), Kind::Guide) => Some("a guide is read where there is only the command line".into()),
        (Names::Line(named, rest), Kind::Guide) => typed(named, rest).err(),
        (Names::Call(tool, given), Kind::Page) => called(tool, given).err().map(|why| format!("the call of {} doesn't work: {why}", tool.name())),
        (Names::Call(tool, _), _) => Some(format!("a call of {} is for a page", tool.name())),
        (Names::Line(named, _), _) if named.entry().native => Some(format!("`{}` is a tool, and a tool takes no line", named.words())),
        (Names::Line(named, rest), _) => typed(named, rest).err(),
        (Names::Named(named), Kind::Is | Kind::Arg) => of_its_own(named.words()),
        (Names::Tool(tool), Kind::Is) if itself(tool) => None,
        (Names::Tool(tool), Kind::Is | Kind::Arg) => of_its_own(tool.name()),
        (Names::Named(_) | Names::Tool(_), _) => None,
    }
}

/// Whether the thing that a text is about takes this line, and nothing is wrong with it.
fn taken(about: About, named: Named, rest: &str) -> Result<(), String> {
    match about {
        About::Tool(tool @ (Tool::Read | Tool::Run)) => {
            typed(named, rest)?;
            let line = names::line(named, rest);
            tools::line(tool, &line, Some("a text"), &TYPED).map(drop).map_err(|why| format!("{} doesn't take `{line}`: {}", tool.name(), why.message()))
        }
        About::Named(about) if about == named => typed(named, rest),
        About::Named(_) | About::Tool(_) | About::Nothing => Err(format!("`{}` is another command, so say it in a sentence of its own", named.words())),
    }
}

/// Whether a tool takes these arguments, written as JSON.
fn called(tool: Tool, given: &str) -> Result<(), String> {
    let given = serde_json::from_str(given).map_err(|why| why.to_string())?;
    calls::taken(tool, given).map_err(|why| why.message().into())
}

fn typed(named: Named, rest: &str) -> Result<(), String> {
    works(named, named.args(), rest).map_err(|why| format!("the line for `{}` doesn't work: {why}", named.words()))
}

/// Whether what stands behind a command's words is something that it takes, for a command of the CLI's own, too. What is
/// asked of `help` has to be there.
pub fn works(named: Named, args: &[Arg], rest: &str) -> Result<(), String> {
    let sent = given::split(rest).and_then(|typed| {
        let given = given::words(args, &typed, &TYPED)?;
        match named {
            Named::Command(CommandName::Help) => help(&typed, |_| true).map(drop),
            Named::Command(command) => given::command(command, given, &TYPED).map(drop),
            Named::Own(_) => given::values(args, given, &TYPED).map(drop),
        }
    });
    sent.map_err(|why| why.message().into())
}

/// Names that aren't references: a line, a flag, a tool, one with a harness's prefix, and in backticks a command or an
/// argument, too. A page has lines of other programs, so there a flag is ours if it stands alone in backticks and we have it.
fn by_hand(text: &str, args: &[Arg], values: &BTreeSet<String>, kind: Kind) -> Vec<String> {
    let plain = |name: &str| name.replace(['.', '_', '-'], " ");
    let mut found = vec![];
    for piece in pieces(text) {
        let Piece::Text(text) = piece else { continue };
        let lines = text.match_indices("deckhand ").filter(|(at, _)| text[at + 9..].starts_with(|c: char| c.is_ascii_lowercase()));
        found.extend(lines.map(|(at, _)| text[at..].split(['`', ',', '.', ':', ';']).next().unwrap_or_default().into()));
        let words = text.split(|c: char| !c.is_ascii_alphanumeric() && c != '_' && c != '-');
        let is_flag = |word: &str| kind != Kind::Page && word.strip_prefix("--").is_some_and(|flag| flag.starts_with(|c: char| c.is_ascii_lowercase()));
        found.extend(words.filter(|word| word.contains('_') && is_tool(word) || word.starts_with("mcp__") || is_flag(word)).map(Into::into));
    }
    let flag = |word: &str| word.strip_prefix("--").map(|flag| flag.replace('-', "_"));
    let ours = |word: &str| flag(word).is_some_and(|flag| Named::all().any(|named| named.args().iter().any(|arg| arg.name == flag)));
    let named = |word: &str| args.iter().any(|arg| arg.name == word) || is_tool(word) || word.contains([' ', '.']) && Named::all().any(|named| plain(&named.words()) == plain(word));
    // (what stands in backticks)
    found.extend(text.split('`').skip(1).step_by(2).filter(|word| (named(word) || kind == Kind::Page && ours(word)) && !values.contains(*word)).map(Into::into));
    found.sort();
    found.dedup();
    found
}

/// What the arguments can be, and the fields of those that are JSON: words of their own, whatever else is called so.
fn values(about: About, args: &[Arg]) -> BTreeSet<String> {
    let mut values = BTreeSet::new();
    for arg in args {
        if let Takes::Word(words) = arg.takes {
            values.extend(words.iter().map(ToString::to_string));
        }
        if let About::Named(Named::Command(command)) = about {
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
    Tool::all().iter().any(|tool| tool.name() == name) || Own::ALL.iter().any(|own| own.word() == name)
}
