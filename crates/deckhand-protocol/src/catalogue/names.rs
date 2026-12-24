//! Names in texts. A text that an agent reads names a command, a tool or an argument as a reference in it, and never by
//! hand. So nothing goes on about a name that is gone, and each reader sees one as they have to give it.
//!
//! | In the text | Is | On a line | In a harness |
//! |---|---|---|---|
//! | `{agent.start}` | a command, or a tool | `deckhand agent start` | the tool, or the line and the tool that takes it |
//! | `{--timeout_ms}` | an argument of what the text is about | `--timeout-ms`, or `<tab>` if it goes by its place | `timeout_ms` |
//! | `{deckhand browser.read tab_7}` | a whole line that works | as it is typed | the same |
//! | `{{task}}` | no reference: `{task}` | | |
//!
//! `gen::agent` refuses one that leads nowhere, a name that was written by hand, and one that not every reader can use.

use super::{
    Arg, Own,
    given::Named,
    tools::{Local, Profile, Tool},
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
    /// An agent, for what its harness tells it. With its tools, as they are registered.
    Agent(Profile, &'a [Tool]),
}

impl<'a> Names<'a> {
    fn read(reference: &'a str) -> Option<Self> {
        if let Some(arg) = reference.strip_prefix("--") {
            return Some(Self::Arg(arg));
        }
        if let Some(line) = reference.strip_prefix("deckhand ") {
            let (name, rest) = line.split_once(' ').unwrap_or((line, ""));
            return Some(Self::Line(named(name)?, rest));
        }
        let others = [Tool::Read, Tool::Run, Tool::Local(Local::BgShell), Tool::Local(Local::BgControl), Tool::Local(Local::Workflow)];
        named(reference).map(Self::Named).or_else(|| others.into_iter().find(|tool| tool.name() == reference).map(Self::Tool))
    }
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
            && let Some(end) = inside.find('}')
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

/// The same for whole sentences. `without`: what stands in place of one that has no word for something.
pub fn sentences(text: &str, spelled: impl Fn(Names<'_>) -> Option<String>, without: impl Fn(Names<'_>) -> String) -> String {
    let said = text.split_inclusive(". ").map(|sentence| spell(sentence.trim_end(), &spelled).unwrap_or_else(&without));
    said.filter(|sentence| !sentence.is_empty()).collect::<Vec<_>>().join(" ")
}

/// A line as it is typed.
pub fn line(named: Named, rest: &str) -> String {
    format!("deckhand {}{}{rest}", named.words(), if rest.is_empty() { "" } else { " " })
}

impl Reader<'_> {
    /// `args`: those of what the text is about. `None` for what this reader hasn't got.
    pub fn says(self, names: Names<'_>, args: &[Arg]) -> Option<String> {
        match (names, self) {
            (Names::Arg(name), _) => args.iter().find(|arg| arg.name == name).map(|arg| self.arg(arg)),
            (Names::Line(named, rest), _) => Some(format!("`{}`", line(named, rest))),
            (Names::Named(named), Self::Line) => Some(format!("`{}`", line(named, ""))),
            (Names::Named(Named::Command(command)), Self::Agent(profile, given)) => profile.says(command, given),
            (Names::Named(own), Self::Agent(profile, _)) => profile.shell.then(|| format!("`{}`", line(own, ""))),
            (Names::Tool(_), Self::Line) => None,
            (Names::Tool(tool), Self::Agent(profile, given)) => given.contains(&tool).then(|| profile.shows(tool)),
        }
    }

    pub fn arg(self, arg: &Arg) -> String {
        match self {
            Self::Line if arg.by_place => format!("`<{}>`", arg.name),
            Self::Line => format!("`--{}`", arg.name.replace('_', "-")),
            Self::Agent(..) => format!("`{}`", arg.name),
        }
    }

    /// A text about something with these arguments.
    ///
    /// # Panics
    /// If it names what this reader hasn't got. `gen::agent` holds every text to what all its readers have.
    pub fn text(self, text: &str, args: &[Arg]) -> String {
        spell(text, |names| self.says(names, args)).unwrap_or_else(|names| panic!("{self:?} has no {names:?}: {text}"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::catalogue::tools::Harness;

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
    fn each_reader_sees_a_name_as_they_give_it() {
        let args = CommandName::BrowserClick.entry().unwrap().args;
        let text = "{--tab}, {--x}, {wait}, {browser.read}, {deckhand browser.read tab_7}, {shot}";
        assert_eq!(Reader::Line.text(text, args), "`<tab>`, `--x`, `deckhand wait`, `deckhand browser read`, `deckhand browser read tab_7`, `deckhand shot`");
        let profile = Profile { harness: Harness::Claude, shell: true };
        let given = profile.tools();
        let agent = Reader::Agent(profile, &given);
        assert_eq!(agent.text(text, args), "`tab`, `x`, `mcp__plugin_deckhand_deckhand__wait`, `deckhand browser read`, `deckhand browser read tab_7`, `deckhand shot`");
        // What this one hasn't got has no word.
        assert_eq!(Reader::Agent(profile, &[]).says(Names::Named(Named::Command(CommandName::Wait)), args), None);
        assert_eq!(agent.says(Names::Tool(Tool::Local(Local::BgShell)), args), None);
        assert_eq!(Reader::Agent(Profile { shell: false, ..profile }, &given).says(Names::Named(Named::Own(Own::Shot)), args), None);
        assert_eq!(sentences("Read it. Use {bg_shell}. Go on.", |names| agent.says(names, args), |_| String::new()), "Read it. Go on.");
    }
}
