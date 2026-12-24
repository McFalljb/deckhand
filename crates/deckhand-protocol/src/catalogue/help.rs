//! What `deckhand help` prints: the groups of commands, one group, and one command. The CLI prints it with a core and
//! without one, and the command reference is made of it, so there is no second text about a command.
//!
//! `may` says whether whoever asks may use a command: what the core lets them, or everything if there is no core to ask.

use super::{
    Arg, GROUPS, Many, Need, Takes,
    given::Named,
    names::{self, Reader},
};
use crate::{
    command::CommandName,
    error::{ErrorCode, Refusal},
    json,
};

/// What stands behind `deckhand help`, and what is printed for it. It is found by the name of its tool and of the command, too.
pub fn help(typed: &[String], may: impl Fn(Named) -> bool) -> Result<String, Refusal> {
    let plain = |text: &str| text.replace(['.', '_', '-'], " ").to_lowercase();
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed).join(" ");
    let wanted = plain(typed.trim());
    if wanted.is_empty() {
        return Ok(list(may));
    }
    let is = |named: &Named| plain(&named.words()) == wanted || matches!(named, Named::Command(command) if plain(command.as_str()) == wanted);
    if let Some(named) = Named::all().find(is) {
        return Ok(page(named, may(named)));
    }
    let within: Vec<_> = Named::all().filter(|named| plain(&named.words()).starts_with(&format!("{wanted} "))).collect();
    if within.is_empty() {
        return Err(Refusal::new(ErrorCode::UnknownCommand, format!("There is no command “{}”.", json::short(&typed))));
    }
    let own: Vec<_> = within.iter().copied().filter(|named| may(*named)).collect();
    // (whoever may use none of them still learns what there is)
    Ok(if own.is_empty() { format!("{}\n{NOT_YOURS}\n", commands(&within)) } else { commands(&own) })
}

const NOT_YOURS: &str = "You may not use this now. If you try, Deckhand says what it would take.";

/// All groups, on one screen.
pub fn list(may: impl Fn(Named) -> bool) -> String {
    let (one, group) = example();
    let ways = [
        (names::line(Named::Command(CommandName::Help), &group), "the commands of a group"),
        (names::line(Named::Command(CommandName::Help), &one), "one command, with its arguments and an example"),
        ("deckhand COMMAND --json".into(), "the answer as JSON"),
    ];
    let mut out = columns(&ways.map(|(line, about)| (line, about.to_string())));
    for (heading, groups) in GROUPS {
        let there = groups.iter().filter(|(group, _)| in_group(group).any(&may)).map(|(group, about)| (group.to_string(), about.to_string()));
        let there: Vec<_> = there.collect();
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

/// Everything about one command. `may`: whether whoever reads it may use it.
pub fn page(named: Named, may: bool) -> String {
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
    let args = if rows.is_empty() { String::new() } else { format!("\n{}", columns(&rows)) };
    let may = if may { String::new() } else { format!("\n{NOT_YOURS}\n") };
    format!("{}\n\n{}\n{args}\nExample:\n  {}\n{may}", usage(named), named.about(), names::line(named, named.entry().example))
}

/// Of the command that the entry of `help` has as its example: its words, and their first.
fn example() -> (String, String) {
    let one = Named::Command(CommandName::Help).entry().example;
    (one.into(), one.split(' ').next().unwrap_or(one).into())
}

/// `deckhand browser click <tab> [<selector>] [FLAGS]`
fn usage(named: Named) -> String {
    let must = |arg: &Arg| arg.need == Need::Must;
    let mut line = names::line(named, "") + &places(named);
    for arg in named.args().iter().filter(|arg| !arg.by_place && must(arg)) {
        line += &format!(" {}", label(arg));
    }
    if named.args().iter().any(|arg| !arg.by_place && !must(arg)) { line + " [FLAGS]" } else { line }
}

/// ` <tab> [<selector>]`
fn places(named: Named) -> String {
    let places = named.args().iter().filter(|arg| arg.by_place);
    places.map(|arg| if arg.need == Need::Must { format!(" {}", label(arg)) } else { format!(" [{}]", label(arg)) }).collect()
}

/// `<tab>`, `--timeout-ms NUMBER`, `--submit[=false]`
fn label(arg: &Arg) -> String {
    if arg.by_place {
        return format!("<{}>{}", arg.name, if arg.many == Many::Again { "…" } else { "" });
    }
    let flag = format!("--{}", arg.name.replace('_', "-"));
    let value = match arg.takes {
        Takes::Mark(_) => return flag,
        Takes::Truth => return flag + "[=false]",
        Takes::Text | Takes::Long | Takes::Word(_) | Takes::TextOr(_) => "TEXT",
        Takes::Path | Takes::Picture | Takes::Folder => "PATH",
        Takes::Number => "NUMBER",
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

/// Two columns. The second one of a long first one stands on a line of its own.
fn columns(rows: &[(String, String)]) -> String {
    const WIDEST: usize = 40;
    let long = |text: &str| text.chars().count();
    let wide = rows.iter().map(|(first, _)| long(first)).filter(|long| *long <= WIDEST).max().unwrap_or(0);
    let row = |(first, second): &(String, String)| {
        let gap = if long(first) > wide { format!("\n  {:wide$}", "") } else { " ".repeat(wide - long(first)) };
        format!("  {first}{gap}  {second}\n")
    };
    rows.iter().map(row).collect()
}

impl Named {
    pub fn about(self) -> &'static str {
        match self {
            Self::Command(command) => command.about(),
            Self::Own(own) => own.about(),
        }
    }
}
