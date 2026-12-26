//! What `deckhand help` prints: the groups of commands, one group, and one command. The CLI prints it with a core and
//! without one, and the command reference is made of it, so there is no second text about a command.
//!
//! `may` says whether whoever asks may use a command: what the core lets them, or everything if there is no core to ask.
//!
//! **A group can have a guide** ([`GUIDES`]), which stands under its commands. It says what no command can say of itself:
//! which goes first, what to do about the user, what never works. What is about one command is that one's advice. So how a
//! thing is used is told by the program that runs, when somebody asks, and never costs a session anything before.

use super::{
    Arg, GROUPS, Group, Many, Need, Takes,
    given::{Named, no_command},
    names::{self, Names, Piece, Reader, pieces, sentences},
};
use crate::{command::CommandName, error::Refusal};

/// The groups that need more said than what their commands say, by their first words. References in them are as a line has them.
pub const GUIDES: &[(&str, &str)] = &[
    ("agent", include_str!("../../templates/guides/agent.md")),
    ("app", include_str!("../../templates/guides/app.md")),
    ("browser", include_str!("../../templates/guides/browser.md")),
    ("comment", include_str!("../../templates/guides/comment.md")),
    ("file", include_str!("../../templates/guides/file.md")),
    ("memory", include_str!("../../templates/guides/memory.md")),
];

/// The guide of a group, as far as it is about what the reader may use. `None` if it names none of the group's commands that
/// they may, or if nothing is left of it: then it isn't for them.
pub fn guide(group: &str, may: impl Fn(Named) -> bool) -> Option<String> {
    let (_, text) = GUIDES.iter().find(|(of, _)| *of == group)?;
    let theirs = |piece| matches!(piece, Piece::Names(Names::Named(named) | Names::Line(named, _)) if in_group(group).any(|own| own == named) && may(named));
    pieces(text).into_iter().any(theirs).then(|| names::page(text, |names| told(names, &[], &may))).filter(|guide| !guide.trim().is_empty())
}

/// How a line names something, for whoever may use it.
fn told(names: Names<'_>, args: &[Arg], may: impl Fn(Named) -> bool) -> Option<String> {
    let theirs = if let Names::Named(other) | Names::Line(other, _) = names { may(other) } else { true };
    Reader::Line.says(names, args).filter(|_| theirs)
}

/// What stands behind `deckhand help`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Topic {
    All,
    /// All commands that begin with these words, whoever may use them.
    Group(String, Vec<Named>),
    One(Named),
}
/// It is found by the name of its tool and of the command, too. `may`: only what is theirs is perhaps what they meant.
pub fn find(typed: &[String], may: impl Fn(Named) -> bool) -> Result<Topic, Refusal> {
    let plain = |text: &str| text.replace(['.', '_', '-'], " ").to_lowercase();
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed);
    let wanted = plain(typed.join(" ").trim());
    if wanted.is_empty() {
        return Ok(Topic::All);
    }
    let is = |named: &Named| plain(&named.words()) == wanted || matches!(named, Named::Command(command) if plain(command.as_str()) == wanted);
    if let Some(named) = Named::all().find(is) {
        return Ok(Topic::One(named));
    }
    let within: Vec<_> = Named::all().filter(|named| plain(&named.words()).starts_with(&format!("{wanted} "))).collect();
    if within.is_empty() {
        return Err(no_command(typed, may));
    }
    Ok(Topic::Group(wanted, within))
}

/// What is printed for `deckhand help` and these words.
pub fn help(typed: &[String], may: impl Fn(Named) -> bool) -> Result<String, Refusal> {
    let (wanted, within) = match find(typed, &may)? {
        Topic::All => return Ok(list(may)),
        Topic::One(named) => return Ok(page(named, may)),
        Topic::Group(wanted, within) => (wanted, within),
    };
    let own: Vec<_> = within.iter().copied().filter(|named| may(*named)).collect();
    // (whoever may use none of them still learns what there is)
    if own.is_empty() {
        return Ok(format!("{}\n{NOT_YOURS}\n", commands(&within)));
    }
    Ok(commands(&own) + &guide(&wanted.replace(' ', "-"), may).map_or(String::new(), |guide| format!("\n{guide}")))
}

const NOT_YOURS: &str = "You may not use this now. If you try, Deckhand says what it would take.";

/// All groups, on one screen.
pub fn list(may: impl Fn(Named) -> bool) -> String {
    let (one, group) = example();
    let ways = [
        (names::line(Named::Command(CommandName::Help), &group), "the commands of a group, and how to use them"),
        (names::line(Named::Command(CommandName::Help), &one), "one command, with its arguments and an example"),
        ("deckhand COMMAND --json".into(), "the answer as JSON"),
        ("deckhand COMMAND --args -".into(), "its arguments as JSON, from the input"),
        ("deckhand COMMAND --wait-ms MS".into(), "how long to wait for its answer"),
    ];
    let mut out = columns(&ways.map(|(line, about)| (line, about.to_string())));
    for (heading, groups) in GROUPS {
        let there: Vec<_> = groups.iter().filter(|group| in_group(group.name).any(&may)).map(|group| (group.name.to_string(), group.about(&may))).collect();
        if !there.is_empty() {
            out += &format!("\n{heading}\n{}", columns(&there));
        }
    }
    out
}

/// The commands whose first word is this.
pub fn in_group(group: &str) -> impl Iterator<Item = Named> {
    Named::all().filter(move |named| named.words().split(' ').next() == Some(group))
}

/// Several commands, a line for each: what it takes by its place, and what it does.
pub fn commands(these: &[Named]) -> String {
    let lines: Vec<_> = these.iter().map(|named| (format!("{}{}", named.words(), places(*named)), named.about().to_string())).collect();
    let one = these.first().map_or(String::new(), |named| names::line(Named::Command(CommandName::Help), &named.words()));
    format!("deckhand COMMAND\n{}\n`{one}` shows one with all its arguments and an example.\n", columns(&lines))
}

/// Everything about one command. What it says of others is left out if whoever reads it may not use those.
pub fn page(named: Named, may: impl Fn(Named) -> bool) -> String {
    let args = named.args();
    let mut rows = vec![];
    for (i, arg) in args.iter().enumerate() {
        let one_of = matches!(arg.need, Need::OneOf(_));
        // What is said of a choice is said once, behind the last of it.
        let needed = (!one_of || !args[i + 1..].iter().any(|other| other.need == arg.need)).then(|| arg.needed(args, Reader::Line));
        let is = [Some(arg.is(args, Reader::Line)), way(arg).map(Into::into), needed.clone().filter(|_| !one_of)];
        rows.push((label(arg), is.into_iter().flatten().collect::<Vec<_>>().join(" ")));
        rows.extend(needed.filter(|_| one_of).map(|needed| (String::new(), needed)));
    }
    let shown = if rows.is_empty() { String::new() } else { format!("\n{}", columns(&rows)) };
    let advice = named.entry().advice.iter().map(|advice| sentences(advice, |names| told(names, args, &may), |_| String::new()));
    let is = [named.about().to_string()].into_iter().chain(advice).filter(|text| !text.is_empty()).collect::<Vec<_>>().join("\n");
    let not_yours = if may(named) { String::new() } else { format!("\n{NOT_YOURS}\n") };
    format!("{}\n\n{is}\n{shown}\nExample:\n  {}\n{not_yours}", usage(named), names::line(named, named.entry().example))
}

/// Of the command that the entry of `help` has as its example: its words, and their first.
fn example() -> (String, String) {
    let one = Named::Command(CommandName::Help).entry().example;
    (one.into(), one.split(' ').next().unwrap_or(one).into())
}

/// `deckhand browser click <tab> [<selector>] [FLAGS]`
fn usage(named: Named) -> String {
    let must = Arg::is_always_needed;
    let mut line = names::line(named, "") + &places(named);
    for arg in named.args().iter().filter(|arg| !arg.by_place && must(arg)) {
        line += &format!(" {}", label(arg));
    }
    if named.args().iter().any(|arg| !arg.by_place && !must(arg)) { line + " [FLAGS]" } else { line }
}

/// ` <tab> [<selector>]`
fn places(named: Named) -> String {
    let places = named.args().iter().filter(|arg| arg.by_place);
    places.map(|arg| if arg.is_always_needed() { format!(" {}", label(arg)) } else { format!(" [{}]", label(arg)) }).collect()
}

/// `<tab>`, `--timeout-ms NUMBER`, `--submit[=false]`
fn label(arg: &Arg) -> String {
    if arg.by_place {
        return format!("<{}>{}", arg.name, if matches!(arg.many, Many::Again | Many::Rest) { "…" } else { "" });
    }
    let flag = format!("--{}", arg.name.replace('_', "-"));
    let value = match arg.takes {
        Takes::Mark(_) => return flag,
        Takes::Truth => return flag + "[=false]",
        Takes::Text | Takes::Line | Takes::Long | Takes::Word(_) | Takes::TextOr(_) => "TEXT",
        Takes::Path | Takes::Picture | Takes::Folder => "PATH",
        Takes::Number | Takes::Between(..) => "NUMBER",
        Takes::Time => "TIME",
        Takes::Json => "JSON",
        Takes::Numbers(names) => return format!("{flag} {}", names.join(",").to_uppercase()),
    };
    if arg.many == Many::Commas { format!("{flag} {value},{value}") } else { format!("{flag} {value}") }
}

/// What a line needs to know beyond `label`.
fn way(arg: &Arg) -> Option<&'static str> {
    match (arg.takes, arg.many) {
        (Takes::Long | Takes::Json, _) => Some("`-` reads it from the input."),
        (_, Many::Again) if !arg.by_place => Some("The flag again for each."),
        _ => None,
    }
}

/// Two columns, the first as wide as its longest.
fn columns(rows: &[(String, String)]) -> String {
    let wide = rows.iter().map(|(first, _)| first.chars().count()).max().unwrap_or(0);
    rows.iter().map(|(first, second)| format!("  {first:wide$}  {second}\n")).collect()
}

impl Group {
    /// The group in one line, with as much of what it does as this reader may.
    pub fn about(&self, may: impl Fn(Named) -> bool) -> String {
        let does: Vec<_> = self.does.iter().filter(|(_, by)| may(Named::Command(*by))).map(|(does, _)| *does).collect();
        if does.is_empty() { self.is.into() } else { format!("{}: {}", self.is, does.join(", ")) }
    }
}

impl Named {
    pub fn about(self) -> &'static str {
        match self {
            Self::Command(command) => command.about(),
            Self::Own(own) => own.about(),
        }
    }
}
