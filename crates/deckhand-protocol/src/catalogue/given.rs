//! From what an agent typed or called to the command that is sent. The CLI, `deckhand mcp` and the tools in Pi all go
//! through here, so an argument has the same name, the same meaning and the same mistakes in each of them.
//!
//! | Step | Function |
//! |---|---|
//! | a line into its words, where no shell did it | [`split`] |
//! | the words into a command and what is left of them | [`find`], or [`found`] with what may stand before them |
//! | the rest into arguments by their names | [`words`], or [`line`] for the CLI, which takes a few of its own with every command |
//! | the arguments, from there or from a tool call, into the command | [`command`] |
//! | the last two in one, for whoever also shows the answer | [`called`], [`call`] |
//!
//! Every mistake is said with the names that the agent used, and with what would be right.
//!
//! **What a tool's schema lets through is taken here,** or refused for a reason that no schema can say, such as an id that
//! isn't one. What is taken besides is a kindness for a harness that doesn't check: the schema doesn't promise it. Each is
//! marked with *Kindness* where it is done, and `schema/smt/tool_calls.json` has calls for all of them.

use std::collections::BTreeMap;

use serde::Deserialize;
use serde_json::{Map, Value};

use super::{Arg, Does, Entry, Many, Need, Own, Takes, args, names::Reader};
use crate::{
    command::{Command, CommandName, agents::ImageData},
    error::{ErrorCode, Refusal},
    json::{self, Json, Typed},
    limits::JSON,
    number::Count,
    text::{Line, unseen},
};

/// Arguments by their names, as a tool call has them: each still as it was written. JSON that is for somebody else, like an
/// app, goes on like that (`Takes::Json`).
pub type Given = BTreeMap<String, Typed>;

/// Other names that agents have used, and the name each one stands for. The core never sees one. It is short on purpose:
/// what isn't in it is refused, with the names there are.
pub const ALIASES: &[(&str, &str)] = &[("tab_id", "tab"), ("tabId", "tab"), ("cmd", "command"), ("content", "text")];

/// What only the program knows that the agent runs or calls. An error is a sentence for the agent.
pub trait Edge {
    /// Who reads what is said of a mistake.
    fn reader(&self) -> Reader<'_>;
    /// A path as a whole one, from the folder the agent is in. One that begins with `~/` stays as it is. It isn't asked
    /// about a path in a session that the agent named: that is from the session's folder, which the core knows. An error: that
    /// folder can't be said. Then nothing is sent, since the core would take the path from another one.
    fn whole(&self, path: &str) -> Result<String, String>;
    /// What stands on the standard input, for a `-`.
    fn input(&self) -> Result<String, String>;
    fn picture(&self, path: &str) -> Result<ImageData, String>;
    /// The files of a folder, by their paths in it.
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String>;
    /// Whether these arguments, which came as JSON from the standard input, may be said again, in a mistake or in the next
    /// command. An error: something is in them that may not. (Whoever has something to hide looks at a line before it is read.)
    fn may_say(&self, _json: &str) -> Result<(), String> {
        Ok(())
    }
}

/// Stands for whoever would read files: for the examples, and for whoever reads what is said of them.
pub struct Nowhere(pub Reader<'static>);
impl Edge for Nowhere {
    fn reader(&self) -> Reader<'_> {
        self.0
    }
    fn whole(&self, path: &str) -> Result<String, String> {
        Ok(path.into())
    }
    fn input(&self) -> Result<String, String> {
        Ok("a text".into())
    }
    fn picture(&self, _: &str) -> Result<ImageData, String> {
        Ok(ImageData { mime: Line::new("image/png").expect("it is a line"), data: "iVBORw0KGgo=".into() })
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        Ok([("plugin.toml".into(), format!("# {path}"))].into())
    }
}
/// The example of a command, as the core takes it. `None`: agents don't get this command.
pub fn example(name: CommandName) -> Option<Command> {
    let entry = name.entry()?;
    let typed = Nowhere(Reader::Line);
    let given = split(entry.example).and_then(|line| words(entry.args, &line, &typed));
    Some(given.and_then(|given| command(name, given, &typed)).expect("held by `gen::catalogue::problems`"))
}

fn bad(message: impl Into<String>) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, message)
}

/// An argument, and for whom something is said of it: they read its name, and those beside it, as they give them.
#[derive(Clone, Copy)]
struct Of<'a> {
    arg: &'a Arg,
    args: &'a [Arg],
    reader: Reader<'a>,
}
impl Of<'_> {
    fn bad(self, why: impl std::fmt::Display) -> Refusal {
        bad(format!("{} {why}", self.reader.arg(self.arg)))
    }
    fn about(self) -> String {
        self.reader.text(self.arg.about, self.args)
    }
}

/// What a line names: a command of the core, or something that the CLI does by itself.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Named {
    Command(CommandName),
    Own(Own),
}

impl Named {
    pub fn all() -> impl Iterator<Item = Self> {
        super::commands().map(|(command, _)| Self::Command(command)).chain(Own::ALL.iter().map(|own| Self::Own(*own)))
    }
    pub fn words(self) -> String {
        match self {
            Self::Command(command) => command.words(),
            Self::Own(own) => own.word().into(),
        }
    }
    /// # Panics
    /// For a command that isn't one of `all`.
    pub fn entry(self) -> Entry {
        match self {
            Self::Command(command) => command.entry().expect("agents get this command"),
            Self::Own(own) => own.entry(),
        }
    }
    pub fn args(self) -> &'static [Arg] {
        match self {
            Self::Command(command) => command.entry().map_or(&[], |entry| entry.args),
            Self::Own(own) => own.entry().args,
        }
    }
}

/// The words of a line, as a shell would take it apart. Only that: a line that wants more of a shell is refused, so that
/// nobody takes a `|` for a text.
pub fn split(line: &str) -> Result<Vec<String>, Refusal> {
    let mut words = vec![];
    let mut word: Option<String> = None;
    let mut rest = line.chars().peekable();
    while let Some(c) = rest.next() {
        match c {
            _ if c.is_whitespace() => words.extend(word.take()),
            '\'' => {
                let word = word.get_or_insert_default();
                loop {
                    match rest.next() {
                        Some('\'') => break,
                        Some(c) => word.push(c),
                        None => return Err(bad("A ' is missing at the end of a text.")),
                    }
                }
            }
            '"' => {
                let word = word.get_or_insert_default();
                loop {
                    match rest.next() {
                        Some('"') => break,
                        Some('\\') if rest.peek().is_some_and(|c| "\"\\$`".contains(*c)) => word.extend(rest.next()),
                        Some('$' | '`') => return Err(bad("This isn't a shell, so $ and ` do nothing in it. Put the text between ' and '.")),
                        Some(c) => word.push(c),
                        None => return Err(bad("A \" is missing at the end of a text.")),
                    }
                }
            }
            '\\' => match rest.next() {
                Some(c) if c != '\n' => word.get_or_insert_default().push(c),
                _ => return Err(bad("A \\ at the end of a line joins it to the next one in a shell, and this is none. Write the command in one line.")),
            },
            '|' | '&' | ';' | '<' | '>' | '$' | '`' | '(' | ')' => {
                return Err(bad(format!("This isn't a shell: it takes one command, without {c}. Put a text that has it between ' and '.")));
            }
            _ => word.get_or_insert_default().push(c),
        }
    }
    words.extend(word);
    Ok(words)
}

/// Which command these words begin with, and the words after it. Never two: no command's words begin another's
/// (`gen::catalogue`).
pub fn find(typed: &[String]) -> Option<(Named, &[String])> {
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed);
    Named::all().find_map(|named| {
        let words: Vec<_> = named.words().split(' ').map(String::from).collect();
        typed.strip_prefix(&words[..]).map(|rest| (named, rest))
    })
}

/// The same for a whole line. `--json` can stand before the command, too, and means the same there.
pub fn found(typed: &[String]) -> Option<(Named, Vec<String>)> {
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed);
    let (before, typed) = typed.split_at(typed.iter().take_while(|word| word.split('=').next() == Some("--json")).count());
    find(typed).map(|(named, rest)| (named, [before, rest].concat()))
}

fn arg_of<'a>(args: &'a [Arg], name: &str) -> Option<&'a Arg> {
    let named = |name: &str| args.iter().find(|arg| arg.name == name);
    named(name).or_else(|| ALIASES.iter().find(|(alias, _)| *alias == name).and_then(|(_, name)| named(name)))
}

fn no_such(args: &[Arg], name: &str, reader: Reader<'_>) -> Refusal {
    let names: Vec<_> = args.iter().map(|arg| reader.arg(arg)).collect();
    let there = if names.is_empty() { "It takes no arguments.".into() } else { format!("There are: {}.", names.join(", ")) };
    let meant = nearest(args.iter().map(|arg| (apart(name, arg.name), reader.arg(arg))));
    bad(format!("There is no argument `{}` here. {meant}{there}", json::short(name)))
}

/// These words begin no command. What was perhaps meant is said, also if only the last word of it is there: `read` for
/// `browser read`. What stands behind the first two words isn't repeated: it can be anything. `may`: what isn't theirs isn't
/// what they meant.
pub fn no_command(typed: &[String], may: impl Fn(Named) -> bool) -> Refusal {
    let typed: Vec<_> = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed).iter().skip_while(|word| word.starts_with('-')).take_while(|word| !word.starts_with('-')).cloned().collect();
    let near = |named: Named| {
        let words = named.words();
        let each = words.split(' ').enumerate().map(|(i, word)| apart(&typed.get(i)?.to_lowercase(), word));
        let by_last = typed.first().filter(|first| words.ends_with(&format!(" {first}"))).map(|_| 1);
        (each.sum::<Option<usize>>().into_iter().chain(by_last).min(), format!("`deckhand {words}`"))
    };
    let meant = nearest(Named::all().filter(|named| may(*named)).map(near));
    let said = typed[..typed.len().min(2)].join(" ");
    Refusal::new(ErrorCode::UnknownCommand, format!("There is no command “{}”. {meant}", json::short(&said)).trim_end())
}

/// Those that are the least apart from what was given, if they are few: `Do you mean …? `
fn nearest(these: impl Iterator<Item = (Option<usize>, String)>) -> String {
    let near: Vec<_> = these.filter_map(|(apart, name)| Some((apart?, name))).collect();
    let least = near.iter().map(|(apart, _)| *apart).min();
    let names: Vec<_> = near.into_iter().filter(|(apart, _)| Some(*apart) == least).map(|(_, name)| name).collect();
    match &names[..] {
        [] => String::new(),
        [one] => format!("Do you mean {one}? "),
        [several @ .., last] if several.len() < 5 => format!("Do you mean {} or {last}? ", several.join(", ")),
        _ => String::new(),
    }
}

/// How many letters have to be changed, put in or taken out to make one of the other; its beginning is one mistake. `None` if
/// it is another word: more than a third of it is different.
fn apart(one: &str, other: &str) -> Option<usize> {
    let [one, other] = [one, other].map(|word| word.replace('-', "_").chars().collect::<Vec<_>>());
    if one.len() > 2 && one.len() < other.len() && other.starts_with(&one) {
        return Some(1);
    }
    let most = other.len().div_ceil(3);
    if one.len().abs_diff(other.len()) > most {
        return None;
    }
    let mut row: Vec<usize> = (0..=other.len()).collect();
    for (i, a) in one.iter().enumerate() {
        let mut before = std::mem::replace(&mut row[0], i + 1);
        for (j, b) in other.iter().enumerate() {
            let change = before + usize::from(a != b);
            before = row[j + 1];
            row[j + 1] = change.min(before + 1).min(row[j] + 1);
        }
    }
    Some(row[other.len()]).filter(|apart| *apart <= most && *apart < other.len())
}

/// What the CLI itself takes with every command: where an argument can begin, and so never in place of a value.
pub const WITH_ANY: &[Arg] = &[
    args::on("json", "print the answer as JSON", "as text"),
    args::may("rest", Takes::Text, "where an answer goes on that was longer than a page: what the last one ended with", "from its beginning"),
    args::may("wait_ms", Takes::Number, "how long this program waits for the answer, in milliseconds", "as long as the command may take"),
    args::may("args", Takes::Json, "all of the command's arguments as one JSON object, instead of any others", "they stand on the line"),
    args::on("help", "print the command's help, and do nothing", "it is done"),
];

/// Whether this one of them, a truth, stands on a line that something else may be wrong with.
pub fn asks(typed: &[String], name: &str) -> bool {
    typed.iter().take_while(|word| *word != "--").filter_map(|word| word.strip_prefix("--")?.strip_prefix(name)).any(|value| value.is_empty() || value.strip_prefix('=').and_then(yes) == Some(true))
}

/// A command line that was understood.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Understood {
    /// Each argument once, under its own name.
    pub given: Given,
    // Of `WITH_ANY`.
    pub json: bool,
    pub rest: Option<String>,
    pub wait_ms: Option<u64>,
    pub help: bool,
    /// All of them came as one object.
    as_object: bool,
    /// Something of it was read from the standard input.
    pub from_input: bool,
}

impl Understood {
    /// The same command as it can be typed for what comes next. If something was read from the input there is no such line, nor
    /// if it had more than `most` bytes or characters that nobody sees: then it is said in words.
    pub fn again(&self, command: CommandName, next: &Next, most: usize) -> Again {
        let mut given = self.given.clone();
        let (with, rest) = match next {
            Next::Rest(cursor) => (flag("rest", cursor), Some(flag("rest", cursor))),
            Next::After(after) if self.as_object => (format!("\"after\": {after} in its object"), None),
            Next::After(after) => (flag("after", after.as_str().unwrap_or(&after.to_string())), None),
        };
        // (what is read anew has to have it in it)
        let same_input = self.from_input && (rest.is_some() || !self.as_object);
        if let Next::After(after) = next {
            given.insert("after".into(), Typed::of(after));
        }
        let (mut places, mut flags) = (vec![], vec![]);
        if self.as_object {
            flags.push(flag("args", &serde_json::to_string(&given).expect("it is JSON")));
        } else {
            let mut in_place = true;
            for arg in command.entry().map_or(&[][..], |entry| entry.args) {
                let Some(value) = given.get(arg.name) else {
                    in_place &= !arg.by_place;
                    continue;
                };
                let words = typed_as(arg, value);
                // (what begins like a flag goes by its name, and what stands behind it keeps its place)
                if arg.by_place && in_place && !words.iter().any(|word| word.starts_with("--")) {
                    places.extend(words.iter().map(|word| for_shell(word)));
                } else {
                    flags.extend(words.iter().map(|word| if arg.takes != Takes::Json && value.text() == "true" { flag_name(arg.name) } else { flag(arg.name, word) }));
                }
            }
        }
        flags.extend(self.json.then(|| flag_name("json")));
        flags.extend(self.wait_ms.map(|ms| flag("wait_ms", &ms.to_string())));
        flags.extend(rest);
        let line = format!("deckhand {} {}", command.words(), [places, flags].concat().join(" "));
        if self.from_input || line.len() > most || line.contains(|c| unseen(c) && c != '\n') {
            return Again::Words(format!("the same command with {with}{}", if same_input { ", and with the same input" } else { "" }));
        }
        Again::Line(line)
    }
}
/// How a command is given for what comes next.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Again {
    /// It can be typed as it stands.
    Line(String),
    /// No line says it.
    Words(String),
}
impl std::fmt::Display for Again {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let (Self::Line(said) | Self::Words(said)) = self;
        f.write_str(said)
    }
}
/// What comes after an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Next {
    /// The rest of this answer, behind this cursor of whoever shows it.
    Rest(String),
    /// What the command's own list has behind it: its `after`.
    After(Value),
}
/// An argument's value, as the words that say it on a line.
fn typed_as(arg: &Arg, value: &Typed) -> Vec<String> {
    match value.read::<Value>() {
        Ok(Value::String(text)) if arg.takes != Takes::Json => vec![text],
        Ok(Value::Array(several)) if arg.many == Many::Again && arg.takes != Takes::Json => several.iter().map(|one| one.as_str().map_or(one.to_string(), Into::into)).collect(),
        _ => vec![value.text().into()],
    }
}
fn flag_name(name: &str) -> String {
    format!("--{}", name.replace('_', "-"))
}
/// (a value that begins like a flag would be taken for one, and a truth stands there only with a `=`)
fn flag(name: &str, value: &str) -> String {
    let name = flag_name(name);
    if value.starts_with('-') || is_truth(value) { for_shell(&format!("{name}={value}")) } else { format!("{name} {}", for_shell(value)) }
}
/// The word as a shell takes it for one.
fn for_shell(word: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_-./:=@%+,#".contains(&b);
    if !word.is_empty() && !word.starts_with(['#', '=']) && word.bytes().all(plain) { word.into() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

/// The arguments on a command line, by their names. Flags (`--timeout-ms 5`, `--on`, `--on=false`) and those that go by
/// their place can stand in any order, and after `--` there are no flags any more.
pub fn words(args: &[Arg], typed: &[String], edge: &impl Edge) -> Result<Given, Refusal> {
    read(args, &[], typed, edge).map(|(given, _)| given)
}
/// The same for the CLI, with its own arguments among them ([`WITH_ANY`]).
pub fn line(args: &[Arg], typed: &[String], edge: &impl Edge) -> Result<Understood, Refusal> {
    if typed == ["-h"] {
        return Ok(Understood { help: true, ..Default::default() });
    }
    let (mut given, from_input) = read(args, WITH_ANY, typed, edge)?;
    let all = given.remove("args");
    let own = values(WITH_ANY, WITH_ANY.iter().filter_map(|arg| given.remove_entry(arg.name)).collect(), edge)?;
    let is = |name: &str| own.get(name) == Some(&true.into());
    let (rest, wait_ms) = (own.get("rest").and_then(Value::as_str).map(Into::into), own.get("wait_ms").and_then(Value::as_u64));
    if wait_ms == Some(0) {
        return Err(bad("`--wait-ms` is a number of milliseconds, from 1 on."));
    }
    let mut line = Understood { json: is("json"), help: is("help"), rest, wait_ms, as_object: all.is_some(), from_input, ..Default::default() };
    if let Some(all) = all {
        if !given.is_empty() {
            return Err(bad("`--args` has all of the arguments in it, so nothing else goes with it."));
        }
        let of = Of { arg: &WITH_ANY[3], args: WITH_ANY, reader: Reader::Line };
        given = all.read().map_err(|why| of.bad(format!("isn't an object with the command's arguments: {why}.")))?;
    }
    line.given = named(args, given, Reader::Line)?.into_iter().map(|(name, value)| (name.into(), value)).collect();
    Ok(line)
}

/// A line or a call that was understood, and the command that it is.
#[derive(Debug, Clone, PartialEq)]
pub struct Called {
    pub name: CommandName,
    pub line: Understood,
    /// `None`: it asks for this command's help, and gets it whatever else is missing.
    pub command: Option<Command>,
}
/// What stands on a line behind the words of this command.
///
/// # Panics
/// For a command that agents don't get: [`find`] finds none.
pub fn called(name: CommandName, typed: &[String], edge: &impl Edge) -> Result<Called, Refusal> {
    let entry = name.entry().expect("only such a command is found");
    let line = line(entry.args, typed, edge)?;
    let has_no_next_page = match entry {
        Entry { does: Does::Reads, confirms: None, .. } => None,
        Entry { does: Does::Reads, .. } => Some("gives all of its answer at once"),
        _ => Some("would do it all again"),
    };
    if let Some(why) = has_no_next_page.filter(|_| line.rest.is_some()) {
        return Err(bad(format!("`--rest` is for the next page of an answer, and `deckhand {}` {why}.", name.words())));
    }
    let command = if line.help { None } else { Some(command(name, line.given.clone(), edge)?) };
    Ok(Called { name, line, command })
}
/// The arguments of a tool that is this command.
pub fn call(name: CommandName, given: Given, edge: &impl Edge) -> Result<Called, Refusal> {
    let command = command(name, given.clone(), edge)?;
    let given = named(Named::Command(name).args(), given, edge.reader())?.into_iter().map(|(name, value)| (name.into(), value)).collect();
    Ok(Called { name, line: Understood { given, ..Default::default() }, command: Some(command) })
}

/// `own`: arguments of the program that reads the line, which stand between those of the command. And whether the standard
/// input was read.
fn read(args: &[Arg], own: &[Arg], typed: &[String], edge: &impl Edge) -> Result<(Given, bool), Refusal> {
    // Under the names that were typed. Only what can be there more than once has several values.
    let mut given: BTreeMap<String, Vec<Typed>> = BTreeMap::new();
    let mut placed = vec![];
    let mut typed = typed.iter().peekable();
    // (whoever typed them reads what is wrong with them)
    let of = |arg| Of { arg, args, reader: Reader::Line };
    let mut from_input = false;
    let mut value_of = |arg: &Arg, text: &str| -> Result<Typed, Refusal> {
        let is_input = text == "-" && matches!(arg.takes, Takes::Long | Takes::Json);
        if is_input && from_input {
            return Err(bad("There is only one standard input, and two `-` ask for it. Give one of the two texts itself."));
        }
        from_input |= is_input;
        let text = if is_input { edge.input().map_err(bad)? } else { text.into() };
        if is_input && arg.takes == Takes::Json {
            edge.may_say(&text).map_err(bad)?;
        }
        // (whoever typed or piped a message didn't mean the end of its last line)
        let text = if is_input && !arg.whole { text.strip_suffix('\n').map_or(&text[..], |text| text.strip_suffix('\r').unwrap_or(text)) } else { &text };
        Ok(if arg.takes == Takes::Json { Typed::of(&json_or_text(Of { arg, args, reader: Reader::Line }, text)?) } else { Typed::of(&text) })
    };
    while let Some(word) = typed.next() {
        let Some(flag) = word.strip_prefix("--") else {
            placed.push(word.as_str());
            continue;
        };
        if flag.is_empty() {
            placed.extend(typed.by_ref().map(String::as_str));
            break;
        }
        let (name, value) = flag.split_once('=').map_or((flag, None), |(name, value)| (name, Some(value)));
        let name = name.replace('-', "_");
        let arg = arg_of(args, &name).or_else(|| own.iter().find(|arg| arg.name == name)).ok_or_else(|| no_such(args, &name, Reader::Line))?;
        let text = match (value, arg.takes) {
            (Some(value), _) => Some(value),
            (None, Takes::Truth | Takes::Mark(_)) => match typed.peek() {
                Some(word) if is_truth(word) => {
                    return Err(bad(format!("`--{flag} {word}` can mean two things. Write `--{flag}={word}`. If “{word}” is a text of its own, put it after `--`: `--{flag} -- {word}`.")));
                }
                _ => None,
            },
            // (what comes next can be meant as the value or as a flag, and guessing wrong does something else)
            (None, _) => match typed.next() {
                Some(value) if !is_flag(value) => Some(value.as_str()),
                Some(value) => return Err(bad(format!("A value is missing after --{flag}: {}. One that begins with -- is given like this: `--{flag}={}`.", of(arg).about(), json::short(value)))),
                None => return Err(bad(format!("A value is missing after --{flag}: {}.", of(arg).about()))),
            },
        };
        let value = text.map_or_else(|| Ok(Typed::of(&true)), |text| value_of(arg, text))?;
        let there = given.entry(name.clone()).or_default();
        there.push(value);
        if there.len() > 1 && arg.many != Many::Again {
            let once = if arg.many == Many::Commas { format!(" Give it once, with commas between several: `--{} ONE,TWO`.", name.replace('_', "-")) } else { String::new() };
            return Err(bad(format!("`{name}` is there twice.{once}")));
        }
    }
    let mut placed = placed.into_iter();
    for arg in args.iter().filter(|arg| arg.by_place) {
        // One that was given by its name has no place any more.
        if given.keys().any(|name| arg_of(args, name) == Some(arg)) {
            continue;
        }
        let these: Vec<_> = placed.by_ref().take(if matches!(arg.many, Many::Again | Many::Rest) { usize::MAX } else { 1 }).collect();
        let these = match (arg.many, &these[..]) {
            (_, []) => continue,
            (Many::Rest, several) if several.len() > 1 => vec![Typed::of(&several.join(" "))],
            (_, several) => several.iter().map(|word| value_of(arg, word)).collect::<Result<_, _>>()?,
        };
        given.insert(arg.name.into(), these);
    }
    if let Some(more) = placed.next() {
        return Err(bad(format!("“{}” is too much here. Put a text with spaces between quotes.", json::short(more))));
    }
    let one_or_all = |name: &str, mut values: Vec<Typed>| if arg_of(args, name).is_some_and(|arg| arg.many == Many::Again) { Typed::of(&values) } else { values.remove(0) };
    Ok((given.into_iter().map(|(name, values)| (name.clone(), one_or_all(&name, values))).collect(), from_input))
}

fn is_truth(word: &str) -> bool {
    ["true", "false"].iter().any(|truth| word.eq_ignore_ascii_case(truth))
}
fn is_flag(word: &str) -> bool {
    word.strip_prefix("--").is_some_and(|name| name.starts_with(|c: char| c.is_ascii_alphabetic()))
}

/// JSON that was typed. What begins like a list or an object has to be one. Any other text stands for itself. Whoever
/// types `null` means something by it, and in a call it is what is left out (`named`).
fn json_or_text(of: Of<'_>, text: &str) -> Result<Json, Refusal> {
    let wrong = |why| of.bad(format!("isn't JSON: {why}."));
    match json::read::<Json>(text.as_bytes(), JSON) {
        Ok(json) if json.text() == "null" => Err(of.bad("can't be `null`, which says nothing. Leave it out instead.")),
        Ok(json) => Ok(json),
        Err(why) if text.trim_start().starts_with(['{', '[']) => Err(wrong(why)),
        Err(_) => Json::of(&text).map_err(wrong),
    }
}

/// The arguments under their own names. Two names of one argument have to say the same. In an object `null` is what is left
/// out, whatever it is for: JSON-RPC has no `null` as params, so an app gets what it would get anyway.
pub fn named(args: &[Arg], given: Given, reader: Reader<'_>) -> Result<BTreeMap<&'static str, Typed>, Refusal> {
    let mut named: BTreeMap<&'static str, (String, Typed)> = BTreeMap::new();
    for (name, value) in given {
        let arg = arg_of(args, &name).ok_or_else(|| no_such(args, &name, reader))?;
        // (Kindness: `null` for what is left out, as many models write it.)
        if value.text() == "null" {
            continue;
        }
        if let Some((other, there)) = named.get(arg.name)
            && *there != value
        {
            return Err(bad(format!("`{other}` and `{name}` are the same argument, and say different things. Give only {}.", reader.arg(arg))));
        }
        named.insert(arg.name, (name, value));
    }
    Ok(named.into_iter().map(|(name, (_, value))| (name, value)).collect())
}

/// The command, as it is sent. Whatever is wrong is said here, before anybody is asked: a missing argument, one that isn't
/// there, one of the wrong kind.
pub fn command(name: CommandName, given: Given, edge: &impl Edge) -> Result<Command, Refusal> {
    let Some(entry) = name.entry() else {
        return Err(Refusal::new(ErrorCode::UserOnly, format!("Agents can't use `{name}`.")));
    };
    let args: Vec<_> = entry.args.iter().filter(|arg| given.contains_key(arg.name)).copied().collect();
    let mut fields = fields(entry.args, given, edge)?;
    fields.insert("type".into(), Part::Value(name.as_str().into()));
    let sent = serde_json::to_vec(&fields).expect("it is JSON");
    json::parse(&sent).map_err(|why| {
        let why = json::why(&why);
        // (what is about several fields names them itself)
        let named = || entry.args.iter().fold(format!("{why}."), |why, arg| why.replace(&format!("`{}`", arg.into), &edge.reader().arg(arg)));
        of_argument(&args, &why, edge.reader()).unwrap_or_else(|| bad(named()))
    })
}

/// What a type says of its field (`json::at`), said of the argument that went there. A word that isn't one of a type's comes
/// with those that it takes: agents don't get all that the type has, so it is those that the argument's own text names.
/// `args`: those that were given.
fn of_argument(args: &[Arg], why: &str, reader: Reader<'_>) -> Option<Refusal> {
    let (field, why) = why.strip_prefix('`')?.split_once("`: ")?;
    let is_in = |one: &str, other: &str| one.strip_prefix(other).is_some_and(|rest| rest.starts_with('.'));
    let into = |arg: &Arg| arg.into.replace("[]", "");
    // (what is wrong can be inside of it, or be what it is a part of)
    let fits: [&dyn Fn(&str) -> bool; 3] = [&|into| into == field, &|into| is_in(field, into), &|into| is_in(into, field)];
    let arg = fits.iter().find_map(|fits| args.iter().find(|arg| fits(&into(arg))))?;
    let of = Of { arg, args, reader };
    let another = why.strip_prefix("unknown variant `").and_then(|why| why.rsplit_once("`, expected "));
    let Some((word, there)) = another else { return Some(of.bad(format!("isn't right: {why}."))) };
    let quoted = |text: &str| text.split('`').skip(1).step_by(2).map(String::from).collect::<Vec<_>>();
    let there = quoted(there);
    if arg.takes == Takes::Json {
        // (its text shows the fields it has, and not each word of each)
        return Some(of.bad(format!("has `{word}` in it, where one of these goes: {}.", there.join(", "))));
    }
    let named: Vec<_> = quoted(arg.about).into_iter().filter(|word| there.contains(word)).collect();
    Some(of.bad(format!("is one of {}, and not \"{word}\".", if named.is_empty() { there } else { named }.join(", "))))
}

/// The same for what is no command of the core: of the CLI's own, or of a tool that takes a line or runs in its harness.
/// There is no type for these, so a number is what it is on the wire, a `Count`, and nothing else is asked of a text.
pub fn values(args: &[Arg], given: Given, edge: &impl Edge) -> Result<Map<String, Value>, Refusal> {
    // (JSON can write a number that no program can hold)
    let values = serde_json::to_value(fields(args, given, edge)?).map_err(|why| bad(format!("One of these can't be read: {}.", json::why(&why))))?;
    let Value::Object(values) = values else { unreachable!("fields are an object") };
    for arg in args.iter().filter(|arg| arg.takes == Takes::Number) {
        if let Some(value) = values.get(arg.into)
            && let Err(why) = Count::deserialize(value)
        {
            return Err(Of { arg, args, reader: edge.reader() }.bad(format!("can't be {value}: {}.", json::why(&why))));
        }
    }
    Ok(values)
}

/// What was given, each where it belongs.
fn fields(args: &[Arg], given: Given, edge: &impl Edge) -> Result<BTreeMap<String, Part>, Refusal> {
    let reader = edge.reader();
    let of = |arg| Of { arg, args, reader };
    let mut given = named(args, given, reader)?;
    together(args, &given, reader)?;
    complete(args, &given, reader)?;
    let in_session = given.contains_key("session");
    let mut fields = BTreeMap::new();
    let mut said: Vec<&Arg> = vec![];
    for arg in args {
        let value = match (given.remove(arg.name), arg.need) {
            (Some(value), _) => value,
            (None, Need::Usually(value)) => Typed::of(&value),
            (None, _) => continue,
        };
        let Some(value) = value_of(of(arg), &value, in_session, edge)? else { continue };
        let apart = said.iter().find(|other| exclude(arg, other));
        if apart.is_some() || put(&mut fields, arg, value).is_err() {
            let other = apart.or_else(|| said.iter().find(|other| object_of(other) == object_of(arg))).map_or("what else is given".into(), |other| reader.arg(other));
            return Err(of(arg).bad(format!("doesn't go with {other}. Give one of them.")));
        }
        said.push(arg);
    }
    Ok(fields)
}

/// Whether something is there that this argument goes with (`Arg::with`).
fn goes(arg: &Arg, args: &[Arg], given: &BTreeMap<&'static str, Typed>) -> bool {
    let said = |name: &str| match (given.get(name), args.iter().find(|arg| arg.name == name)?.need) {
        (Some(value), _) => Some(value.read::<Value>().ok()?.as_str().map_or(value.text().into(), String::from)),
        (None, Need::Usually(value)) => Some(value.into()),
        (None, _) => None,
    };
    arg.with.is_empty() || arg.with.iter().any(|(name, word)| said(name).is_some_and(|said| if word.is_empty() { said != "false" } else { said == *word }))
}

/// Whether each argument stands beside what it goes with.
fn together(args: &[Arg], given: &BTreeMap<&'static str, Typed>, reader: Reader<'_>) -> Result<(), Refusal> {
    match args.iter().find(|arg| given.contains_key(arg.name) && !goes(arg, args, given)) {
        Some(arg) => Err(Of { arg, args, reader }.bad(format!("goes only with {}. Say that, too, or leave {} out.", arg.goes_with(args, reader), reader.arg(arg)))),
        None => Ok(()),
    }
}

/// Whether everything is there that has to be.
fn complete(args: &[Arg], given: &BTreeMap<&'static str, Typed>, reader: Reader<'_>) -> Result<(), Refusal> {
    for arg in args {
        let there = match arg.need {
            Need::Must => given.contains_key(arg.name) || !goes(arg, args, given),
            Need::OneOf(which) => args.iter().any(|other| other.need == Need::OneOf(which) && given.contains_key(other.name)),
            Need::May(_) | Need::Usually(_) => true,
        };
        match arg.need {
            _ if there => {}
            Need::OneOf(which) => return Err(bad(format!("Say one of these: {}.", reader.text(which, args)))),
            _ => {
                let of = Of { arg, args, reader };
                let with = if arg.with.is_empty() { String::new() } else { format!(" It is needed with {}.", arg.goes_with(args, reader)) };
                return Err(of.bad(format!("is missing: {}.{with}", of.about())));
            }
        }
    }
    Ok(())
}

pub(crate) fn object_of(arg: &Arg) -> &'static str {
    arg.into.rsplit_once('.').map_or("", |(object, _)| object)
}
/// Whether only one of these can be given: one says of which kind something is and nothing else, like `unset`, and the other
/// has a kind of its own, like `model`. Or one is a whole list, and the other goes into its items.
pub(crate) fn exclude(one: &Arg, other: &Arg) -> bool {
    let is_kind_of = |kind: &Arg, of: &Arg| object_of(kind) == object_of(of) && kind.name != of.name && of.beside.is_some_and(|(key, _)| kind.into.rsplit('.').next() == Some(key));
    let is_list_of = |list: &Arg, item: &Arg| item.into.strip_prefix(list.into).is_some_and(|rest| rest.starts_with("[]"));
    is_kind_of(one, other) || is_kind_of(other, one) || is_list_of(one, other) || is_list_of(other, one)
}

/// The command while it is put together.
#[derive(Clone, PartialEq, serde::Serialize)]
#[serde(untagged)]
enum Part {
    Value(Value),
    /// As it was written.
    Json(Json),
    Object(BTreeMap<String, Self>),
    List(Vec<Self>),
}

/// A value where it belongs in the command. Not if something else is there.
fn put(fields: &mut BTreeMap<String, Part>, arg: &Arg, value: Part) -> Result<(), ()> {
    let Some((list, field)) = arg.into.split_once("[].") else {
        return put_field(fields, arg.into, arg.beside, value);
    };
    let Part::List(items) = fields.entry(list.into()).or_insert_with(|| Part::List(vec![])) else { return Err(()) };
    // What can be several, or says its own kind, makes an item for each value. What else there is belongs to each item.
    if arg.many != Many::One || arg.beside.is_some() {
        let values = if let Part::Value(Value::Array(values)) = value { values.into_iter().map(Part::Value).collect() } else { vec![value] };
        for value in values {
            let mut item = BTreeMap::new();
            put_field(&mut item, field, arg.beside, value)?;
            items.push(Part::Object(item));
        }
        return Ok(());
    }
    items.iter_mut().try_for_each(|item| if let Part::Object(item) = item { put_field(item, field, None, value.clone()) } else { Err(()) })
}

fn put_field(mut object: &mut BTreeMap<String, Part>, path: &str, beside: Option<(&str, &str)>, value: Part) -> Result<(), ()> {
    let (objects, field) = path.rsplit_once('.').unwrap_or(("", path));
    for name in objects.split('.').filter(|name| !name.is_empty()) {
        let Part::Object(inside) = object.entry(name.into()).or_insert_with(|| Part::Object(BTreeMap::new())) else { return Err(()) };
        object = inside;
    }
    let beside = beside.map(|(name, value)| (name, Part::Value(value.into())));
    for (name, value) in beside.into_iter().chain([(field, value)]) {
        if *object.entry(name.into()).or_insert_with(|| value.clone()) != value {
            return Err(());
        }
    }
    Ok(())
}

/// The value as the command has it. `None` for a mark that isn't made. `in_session`: a path is from the folder of the
/// session that was named.
fn value_of(of: Of<'_>, value: &Typed, in_session: bool, edge: &impl Edge) -> Result<Option<Part>, Refusal> {
    let arg = of.arg;
    let unread = |why: json::BadJson| of.bad(format!("can't be read: {why}."));
    if arg.takes == Takes::Json {
        if arg.many == Many::Again && !value.text().starts_with('[') {
            return Err(of.bad(format!("is a list: {}.", of.about())));
        }
        return value.read().map(|json| Some(Part::Json(json))).map_err(unread);
    }
    let one = |value: Value| one_value(of, value, in_session, edge);
    // (Kindness: `5` for `"5"`. The text is what was written.)
    let is_number = value.text().starts_with(|c: char| c == '-' || c.is_ascii_digit());
    let value = if is_number && matches!(arg.takes, Takes::Text | Takes::Line | Takes::Long) { value.text().into() } else { value.read().map_err(unread)? };
    let value = match (arg.many, arg.takes, value) {
        (_, Takes::Mark(stands_for), value) => {
            return Ok(truth(of, &value)?.then(|| Part::Value(serde_json::from_str(stands_for).expect("checked by `gen::catalogue`"))));
        }
        // (Kindness: one for a list of one, or several in one text with commas between them; and a list for one text.)
        (Many::Commas, _, Value::String(text)) => text.split(',').map(str::trim).filter(|one| !one.is_empty()).map(|text| one(text.into())).collect::<Result<Vec<_>, _>>()?.into(),
        (Many::Commas | Many::Again, _, Value::Array(values)) => values.into_iter().map(one).collect::<Result<Vec<_>, _>>()?.into(),
        (Many::Again | Many::Commas, _, value) => vec![one(value)?].into(),
        (Many::Rest, _, Value::Array(values)) => one(values.iter().map(|value| plain(of, value)).collect::<Result<Vec<_>, _>>()?.join(" ").into())?,
        (Many::Rest | Many::One, _, value) => one(value)?,
    };
    if matches!(arg.need, Need::Must | Need::OneOf(_)) && value.as_array().is_some_and(Vec::is_empty) {
        return Err(of.bad(format!("is an empty list. Say at least one: {}.", of.about())));
    }
    Ok(Some(Part::Value(value)))
}

fn one_value(of: Of<'_>, value: Value, in_session: bool, edge: &impl Edge) -> Result<Value, Refusal> {
    let wrong = |wanted: &str| of.bad(format!("is {wanted}, and not {}.", json::short(&value.to_string())));
    let in_edge = |why: String| of.bad(format!("can't be read: {why}"));
    let whole = |path: String| edge.whole(&path).map_err(|why| of.bad(format!("is from the folder you are in, and {why}")));
    Ok(match of.arg.takes {
        Takes::Text | Takes::Long => plain(of, &value)?.into(),
        Takes::Line => a_line(of, &plain(of, &value)?)?.into(),
        Takes::Path if in_session => path(of, &value)?.into(),
        Takes::Path => whole(path(of, &value)?)?.into(),
        Takes::Picture => serde_json::to_value(edge.picture(&whole(path(of, &value)?)?).map_err(in_edge)?).expect("a picture is JSON"),
        Takes::Folder => serde_json::to_value(edge.folder(&whole(path(of, &value)?)?).map_err(in_edge)?).expect("texts are JSON"),
        Takes::Number => number(&value).ok_or_else(|| wrong("a number"))?,
        Takes::Between(least, most) => {
            let fits = |it: &Value| it.as_u64().is_some_and(|it| (least.into()..=most.into()).contains(&it));
            number(&value).filter(fits).ok_or_else(|| wrong(&format!("a whole number from {least} to {most}")))?
        }
        Takes::Truth => truth(of, &value)?.into(),
        Takes::Time => value.as_str().and_then(moment).ok_or_else(|| wrong("a day or a time, like `2026-12-24` or `2026-12-24T09:30:00Z`"))?.into(),
        Takes::TextOr(fields) => {
            // On a line an object is a text, too. It is one only if nothing in it is wrong: `{rust}` and `{"label": 1}` are
            // answers to choose, as they were written.
            let is_one = |object: &Value| {
                let fits = |(name, value): (&String, &Value)| fields.contains(&name.as_str()) && (value.is_string() || value.is_null() && name != fields[0]);
                object.get(fields[0]).is_some() && object.as_object().is_some_and(|object| object.iter().all(fits))
            };
            match value.as_str().and_then(|text| json::read::<Value>(text.as_bytes(), JSON).ok()).filter(is_one).unwrap_or(value) {
                Value::Object(object) => {
                    let field = |(name, value): (String, Value)| Ok((name, if let Value::String(text) = value { a_line(of, &text)?.into() } else { value }));
                    object.into_iter().map(field).collect::<Result<Map<_, _>, Refusal>>()?.into()
                }
                text => Map::from_iter([(fields[0].to_string(), a_line(of, &plain(of, &text)?)?.into())]).into(),
            }
        }
        Takes::Numbers(names) => {
            // (Kindness: a list of them, or an object with their names.)
            let parts: Option<Vec<Value>> = match &value {
                Value::Object(_) => return Ok(value),
                Value::Array(parts) => parts.iter().map(number).collect(),
                Value::String(parts) => parts.split(',').map(|part| number(&part.into())).collect(),
                _ => None,
            };
            let parts = parts.filter(|parts| parts.len() == names.len()).ok_or_else(|| wrong(&format!("{} numbers, `{}`", names.len(), names.join(","))))?;
            names.iter().map(|name| name.to_string()).zip(parts).collect::<Map<_, _>>().into()
        }
        Takes::Word(there) => value.as_str().filter(|word| there.contains(word)).ok_or_else(|| wrong(&format!("one of {}", there.join(", "))))?.into(),
        Takes::Mark(_) | Takes::Json => unreachable!("answered in `value_of`"),
    })
}

/// A path, as it was typed. This is looked at before it is made a whole one: then an empty one is the folder it is from.
fn path(of: Of<'_>, value: &Value) -> Result<String, Refusal> {
    let path = plain(of, value)?;
    if path.trim().is_empty() {
        return Err(of.bad("is a path, and an empty one names nothing."));
    }
    // What is left of it when each `..` has taken back the name before it.
    let below = path.strip_prefix('~').unwrap_or(&path);
    let names = below.split('/').fold(0_usize, |names, part| match part {
        "" | "." => names,
        ".." => names.saturating_sub(1),
        _ => names + 1,
    });
    if of.arg.from_outside && names == 0 {
        return Err(bad(format!("`{}` is the folder you are in, or one above it. If you mean that one, name it from outside: by its whole path.", json::short(&path))));
    }
    Ok(path)
}

/// A text. (Kindness: a number or a truth in its place is one, too.)
fn plain(of: Of<'_>, value: &Value) -> Result<String, Refusal> {
    match value {
        Value::String(text) => Ok(text.clone()),
        Value::Number(_) | Value::Bool(_) => Ok(value.to_string()),
        _ => Err(of.bad(format!("is a text: {}.", of.about()))),
    }
}

/// One line. (Kindness: breaks and characters that nobody sees are no mistake. The schema says only how long it can be.)
fn a_line(of: Of<'_>, text: &str) -> Result<String, Refusal> {
    Line::of(text).map(Line::into_string).map_err(|why| of.bad(format!("is {why}.")))
}

/// A number. (Kindness: its digits as a text.) A whole one is whole however it is written: a schema can't tell `3.0` from `3`.
fn number(value: &Value) -> Option<Value> {
    let number: serde_json::Number = match value {
        Value::Number(number) => number.clone(),
        Value::String(text) => text.trim().parse::<i64>().map(Into::into).ok().or_else(|| serde_json::Number::from_f64(text.trim().parse().ok()?))?,
        _ => return None,
    };
    let whole = number.to_string().strip_suffix(".0").and_then(|whole| whole.parse::<i64>().ok());
    Some(whole.map_or(Value::Number(number), Into::into))
}

/// Yes or no. (Kindness: the word as a text.)
fn truth(of: Of<'_>, value: &Value) -> Result<bool, Refusal> {
    match value {
        Value::Bool(yes) => Some(*yes),
        Value::String(text) => yes(text),
        _ => None,
    }
    .ok_or_else(|| of.bad("is true or false."))
}
fn yes(text: &str) -> Option<bool> {
    text.parse().ok()
}

/// `2026-12-24`, `2026-12-24T09:30`, `2026-12-24T09:30:00.5+01:00`: in milliseconds since 1970. Without a zone it is UTC.
fn moment(text: &str) -> Option<i64> {
    let (day, time) = text.split_once(['T', ' ']).map_or((text, None), |(day, time)| (day, Some(time)));
    let numbers = |text: &str, by: char, digits: &[usize]| -> Option<Vec<i64>> {
        let parts: Vec<_> = text.split(by).collect();
        let fits = parts.len() == digits.len() && parts.iter().zip(digits).all(|(part, digits)| part.len() == *digits && part.bytes().all(|b| b.is_ascii_digit()));
        fits.then(|| parts.iter().map(|part| part.parse().expect("digits")).collect())
    };
    let [year, month, day] = numbers(day, '-', &[4, 2, 2])?[..] else { return None };
    let leap = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);
    let long = [31, if leap { 29 } else { 28 }, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31];
    if !(1..=12).contains(&month) || !(1..=long[month as usize - 1]).contains(&day) {
        return None;
    }
    // (days since 1970, counted in years that begin in March, so that the odd day comes last)
    let (years, months) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let days = years * 365 + years / 4 - years / 100 + years / 400 + (months * 153 + 2) / 5 + day - 1 - 719_468;
    let Some(time) = time else { return Some(days * 86_400_000) };

    let (time, zone) = match time.find(['Z', '+', '-']) {
        Some(at) => time.split_at(at),
        None => (time, "Z"),
    };
    let zone = match zone.split_at(1) {
        ("Z", "") => 0,
        (sign, zone) if sign != "Z" => {
            let [hours, minutes] = numbers(zone, ':', &[2, 2])?[..] else { return None };
            if hours > 23 || minutes > 59 {
                return None;
            }
            (hours * 60 + minutes) * if sign == "-" { -1 } else { 1 }
        }
        _ => return None,
    };
    let (time, part) = time.split_once('.').unwrap_or((time, "0"));
    let [hours, minutes, seconds] = numbers(time, ':', &[2, 2, 2]).or_else(|| numbers(&format!("{time}:00"), ':', &[2, 2, 2]))?[..] else { return None };
    if hours > 23 || minutes > 59 || seconds > 59 || part.is_empty() || !part.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let part: i64 = format!("{part:0<3}")[..3].parse().ok()?;
    Some(((days * 24 + hours) * 60 + minutes - zone) * 60_000 + seconds * 1000 + part)
}
