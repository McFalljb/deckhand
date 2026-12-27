//! Names in texts. A text that an agent reads names a command, a tool or an argument as a reference in it, and never by
//! hand. So nothing goes on about a name that is gone, and each reader sees one as they have to give it.
//!
//! | In the text | Is | On a line | In a harness |
//! |---|---|---|---|
//! | `{agent.start}` | a command, or a tool | `deckhand agent start` | the tool, or the line and the tool that takes it |
//! | `{--timeout_ms}` | an argument of what the text is about | `--timeout-ms`, or `<tab>` if it goes by its place | `timeout_ms` |
//! | `{deckhand browser.read tab_7}` | a whole line that works | as it is typed | the same |
//! | `{agent.stop {"agent": "agt_5"}}` | a call of a tool that works | | `agent_stop({"agent": "agt_5"})`, or the line if no prefix is known |
//! | `{{task}}` | no reference: `{task}` | | |
//!
//! **What a thing is said to be names only the thing itself:** `about`, and the texts of its arguments. Whoever has it can
//! be told all of that (`Reader::text`). What names another command or tool is a sentence by itself: advice, a server's
//! instructions, a next step. It is told to those who have that other one, by their tools as they are registered and the
//! commands they may use, and left out for the others (`Reader::says`). `gen::agent` holds the texts to that, and refuses
//! a reference that leads nowhere and a name that was written by hand.
//!
//! **A long text is a page** ([`page`]): Markdown in a file of `templates/`. What its reader can't be told is left out of it
//! in the same way, down to the examples and the headings.

use super::{
    Arg, Many, Own, Takes,
    given::Named,
    tools::{Agent, Tool},
};
use crate::command::CommandName;

/// What a reference stands for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Names<'a> {
    Named(Named),
    /// One that isn't a command: the harness's own, and the two that take a line.
    Tool(Tool),
    Arg(&'a str),
    /// The command, and what stands behind its words.
    Line(Named, &'a str),
    /// The tool, and its arguments as JSON.
    Call(Tool, &'a str),
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Piece<'a> {
    Text(&'a str),
    Names(Names<'a>),
    /// A reference that leads nowhere.
    Nothing(&'a str),
}

/// Who reads a text.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Reader<'a> {
    /// Whoever types a line that begins with `deckhand`.
    Line,
    /// An agent, for what it gives and is told as a tool's arguments and texts.
    Agent(Agent<'a>),
}

impl<'a> Names<'a> {
    /// What stands between the braces of a reference.
    pub fn read(reference: &'a str) -> Option<Self> {
        if let Some(arg) = reference.strip_prefix("--") {
            return Some(Self::Arg(arg));
        }
        if let Some(line) = reference.strip_prefix("deckhand ") {
            let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
            return Some(Self::Line(named(name)?, rest));
        }
        let own_tool = |name: &str| Tool::all().into_iter().find(|tool| tool.name() == name && !matches!(tool, Tool::Command(_)));
        if let Some((name, given)) = reference.split_once(' ') {
            let tool = CommandName::from_name(name).map(Tool::Command).or_else(|| own_tool(name))?;
            return given.starts_with('{').then_some(Self::Call(tool, given));
        }
        named(reference).map(Self::Named).or_else(|| own_tool(reference).map(Self::Tool))
    }
    /// The same thing, however it is shown: without its line or its arguments.
    pub fn bare(self) -> Self {
        match self {
            Self::Line(named, _) => Self::Named(named),
            Self::Call(Tool::Command(command), _) => Self::Named(Named::Command(command)),
            Self::Call(tool, _) => Self::Tool(tool),
            bare => bare,
        }
    }
}

/// How long a reference is that begins here: up to its `}`, which isn't one in a line's quotes or in a call's JSON.
fn length(reference: &str) -> Option<usize> {
    if reference.starts_with("deckhand ") {
        let mut quoted = false;
        return reference.find(|c| {
            quoted ^= c == '\'';
            c == '}' && !quoted
        });
    }
    let end = reference.find('}')?;
    let Some(json) = reference[..end].find(" {").map(|at| at + 1) else { return Some(end) };
    let mut values = serde_json::Deserializer::from_str(&reference[json..]).into_iter::<serde::de::IgnoredAny>();
    values.next()?.ok()?;
    Some(json + values.byte_offset()).filter(|end| reference[*end..].starts_with('}'))
}

fn named(name: &str) -> Option<Named> {
    let own = || Own::ALL.iter().find(|own| own.word() == name).map(|own| Named::Own(*own));
    CommandName::from_name(name).map(Named::Command).or_else(own)
}

/// A text, taken apart. What stands in `{` and `}` and begins like a name is a reference. JSON in a text begins otherwise.
pub fn pieces(text: &str) -> Vec<Piece<'_>> {
    let mut found = vec![];
    let (mut from, mut at) = (0, 0);
    while let Some(open) = text[at..].find('{').map(|open| at + open) {
        let begins = |inside: &str| inside.starts_with(|c: char| c.is_ascii_lowercase() || c == '-');
        let inside = &text[open + 1..];
        at = open + 1;
        if let Some(literal) = inside.strip_prefix('{').filter(|literal| begins(literal))
            && let Some(end) = literal.find("}}")
        {
            // (one of each two belongs to the text)
            found.push(Piece::Text(&text[from..=open]));
            from = open + 2;
            at = from + end + 1;
            found.push(Piece::Text(&text[from..at]));
            at += 1;
            from = at;
        } else if begins(inside)
            && let Some(end) = length(inside)
        {
            found.push(Piece::Text(&text[from..open]));
            found.push(Names::read(&inside[..end]).map_or(Piece::Nothing(&inside[..end]), Piece::Names));
            at = open + 1 + end + 1;
            from = at;
        }
    }
    found.push(Piece::Text(&text[from..]));
    found.retain(|piece| *piece != Piece::Text(""));
    found
}

/// The text with each reference as `spelled` has it. `Err`: the first that it has no word for.
///
/// # Panics
/// If a reference leads nowhere. `gen::agent` holds every text to that, so none is shipped.
pub fn spell<'a>(text: &'a str, spelled: impl Fn(Names<'a>) -> Option<String>) -> Result<String, Names<'a>> {
    (pieces(text).into_iter())
        .map(|piece| match piece {
            Piece::Text(text) => Ok(text.into()),
            Piece::Names(names) => spelled(names).ok_or(names),
            Piece::Nothing(name) => panic!("“{name}” names nothing in: {text}"),
        })
        .collect()
}

/// (a reference can have several sentences in it, and is one word of its own)
pub fn each_sentence(text: &str) -> impl Iterator<Item = &str> {
    let mut ends: Vec<_> = pieces(text)
        .into_iter()
        .filter_map(|piece| if let Piece::Text(part) = piece { Some(part) } else { None })
        .flat_map(|part| part.match_indices(". ").map(move |(at, _)| part.as_ptr().addr() - text.as_ptr().addr() + at + 2))
        .chain([text.len()])
        .collect();
    ends.dedup();
    ends.into_iter().scan(0, |from, end| Some(text[std::mem::replace(from, end)..end].trim_end()))
}

/// The same for whole sentences. `without`: what stands in place of one that has no word for something.
pub fn sentences(text: &str, spelled: impl Fn(Names<'_>) -> Option<String>, without: impl Fn(Names<'_>) -> String) -> String {
    let said = each_sentence(text).map(|sentence| spell(sentence, &spelled).unwrap_or_else(&without));
    said.filter(|sentence| !sentence.is_empty()).collect::<Vec<_>>().join(" ")
}

/// What a page is made of. A line of the file each, but for `Text`: that is a whole paragraph or an item of a list, however
/// many lines it has there.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Empty,
    /// So many `#`.
    Heading(usize),
    Text,
    /// Between fences, or four spaces in: what is typed, as it is.
    Code,
    /// The fence itself.
    Fence,
    /// Of a table.
    Row,
}

/// A page, taken apart. The first of each part is what stands before its text: `- `, `  1. `.
pub fn parts(page: &str) -> Vec<(Kind, &str, String)> {
    let mut parts: Vec<(Kind, &str, String)> = vec![];
    let mut fenced = false;
    for line in page.lines() {
        let bare = line.trim_start();
        let before = &line[..line.len() - bare.len()];
        let goes_on = matches!(parts.last(), Some((Kind::Text, ..)));
        let kind = match bare {
            _ if bare.starts_with("```") => Kind::Fence,
            _ if fenced => Kind::Code,
            "" => Kind::Empty,
            _ if !goes_on && before.len() >= 4 => Kind::Code,
            _ if bare.starts_with('#') => Kind::Heading(bare.len() - bare.trim_start_matches('#').len()),
            _ if bare.starts_with('|') => Kind::Row,
            _ => Kind::Text,
        };
        fenced ^= kind == Kind::Fence;
        if kind != Kind::Text {
            parts.push((kind, "", line.into()));
            continue;
        }
        let number = bare.trim_start_matches(|c: char| c.is_ascii_digit());
        let marker = if bare.starts_with("- ") {
            2
        } else if number.len() < bare.len() && number.starts_with(". ") {
            bare.len() - number.len() + 2
        } else {
            0
        };
        match parts.last_mut() {
            Some((Kind::Text, _, text)) if marker == 0 => *text += &format!(" {bare}"),
            _ => parts.push((kind, &line[..before.len() + marker], bare[marker..].into())),
        }
    }
    parts
}

/// A page for one reader: each paragraph a line, and each reference as `spelled` has it. What it has no word for is left out,
/// **with all that is about it:**
/// - that sentence, and all of a paragraph whose first sentence it is;
/// - that line of an example or of a table;
/// - a whole section, from its heading to the next, if it is the first thing that the section names. One that names nothing
///   goes with the section before it. So who writes a page names first what a section is about. What stands before the first
///   heading is about all sections, and goes if none is left;
/// - a heading with nothing left below it.
pub fn page(page: &str, spelled: impl Fn(Names<'_>) -> Option<String>) -> String {
    let mut told: Vec<(Kind, String)> = vec![];
    let parts = parts(page);
    let mut for_them = true;
    for section in parts.chunk_by(|_, (next, ..)| !matches!(next, Kind::Heading(_))) {
        let mut named = section.iter().flat_map(|(_, _, text)| pieces(text)).filter_map(|piece| if let Piece::Names(names) = piece { Some(names) } else { None });
        if let (Kind::Heading(_), Some(about)) = (section[0].0, named.next()) {
            for_them = spelled(about).is_some();
        }
        told.extend(if for_them { section_for(section, &spelled) } else { vec![] });
    }
    let heading = |kind: Kind| matches!(kind, Kind::Heading(_));
    if parts.iter().any(|(kind, ..)| heading(*kind)) && !told.iter().any(|(kind, _)| heading(*kind)) {
        told.clear();
    }
    // From below: what a heading is for is known by then.
    let (mut lines, mut below, mut empty) = (vec![], Kind::Heading(0), true);
    for (kind, line) in told.into_iter().rev() {
        let for_nothing = matches!((kind, below), (Kind::Heading(this), Kind::Heading(next)) if next <= this);
        if for_nothing || kind == Kind::Empty && empty {
            continue;
        }
        empty = kind == Kind::Empty;
        below = if empty { below } else { kind };
        lines.push(line);
    }
    lines.reverse();
    lines.join("\n").trim_start_matches('\n').to_string() + "\n"
}

/// What this reader can be told of these parts.
fn section_for(parts: &[(Kind, &str, String)], spelled: impl Fn(Names<'_>) -> Option<String>) -> Vec<(Kind, String)> {
    // (what is typed has no marks around it)
    let typed = |names: Names<'_>| spelled(names).map(|said| said.strip_prefix('`').and_then(|said| said.strip_suffix('`')).unwrap_or(&said).to_string());
    let mut told = vec![];
    for (kind, before, text) in parts {
        let said = match kind {
            Kind::Text => {
                let mut sentences = each_sentence(text).map(|sentence| spell(sentence, &spelled).ok());
                sentences.next().flatten().map(|first| [first].into_iter().chain(sentences.flatten()).collect::<Vec<_>>().join(" "))
            }
            Kind::Code => spell(text, typed).ok(),
            Kind::Empty | Kind::Heading(_) | Kind::Fence | Kind::Row => spell(text, &spelled).ok(),
        };
        told.extend(said.map(|said| (*kind, format!("{before}{said}"))));
    }
    told
}

/// A line as it is typed.
pub fn line(named: Named, rest: &str) -> String {
    format!("deckhand {}{}{rest}", named.words(), if rest.is_empty() { "" } else { " " })
}

/// A tool call written as a command line, for a harness whose tool prefix isn't known.
fn call_as_line(command: CommandName, given: &str) -> Option<String> {
    let args = command.entry()?.args;
    let given: serde_json::Map<String, serde_json::Value> = serde_json::from_str(given).ok()?;
    if given.keys().any(|name| !args.iter().any(|arg| arg.name == name)) {
        return None;
    }
    let (mut places, mut flags, mut in_place) = (vec![], vec![], true);
    for arg in args {
        let Some(value) = given.get(arg.name).filter(|value| !value.is_null()) else {
            in_place &= !arg.by_place;
            continue;
        };
        let words = value_words(arg, value)?;
        // (`-h` alone on a command line asks for help in `given::line`, so pass it by flag name)
        if arg.by_place && in_place && !words.iter().any(|word| word.starts_with("--") || word == "-h") {
            places.extend(words.iter().map(|word| for_shell(word)));
        } else {
            flags.extend(words.iter().map(|word| match arg.takes {
                Takes::Truth | Takes::Mark(_) if value == &serde_json::Value::Bool(true) => format!("--{}", arg.name.replace('_', "-")),
                _ => flag(arg.name, word),
            }));
        }
    }
    let rest = [places, flags].concat().join(" ");
    Some(format!("`{}`", line(Named::Command(command), &rest)))
}

fn value_words(arg: &Arg, value: &serde_json::Value) -> Option<Vec<String>> {
    use serde_json::Value;
    let plain = |one: &Value| one.as_str().map(String::from).unwrap_or_else(|| one.to_string());
    let words = if arg.takes == Takes::Json {
        vec![value.to_string()]
    } else {
        match (value, arg.many) {
            (Value::String(text), _) => vec![text.clone()],
            (Value::Bool(truth), _) => vec![truth.to_string()],
            (Value::Number(number), _) => vec![number.to_string()],
            (Value::Array(several), Many::Again) if !several.is_empty() => several.iter().map(plain).collect(),
            (Value::Array(several), Many::Commas) if !several.is_empty() => {
                let items: Vec<_> = several.iter().map(plain).collect();
                if items.iter().any(|item| item.contains(',')) {
                    return None;
                }
                vec![items.join(",")]
            }
            _ => return None,
        }
    };
    if matches!(arg.takes, Takes::Long | Takes::Json) && words.iter().any(|word| word == "-") {
        return None;
    }
    Some(words)
}

fn flag(name: &str, value: &str) -> String {
    let flag = format!("--{}", name.replace('_', "-"));
    if value.starts_with('-') || ["true", "false"].iter().any(|truth| value.eq_ignore_ascii_case(truth)) { for_shell(&format!("{flag}={value}")) } else { format!("{flag} {}", for_shell(value)) }
}

fn for_shell(word: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_-./:=@%+,#".contains(&b);
    if !word.is_empty() && !word.starts_with(['#', '=']) && word.bytes().all(plain) { word.into() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

impl Reader<'_> {
    /// How this reader is told of what a sentence names. `None` for what they haven't got: then the sentence isn't for them.
    /// `args`: those of what the text is about.
    pub fn says(self, names: Names<'_>, args: &[Arg]) -> Option<String> {
        match (names, self) {
            (Names::Arg(name), _) => args.iter().find(|arg| arg.name == name).map(|arg| self.arg(arg)),
            (Names::Named(named), Self::Line) => Some(format!("`{}`", line(named, ""))),
            (Names::Line(named, rest), Self::Line) => Some(format!("`{}`", line(named, rest))),
            (Names::Tool(_) | Names::Call(..), Self::Line) => None,
            // (a call can't name a tool by a prefix nobody knows yet; give the CLI command instead)
            (Names::Call(tool, given), Self::Agent(agent)) => match agent.profile.harness.prefix() {
                Some(prefix) => agent.given.contains(&tool).then(|| format!("`{prefix}{}({given})`", tool.name())),
                None => {
                    let Tool::Command(command) = tool else { return None };
                    if !agent.may.contains(&command) {
                        return None;
                    }
                    let line = call_as_line(command, given)?;
                    agent.runs(command, &line)
                }
            },
            (Names::Named(named), Self::Agent(agent)) => agent.says_line(named, ""),
            (Names::Line(named, rest), Self::Agent(agent)) => agent.says_line(named, rest),
            (Names::Tool(tool), Self::Agent(agent)) => agent.shows(tool),
        }
    }
    /// Those of a text's sentences that this reader can be told.
    pub fn sentences(self, text: &str, args: &[Arg]) -> String {
        sentences(text, |names| self.says(names, args), |_| String::new())
    }

    pub fn arg(self, arg: &Arg) -> String {
        match self {
            Self::Line if arg.by_place => format!("`<{}>`", arg.name),
            Self::Line => format!("`--{}`", arg.name.replace('_', "-")),
            Self::Agent(_) => format!("`{}`", arg.name),
        }
    }

    /// What something with these arguments is, or one of the arguments. All that it names is there for whoever has the thing.
    ///
    /// # Panics
    /// If it names an argument that isn't there or another command. `gen::agent` holds every text to that.
    pub fn text(self, text: &str, args: &[Arg]) -> String {
        let spelled = |names| match (names, self) {
            (Names::Arg(_), _) => self.says(names, args),
            (Names::Line(named, rest), _) => Some(format!("`{}`", line(named, rest))),
            (Names::Tool(tool), Self::Agent(agent)) => Some(agent.profile.shows(tool)),
            (Names::Tool(_), Self::Line) | (Names::Named(_) | Names::Call(..), _) => None,
        };
        spell(text, spelled).unwrap_or_else(|names| panic!("{self:?} has no {names:?}: {text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::tools::{Harness, Local, Profile};

    #[test]
    fn a_text_is_taken_apart() {
        let command = |command| Piece::Names(Names::Named(Named::Command(command)));
        assert_eq!(pieces("a {agent.start}, b"), [Piece::Text("a "), command(CommandName::AgentStart), Piece::Text(", b")]);
        assert_eq!(pieces("{--tab}{bg_shell}"), [Piece::Names(Names::Arg("tab")), Piece::Names(Names::Tool(Tool::Local(Local::BgShell)))]);
        assert_eq!(pieces("{deckhand browser.read tab_7 --mode text}"), [Piece::Names(Names::Line(Named::Command(CommandName::BrowserRead), "tab_7 --mode text"))]);
        assert_eq!(pieces("{agent.begin} {deckhand agent start}"), [Piece::Nothing("agent.begin"), Piece::Text(" "), Piece::Nothing("deckhand agent start")]);
        // Everything else in braces is a text.
        for text in ["", "{", "a {\"b\": {\"c\": 1}}", "{}", "{ x }", "{open"] {
            assert!(pieces(text).iter().all(|piece| matches!(piece, Piece::Text(_))), "{text}");
            assert_eq!(spell(text, |_| None).unwrap(), text);
        }
        assert_eq!(spell("for {{task}}, {{wait}} and {wait}", |_| Some("W".into())).unwrap(), "for {task}, {wait} and W");
    }

    #[test]
    fn a_sentence_doesnt_end_in_a_reference() {
        let of = |text| each_sentence(text).collect::<Vec<_>>();
        assert_eq!(of("Tell it: {deckhand agent.send agt_5 'Stop. Go home.'}. Then {wait}. Done."), ["Tell it: {deckhand agent.send agt_5 'Stop. Go home.'}.", "Then {wait}.", "Done."]);
        assert_eq!(of("Say {{task}}. a. b "), ["Say {{task}}.", "a.", "b"]);
        assert_eq!((of("one"), of("one. ")), (vec!["one"], vec!["one."]));
        assert_eq!(of("").concat(), "");
    }

    /// What ends a reference isn't what ends the JSON or the quotes in it.
    #[test]
    fn a_reference_can_have_json_in_it() {
        let stop = Tool::Command(CommandName::AgentStop);
        assert_eq!(pieces(r#"{agent.stop {"agent": "a}'{"}}, b"#), [Piece::Names(Names::Call(stop, r#"{"agent": "a}'{"}"#)), Piece::Text(", b")]);
        assert_eq!(pieces(r#"{bg_control {"action": "list"}}"#), [Piece::Names(Names::Call(Tool::Local(Local::BgControl), r#"{"action": "list"}"#))]);
        let call = r#"{deckhand app.call tab_9 pause '{"on": {"a": 1}}'}."#;
        assert_eq!(pieces(call), [Piece::Names(Names::Line(Named::Command(CommandName::AppCall), r#"tab_9 pause '{"on": {"a": 1}}'"#)), Piece::Text(".")]);
        // Nothing, or no reference, and never a panic.
        assert_eq!(pieces(r#"{agent.halt {"agent": 1}}"#), [Piece::Nothing(r#"agent.halt {"agent": 1}"#)]);
        assert_eq!(pieces("{agent.stop agt_5}"), [Piece::Nothing("agent.stop agt_5")]);
        for text in [r#"{agent.stop {"agent": }"#, r#"{agent.stop {"agent": 1} }"#, "{deckhand app.call 'a}"] {
            assert_eq!(pieces(text), [Piece::Text(text)], "{text}");
        }
        let (given, may) = ([stop], [CommandName::AgentStop]);
        let says = |profile, given, may, call| Reader::Agent(Agent { profile, given, may }).says(call, &[]);
        let stop_call = Names::Call(stop, r#"{"agent": "agt_5"}"#);
        let with_shell = |harness| Profile { harness, shell: true };
        assert_eq!(says(with_shell(Harness::Pi), &given[..], &[], stop_call).unwrap(), r#"`agent_stop({"agent": "agt_5"})`"#);
        assert_eq!(says(with_shell(Harness::Claude), &given[..], &[], stop_call).unwrap(), r#"`mcp__plugin_deckhand_deckhand__agent_stop({"agent": "agt_5"})`"#);
        assert_eq!((says(with_shell(Harness::Pi), &[], &may, stop_call), says(with_shell(Harness::Other), &given[..], &[], stop_call)), (None, None));
        // Unknown-prefix harnesses emit CLI commands rather than guessing a tool prefix.
        for harness in [Harness::Other, Harness::Antigravity, Harness::Copilot] {
            assert_eq!(says(with_shell(harness), &given[..], &may, stop_call).as_deref(), Some("`deckhand agent stop agt_5`"));
            assert_eq!(says(with_shell(harness), &[], &may, Names::Call(Tool::Local(Local::BgControl), r#"{"action": "list"}"#)), None);
        }
        let no_shell = Profile { harness: Harness::Other, shell: false };
        let wait_call = Names::Call(Tool::Command(CommandName::Wait), r#"{"mail": ["mail_3", "mail_4"]}"#);
        let shell_call = Names::Call(Tool::Command(CommandName::ShellOpen), r#"{"session": "ses_3"}"#);
        assert_eq!(says(no_shell, &[Tool::Run], &may, stop_call).as_deref(), Some("Deckhand's tool `deckhand_run` with `deckhand agent stop agt_5`"));
        assert_eq!(says(no_shell, &[Tool::Read], &[CommandName::Wait], wait_call).as_deref(), Some("Deckhand's tool `deckhand_read` with `deckhand wait --mail mail_3,mail_4`"));
        assert_eq!(says(no_shell, &[Tool::Read, Tool::Run], &[CommandName::ShellOpen], shell_call), None);
        assert_eq!(says(no_shell, &[], &may, stop_call), None);
        let edge = crate::catalogue::given::Nowhere(Reader::Line);
        for (cmd, json) in
            [(CommandName::AgentSend, r#"{"agent": "parent", "text": "<ask 'user'>", "wake": true, "expects_reply": false, "expires_ms": 1800000}"#), (CommandName::AskUser, r#"{"question": "-h"}"#)]
        {
            let allowed = [cmd];
            let emitted = Reader::Agent(Agent { profile: with_shell(Harness::Other), given: &[], may: &allowed }).says(Names::Call(Tool::Command(cmd), json), &[]).unwrap();
            let raw = emitted.strip_prefix('`').and_then(|s| s.strip_suffix('`')).unwrap();
            let typed = crate::catalogue::given::split(raw).unwrap();
            let (Named::Command(parsed), rest) = crate::catalogue::given::find(&typed).unwrap() else { panic!("{raw}") };
            let called = crate::catalogue::given::called(parsed, rest, &edge).unwrap();
            let from_json = crate::catalogue::given::command(cmd, serde_json::from_str(json).unwrap(), &edge).unwrap();
            assert_eq!((called.line.help, called.command), (false, Some(from_json)), "{raw}");
        }
        let bare = |reference| Names::read(reference).unwrap().bare();
        assert_eq!([r#"agent.stop {"agent": "agt_5"}"#, "deckhand agent.stop agt_5"].map(bare), [bare("agent.stop"); 2]);
        assert_eq!(bare(r#"bg_control {"action": "list"}"#), bare("bg_control"));
        assert_eq!(Reader::Line.says(Names::Call(stop, "{}"), &[]), None);
    }

    #[test]
    fn a_page_is_told_to_each_reader_as_far_as_they_have_it() {
        let text = "# One\n\nFirst {browser.read},\nthen {wait}. Then rest.\n\n- About {wait}. It is long.\n  It goes on.\n- Both. With {wait}. And without.\n\n    {deckhand browser.read tab_7}  # `a`\n    {deckhand wait}\n\n\n## Two\n\n  1. {wait}\n\n# Three\n\n```sh\n# no heading\n  {deckhand browser.read tab_7}\n```\n\n| {wait} |\n| a |\n";
        let told = |not: &[CommandName]| {
            let not = not.to_vec();
            page(text, move |names| Reader::Line.says(names, &[]).filter(|_| !matches!(names, Names::Named(Named::Command(it)) | Names::Line(Named::Command(it), _) if not.contains(&it))))
        };
        assert_eq!(
            told(&[]),
            "# One\n\nFirst `deckhand browser read`, then `deckhand wait`. Then rest.\n\n- About `deckhand wait`. It is long. It goes on.\n- Both. With `deckhand wait`. And without.\n\n    deckhand browser read tab_7  # `a`\n    deckhand wait\n\n## Two\n\n  1. `deckhand wait`\n\n# Three\n\n```sh\n# no heading\n  deckhand browser read tab_7\n```\n\n| `deckhand wait` |\n| a |\n"
        );
        assert_eq!(
            told(&[CommandName::Wait]),
            "# One\n\n- Both. And without.\n\n    deckhand browser read tab_7  # `a`\n\n# Three\n\n```sh\n# no heading\n  deckhand browser read tab_7\n```\n\n| a |\n"
        );
    }

    /// A section goes with the first thing it names, whatever else is in it, and one that names nothing with the one before.
    #[test]
    fn a_section_goes_as_a_whole() {
        let without = |not: CommandName, text| page(text, move |names| Reader::Line.says(names, &[]).filter(|_| names != Names::Named(Named::Command(not))));
        let text = "Begin with {wait}. It goes on.\n\nAbout all.\n\n## One\n\nHow. By {wait}, then {help}.\n\n- So.\n- And {help}.\n\n## More of one\n\nMore.\n\n## Two\n\nWith {help}. Not {wait}. End.\n\n## More of two\n\n- b\n";
        assert_eq!(without(CommandName::Wait, text), "About all.\n\n## Two\n\nWith `deckhand help`. End.\n\n## More of two\n\n- b\n");
        assert_eq!(without(CommandName::Help, text), "Begin with `deckhand wait`. It goes on.\n\nAbout all.\n\n## One\n\nHow.\n\n- So.\n\n## More of one\n\nMore.\n");
        // The one above both stays as long as something of either does.
        assert_eq!(without(CommandName::Wait, "# A\n\n## B\n\n{wait}\n\n## C\n\n{help}\n"), "# A\n\n## C\n\n`deckhand help`\n");
        assert_eq!(without(CommandName::Wait, "# A\n\n## B\n\n{wait}\n"), "\n");
        assert_eq!(without(CommandName::Wait, "Of all.\n\n## B\n\n{wait}\n"), "\n");
    }

    #[test]
    fn each_reader_sees_a_name_as_they_give_it() {
        let args = CommandName::BrowserClick.entry().unwrap().args;
        let text = "{--tab}, {--x}, {wait}, {browser.read}, {deckhand browser.read tab_7}, {shot}";
        assert_eq!(Reader::Line.sentences(text, args), "`<tab>`, `--x`, `deckhand wait`, `deckhand browser read`, `deckhand browser read tab_7`, `deckhand shot`");
        let profile = Profile { harness: Harness::Claude, shell: true };
        let (given, may) = (profile.tools(), [CommandName::BrowserRead]);
        let agent = Agent { profile, given: &given, may: &may };
        let says = |agent, text| Reader::Agent(agent).sentences(text, args);
        assert_eq!(says(agent, text), "`tab`, `x`, `mcp__plugin_deckhand_deckhand__wait`, `deckhand browser read`, `deckhand browser read tab_7`, `deckhand shot`");
        // A sentence isn't for whoever lacks what it names: the tool, the command, or something that takes a line.
        let all = "Read it. Use {wait}. Use {deckhand browser.read tab_7}. Use {shot}. Use {bg_shell}. Go on.";
        assert_eq!(says(Agent { given: &[], ..agent }, all), "Read it. Use `deckhand browser read tab_7`. Use `deckhand shot`. Go on.");
        assert_eq!(says(Agent { given: &[], may: &[], ..agent }, all), "Read it. Use `deckhand shot`. Go on.");
        let without = Profile { shell: false, ..profile };
        let one = [Tool::Read];
        assert_eq!(says(Agent { profile: without, ..agent }, all), "Read it. Use `mcp__plugin_deckhand_deckhand__wait`. Go on.");
        assert_eq!(says(Agent { profile: without, given: &one, may: &may }, all), "Read it. Use `mcp__plugin_deckhand_deckhand__deckhand_read` with `deckhand browser read tab_7`. Go on.");
        // What a thing itself takes is always there for whoever reads of it.
        assert_eq!(Reader::Agent(Agent { profile: without, given: &[], may: &[] }).text("{--x}: {deckhand browser.click tab_7 a}", args), "`x`: `deckhand browser click tab_7 a`");
    }
}
