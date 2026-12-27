//! Who reads, and so what may be said. Whatever tells somebody something goes through here: views, answers, questions to
//! the user, events, and the sentences of a refusal.

use deckhand_protocol::{
    caller::Caller,
    error::{ErrorCode, Refusal},
    id::ClientId,
    message::{CoreMessage, Final, Finally, Finished, Happened, ResultMessage, Said, WithRefusal},
    text::{FileArg, FileKind, HostPath, Line},
    view::OnlyHere,
};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::Value;

use crate::{
    engine::links::Link,
    model::{
        Model,
        place::{Place, Words},
    },
};

/// The model, for one reader.
#[derive(Clone, Copy)]
pub struct See<'a> {
    pub model: &'a Model,
    pub who: &'a Caller,
    /// Which run of a client it is, if it is one: two pages of one browser look at different things.
    pub client: Option<ClientId>,
}

/// Whether somebody isn't at this machine: then they aren't told where things are on it.
pub fn is_elsewhere(who: &Caller) -> bool {
    match who {
        Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } => true,
        Caller::Agent { agent, .. } => agent.machine.is_some(),
        _ => false,
    }
}

impl<'a> See<'a> {
    /// Whoever is at this link, once their hello was accepted.
    pub fn over(model: &'a Model, link: &'a Link) -> Option<Self> {
        Some(Self { model, who: link.caller.as_ref()?, client: link.client() })
    }
}
impl See<'_> {
    pub fn is_elsewhere(&self) -> bool {
        is_elsewhere(self.who)
    }
    /// Whether they may be told that it was this one who did something, or asks for it.
    pub fn knows(&self, who: &Caller) -> bool {
        match who {
            Caller::Agent { agent, .. } => (self.model.above().agents.is_shown)(self, *agent),
            Caller::App { tab } | Caller::TabHost { tab } => (self.model.above().agents.is_tab_shown)(self, *tab),
            _ => true,
        }
    }
    /// A path that the reader can send back: a handle for whoever isn't here (`Cx::place` takes both).
    pub fn file(&self, place: &Place) -> FileArg {
        self.file_of(place).or_else(|| FileArg::new(name(place)).ok()).or_else(|| FileArg::new(format!("./{}", name(place))).ok()).unwrap_or_else(|| FileArg::new("/").expect("root"))
    }
    /// The same, if there is one: a handle can be longer than the path that it stands for, and then than any may be.
    pub fn file_of(&self, place: &Place) -> Option<FileArg> {
        if self.is_elsewhere() { FileArg::new(self.model.engine.handle(place)?).ok() } else { Some(place.told().into()) }
    }
    /// A path to look at. Whoever isn't here gets none.
    pub fn host(&self, place: &Place) -> Option<HostPath> {
        self.here(place.told())
    }
    /// What a view's field has only for whoever is at this machine, like the address of another one.
    pub fn here<T>(&self, what: T) -> Option<T> {
        (!self.is_elsewhere()).then_some(what)
    }
    /// What only this machine's own window is told, and no agent or plugin either.
    pub fn only_here<T>(&self, what: T) -> Option<OnlyHere<T>> {
        OnlyHere::told_to(self.who, what)
    }
    /// For a sentence: the whole path, or its name for whoever isn't here.
    pub fn named(&self, place: &Place) -> String {
        if self.is_elsewhere() { name(place).into() } else { place.told().into_string() }
    }
    /// What somebody else said, like git or an agent: every path in it becomes its name for whoever isn't here.
    pub fn words(&self, words: &Words) -> String {
        self.text(words.told())
    }
    /// The same on one line.
    pub fn line(&self, words: &Words) -> Line {
        Line::cleaned(&self.words(words))
    }
    fn text(&self, text: &str) -> String {
        if self.is_elsewhere() && text.contains(['/', '\\']) { without_folders(text) } else { text.into() }
    }
    /// A message, as this reader may have it. The engine does it with every one that it sends: the first time, when it is
    /// said again, and when somebody asks for it later. Views, replies and what is in a document are made for the reader
    /// already, by whoever made them.
    pub fn message(&self, mut message: CoreMessage) -> CoreMessage {
        use CoreMessage as M;
        if let M::Event(it) = &mut message {
            (self.model.above().agents.event_for)(self, &mut it.what);
        }
        if !self.is_elsewhere() {
            return message;
        }
        match &mut message {
            M::Result(ResultMessage { result: Said::Final(Finally { answer }), .. }) | M::Finished(Finished { answer, .. }) => *answer = self.answer(answer.clone()),
            M::TerminalGone(it) => it.refusal = self.refusal(it.refusal.clone()),
            M::Event(it) => {
                if let Happened::Command(it) = &mut it.what {
                    // (they couldn't tell whose ids those are)
                    it.arguments = None;
                }
                // HostPath cannot represent a shortened path. These fields are local-only.
                if let Happened::JobFinished(job) = &mut it.what {
                    for opened in job.run.opened.iter_mut().flatten() {
                        opened.folder = None;
                    }
                    for blocked in job.run.blocked.iter_mut().flatten() {
                        blocked.folder = None;
                    }
                }
                it.what = self.all(it.what.clone());
            }
            M::Toast(it) => it.text = Line::cleaned(&self.text(it.text.as_str())),
            M::Result(_) | M::Welcome(_) | M::Refused(_) | M::ViewFull(_) | M::ViewDelta(_) | M::ViewLarge(_) | M::DocPatch(_) | M::DocAnew(_) | M::DocSyntax(_) => {}
            M::TerminalAttached(_) | M::Missed(_) | M::News(_) | M::PluginBundles(_) | M::Call(_) | M::Pong(_) => {}
            // (this machine's window alone gets these: `Core::send`)
            M::AppEnv(_) | M::AppSaid(_) | M::AppLink(_) => {}
        }
        message
    }
    pub fn answer(&self, answer: Final) -> Final {
        match answer {
            Final::Refused(WithRefusal { refusal }) => self.refusal(refusal).into(),
            ok => ok,
        }
    }
    /// Something whole, with every text in it as this reader may have it.
    pub fn all<T: Serialize + DeserializeOwned>(&self, what: T) -> T {
        if !self.is_elsewhere() {
            return what;
        }
        let mut value = serde_json::to_value(&what).expect("it is JSON");
        each_text(&mut value, &|text| self.text(text));
        serde_json::from_value(value).expect("only its texts are shorter")
    }
    pub fn refusal(&self, refusal: Refusal) -> Refusal {
        // (one that a setting lifts says a sentence of the policy's own)
        if !self.is_elsewhere() || refusal.lift().is_some() {
            return refusal;
        }
        let said = self.text(refusal.message());
        refusal.in_words(said)
    }
    /// What the reader named: a path here, or what they were given in place of one. `base`: the folder of their session,
    /// for a path that begins nowhere.
    pub fn place(&self, arg: &FileArg, base: Option<&Place>) -> Result<Place, Refusal> {
        let none = || Refusal::new(ErrorCode::NotFound, format!("There is no {arg}."));
        let engine = &self.model.engine;
        let found = match arg.kind() {
            FileKind::Handle { checkout, inside } => engine.root(checkout).and_then(|root| root.inside(inside)),
            FileKind::Relative(path) => base.and_then(|base| base.inside(path)),
            FileKind::Whole(_) | FileKind::Home(_) if self.is_elsewhere() => None,
            FileKind::Whole(path) => Place::new(path).ok(),
            FileKind::Home(path) => engine.home().and_then(|home| home.inside(path)),
        };
        found.ok_or_else(none)
    }
}

fn each_text(value: &mut Value, change: &impl Fn(&str) -> String) {
    match value {
        Value::String(text) => *text = change(text),
        Value::Array(list) => list.iter_mut().for_each(|it| each_text(it, change)),
        Value::Object(fields) => fields.values_mut().for_each(|it| each_text(it, change)),
        Value::Null | Value::Bool(_) | Value::Number(_) => {}
    }
}
fn name(place: &Place) -> &str {
    if place.name().is_empty() { "/" } else { place.name() }
}

/// Each path in a text, by its last part. One starts at `/`, `~/` or `C:\` after a start, a space or a mark, and ends at a
/// quote, a bracket or the line's end. It goes on across a space only to a word with another `/` (`/Users/jane doe/x`).
/// The address of a page isn't one.
fn without_folders(text: &str) -> String {
    let mut out = String::new();
    let mut rest = text;
    let mut before = None;
    while let Some(c) = rest.chars().next() {
        if rest.starts_with("://") && !rest.starts_with(":///") && !is_file_scheme(&out) {
            let (address, after) = rest.split_at(rest.find([' ', '\t', '\n', '"', '\'', '`', ')', ']', '>']).unwrap_or(rest.len()));
            out += address;
            rest = after;
        } else if starts_path(rest) && !before.is_some_and(is_word) {
            let (path, after) = rest.split_at(path_length(rest));
            let core = path.trim_end_matches(['.', ',', ':', ';', '!', '?', '/', '\\']);
            out += core.rsplit(['/', '\\']).next().unwrap_or_default();
            out += &path[core.len()..];
            before = path.chars().last();
            rest = after;
        } else {
            out.push(c);
            before = Some(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    out
}
fn is_file_scheme(out: &str) -> bool {
    let Some(at) = out.len().checked_sub(4) else { return false };
    let Some(prefix) = out.get(..at) else { return false };
    out[at..].eq_ignore_ascii_case("file") && !prefix.chars().next_back().is_some_and(|c| is_word(c) || c == '+')
}
fn is_word(c: char) -> bool {
    c.is_alphanumeric() || matches!(c, '_' | '.' | '-')
}
fn starts_path(text: &str) -> bool {
    let bytes = text.as_bytes();
    let drive = matches!(bytes, [letter, b':', b'\\' | b'/', ..] if letter.is_ascii_alphabetic());
    text.starts_with('/') || text.starts_with("~/") || drive
}
fn path_length(text: &str) -> usize {
    let ends = |c: char| matches!(c, '\n' | '\r' | '"' | '\'' | '`' | '(' | ')' | '[' | ']' | '<' | '>' | '{' | '}' | '|');
    let mut at = 0;
    loop {
        at += text[at..].find(|c| c == ' ' || c == '\t' || ends(c)).unwrap_or(text.len() - at);
        let after = text[at..].trim_start_matches([' ', '\t']);
        if after.len() == text.len() - at || after.is_empty() {
            return at;
        }
        // a space: does the next word go on with a folder?
        let word = after.find(|c| c == ' ' || c == '\t' || c == '/' || c == '\\' || ends(c)).unwrap_or(after.len());
        if word == 0 || !after[word..].starts_with(['/', '\\']) {
            return at;
        }
        at = text.len() - after.len() + word;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// v1's cases (`ui_view_redacts_paths_in_text`), and what they missed.
    #[test]
    fn a_text_loses_its_folders() {
        for (text, want) in [
            ("duplicate: /Users/jane doe/My Repo/AGENTS.md and /Users/jane doe/My Repo/CLAUDE.md", "duplicate: AGENTS.md and CLAUDE.md"),
            (r#"read "/Users/jane doe/notes.md" twice"#, r#"read "notes.md" twice"#),
            ("(/Users/jane/x/y.md)", "(y.md)"),
            ("from file:///Users/jane/proj/z.md, then", "from file:z.md, then"),
            ("file://localhost/Users/ada/private/app.js", "file:app.js"),
            ("from FILE://localhost/Users/ada/private/app.js, then", "from FILE:app.js, then"),
            ("file://my-mac.local/Users/jane doe/private/app.js", "file:app.js"),
            ("see https://example.com/a/b (or file://localhost/Users/ada/x.js)", "see https://example.com/a/b (or file:x.js)"),
            ("profile://example.com/a/b", "profile://example.com/a/b"),
            ("project:/Users/jane/proj", "project:proj"),
            ("~/jane-stuff/a.md changed", "a.md changed"),
            (r"C:\Users\jane\b.md", "b.md"),
            ("/Users/jane/repo/", "repo/"),
            ("and/or 1/2 stays", "and/or 1/2 stays"),
            ("see https://example.com/a/b (or /Users/jane/x)", "see https://example.com/a/b (or x)"),
            ("no path at all", "no path at all"),
            ("ö/Users/jane/ü.md", "ö/Users/jane/ü.md"),
            ("é: /Users/jane/ü.md é", "é: ü.md é"),
            ("two\n/Users/jane/a\n/Users/jane/b", "two\na\nb"),
            ("", ""),
        ] {
            assert_eq!(without_folders(text), want, "{text}");
        }
    }
}
