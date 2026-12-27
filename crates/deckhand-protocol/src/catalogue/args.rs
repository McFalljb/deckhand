//! The arguments that several commands have, each with one name and one meaning, and how one is written down.
//! `gen::catalogue` refuses a second name for what one of these is.

use super::{Arg, Many, Need, Takes, names::Reader};

/// One that has to be given, and goes by its place on a command line.
pub const fn must(name: &'static str, takes: Takes, about: &'static str) -> Arg {
    Arg { name, takes, many: Many::One, by_place: true, need: Need::Must, about, into: name, beside: None, with: &[], from_outside: false, whole: false }
}
/// One that can be left out: `without` says what happens then.
pub const fn may(name: &'static str, takes: Takes, about: &'static str, without: &'static str) -> Arg {
    Arg { need: Need::May(without), by_place: false, ..must(name, takes, about) }
}
/// Yes or no, and it has to be said which.
pub const fn say(name: &'static str, about: &'static str) -> Arg {
    must(name, Takes::Truth, about).flag()
}
/// Yes or no, and without it `without`.
pub const fn on(name: &'static str, about: &'static str, without: &'static str) -> Arg {
    may(name, Takes::Truth, about, without)
}

impl Arg {
    /// By its name on a command line, too.
    pub const fn flag(self) -> Self {
        Self { by_place: false, ..self }
    }
    pub const fn placed(self) -> Self {
        Self { by_place: true, ..self }
    }
    pub const fn may(self, without: &'static str) -> Self {
        Self { need: Need::May(without), by_place: false, ..self }
    }
    pub const fn one_of(self, which: &'static str) -> Self {
        Self { need: Need::OneOf(which), by_place: false, ..self }
    }
    pub const fn usually(self, value: &'static str) -> Self {
        Self { need: Need::Usually(value), by_place: false, ..self }
    }
    pub const fn into(self, into: &'static str) -> Self {
        Self { into, ..self }
    }
    /// `kind` in the same object is this.
    pub const fn kind(self, kind: &'static str) -> Self {
        self.beside("kind", kind)
    }
    pub const fn beside(self, key: &'static str, value: &'static str) -> Self {
        Self { beside: Some((key, value)), ..self }
    }
    pub const fn with(self, with: &'static [(&'static str, &'static str)]) -> Self {
        Self { with, ..self }
    }
    pub const fn from_outside(self) -> Self {
        Self { from_outside: true, ..self }
    }
    /// It is a file's text, of which the end of its last line is a part.
    pub const fn whole(self) -> Self {
        Self { whole: true, ..self }
    }
    pub const fn many(self, many: Many) -> Self {
        Self { many, ..self }
    }
    /// Under another name than its idea has, because both are arguments of the command.
    pub const fn named(self, name: &'static str) -> Self {
        Self { name, ..self }
    }
    /// Of another kind than its idea, because the command has another type there.
    pub const fn takes(self, takes: Takes) -> Self {
        Self { takes, ..self }
    }
    pub const fn about(self, about: &'static str) -> Self {
        Self { about, ..self }
    }

    /// What it is, as a sentence for this reader. `args`: it and those beside it, which it may name. It names no other
    /// command and no tool, so it is the same for every agent that has this one.
    pub fn is(&self, args: &[Self], reader: Reader<'_>) -> String {
        let about = reader.text(self.about, args);
        let mut rest = about.chars();
        rest.next().map_or(String::new(), |first| first.to_uppercase().chain(rest).chain(['.']).collect())
    }
    /// Nothing works without it.
    pub fn is_always_needed(&self) -> bool {
        self.need == Need::Must && self.with.is_empty()
    }
    /// With what it goes: "`place` `tab`", "`--changed` or `--all`".
    pub fn goes_with(&self, args: &[Self], reader: Reader<'_>) -> String {
        let others = self.with.iter().map(|(name, word)| (args.iter().find(|arg| arg.name == *name).expect("held by `gen::catalogue`"), word));
        others.map(|(other, word)| if word.is_empty() { reader.arg(other) } else { format!("{} `{word}`", reader.arg(other)) }).collect::<Vec<_>>().join(" or ")
    }
    /// Whether it is needed, with what it goes, and what happens without it.
    pub fn needed(&self, args: &[Self], reader: Reader<'_>) -> String {
        if !self.with.is_empty() {
            let (with, alone) = (self.goes_with(args, reader), Self { with: &[], ..*self });
            return if self.need == Need::Must { format!("Needed with {with}, else refused.") } else { format!("Only with {with}, else refused. {}", alone.needed(args, reader)) };
        }
        match self.need {
            Need::Must => "Needed.".into(),
            Need::May(without) => format!("Without it: {}.", reader.text(without, args)),
            Need::OneOf(which) => format!("One of these is needed: {}.", reader.text(which, args)),
            Need::Usually(value) => format!("Without it: `{value}`."),
        }
    }
}

use Many::{Again, Commas};
use Takes::{Line, Long, Mark, Number, Path, Text, Time};

pub const TAB: Arg = must("tab", Text, "a tab's id, like `tab_7`");
pub const SESSION: Arg = must("session", Text, "a session's id, like `ses_3`");
pub const OWN_SESSION: Arg = SESSION.may("your own session");
pub const PROJECT: Arg = must("project", Text, "a project's id, like `prj_2`");
pub const CONVERSATION: Arg = must("conversation", Text, "a conversation's id, starting with `conv_`");
pub const PANE: Arg = must("pane", Text, "a pane's id, like `pane_4`");
pub const AGENT: Arg = must("agent", Text, "an agent: its id, like `agt_5`, its tab, `parent` or `atlas`");
pub const HARNESS: Arg = must("harness", Text, "`pi`, `claude`, `codex`, `antigravity`, `copilot`, or a name from your list in Settings");
pub const MAIL: Arg = must("mail", Text, "a message's id, like `mail_3`");
pub const COMMENT: Arg = must("comment", Text, "a comment's id, like `com_2`");
pub const DOC: Arg = must("doc", Text, "an open document's id, like `doc_4`");
pub const DOCK: Arg = must("dock", Text, "a Dry Dock's id, starting with `dock_`");
pub const RECIPE: Arg = must("recipe", Text, "a recipe's id, starting with `recipe_`");
pub const JOB: Arg = must("job", Text, "a job's id, the name of its note");
pub const RUN: Arg = must("run", Text, "a run's id, starting with `run_`");
pub const SERVICE: Arg = must("service", Text, "a service's id, like `u/web`");
pub const PLUGIN: Arg = must("plugin", Text, "a plugin's id");
pub const SKILL: Arg = must("skill", Text, "a skill's name");
pub const NOTE: Arg = must("note", Text, "a note's whole id as it was printed, like `note_k3x9#9f3c01aa`");
pub const BLOCK: Arg = must("block", Text, "a block's whole id as it was printed, like `tl_k3x9.1232-1235#2`");
pub const REQUEST: Arg = must("request", Text, "a request's id, starting with `req_`");
/// (in the command it is its `role`)
pub const PROFILE: Arg = must("profile", Line, "an agent profile's name, like `reviewer`").into("role");
pub const TEMPLATE: Arg = must("template", Text, "a setup template's id, starting with `tpl_`");
pub const BACKUP: Arg = must("backup", Text, "a backup's id, starting with `adopt_`");

pub const PATH: Arg = must("path", Path, "a file or folder: a whole path, `~/…`, or one from the folder you are in");
/// For a command that can name a session, whose folder the core knows.
pub const PATH_THERE: Arg = PATH.about("a file: a whole path, `~/…`, or one from the folder of the {--session} you name, or else from the one you are in");
pub const FOLDER: Arg = must("folder", Path, "a folder: a whole path, `~/…`, or one from the folder you are in");
pub const FROM: Arg = must("from", Path, "the file or folder there is");
pub const TO: Arg = must("to", Path, "where it goes: the whole new path, with its name");
/// What a harness keeps itself.
pub const SOURCE: Arg = must("source", Path, "the path of the harness's own file or folder");
pub const TEXT: Arg = must("text", Long, "the text");
pub const NAME: Arg = must("name", Line, "a name");
pub const TITLE: Arg = must("title", Line, "a title of a few words");
pub const URL: Arg = must("url", Text, "a web address: `example.com`, `http://localhost:3000`");
pub const LINE: Arg = must("line", Number, "a line's number, counted from 1");
pub const ANCHOR: Arg = must("anchor", Line, "a heading's id: `setup` for `## Setup`");
pub const MODEL: Arg = must("model", Line, "a model, as its harness names it");
pub const THINKING: Arg = must("thinking", Line, "how much it thinks, as its harness names it");
pub const ACCOUNT: Arg = must("account", Line, "an account of the harness, by its name in Deckhand");
pub const HASH: Arg = must("hash", Text, "the hash of the text you changed, so that nobody's edit is lost").may("it isn't checked whether somebody changed it");
pub const VERSION: Arg = must("version", Number, "the version you saw, so that nobody's edit is lost").may("it isn't checked whether somebody changed it");
pub const DIGEST: Arg = must("digest", Text, "the digest of the preview you agree to").may("nothing is changed, and you see what would be");
pub const WHY: Arg = must("why", Line, "why, in one sentence, for the user").may("the record has no reason");
pub const LINKS_TOO: Arg = on("links_too", "remove the links that lead to it, too", "links to it stay");
pub const ARCHIVE_SOURCE: Arg = on("archive_source", "put the harness's own away, so that only Deckhand's is left", "both stay");

/// `usual`: how many without it. The answer still has no more than fits its budget, and a cursor for the rest.
pub const fn limit(usual: &'static str) -> Arg {
    must("limit", Number, "how many at most").usually(usual)
}
pub const AFTER: Arg = may("after", Line, "where to go on: what the last answer ended with", "from the start");
pub const AFTER_SEQ: Arg = may("after", Number, "where to go on: what the last answer ended with, or its `next` once more has come", "from the oldest that is kept");
pub const TIMEOUT: Arg = must("timeout_ms", Number, "how long to wait at most, in milliseconds");
pub const SINCE: Arg = must("since", Time, "a day or a time, like `2026-12-24`");

/// For everything there is, beside the one that can be named instead.
pub const ALL: Arg = must("all", Mark("true"), "all there are").flag().into("which.all");
/// Where something is offered: a skill or an agent profile.
pub const EVERYWHERE: Arg = must("everywhere", Mark("true"), "in every project").flag();
/// Where a choice counts. A project's own choice comes first.
/// Chats are in no project, and have tools of their own.
pub const IN_CHATS: Arg = must("chats", Mark("true"), "in chats, which are in no project").into("place.chats");
pub const DEFAULT: Arg = must("default", Mark("true"), "wherever a project didn't choose for itself").into("place.default").one_of(DEFAULT_OR);
pub const IN_PROJECT: Arg = PROJECT.into("place.project").one_of(DEFAULT_OR);
const DEFAULT_OR: &str = "{--project}, or {--default}";

// Whose something is, and so who finds it.
pub const OWNER: Arg = must("owner", Text, "`everyone`, or leave it out and name a {--project} or {--folder}").into("owner.kind");
pub const OWNER_PROJECT: Arg = PROJECT.into("owner.project").kind("project");
pub const OWNER_FOLDER: Arg = FOLDER.into("owner.folder").kind("folder");
pub const JOB_OWNER: Arg = must("owner", Text, "`atlas`, `chats` or `nobody`, or leave it out and name a {--project}").into("owner.kind");

// In a page. What says a point and what says a selector go into the same object, so both together are refused.
pub const SELECTOR: Arg = must("selector", Line, "a simple CSS selector (tags, `#id`, `.class`, with spaces or `>` between them), or a reference of the last outline, like `ref=e12`");
const TARGET: &str = "{--selector}, or {--x} and {--y}";
pub const AT: Arg = SELECTOR.into("at.selector").kind("selector").one_of(TARGET).placed();
pub const X: Arg = must("x", Number, "pixels from the left of what is shown").into("at.x").kind("point").one_of(TARGET);
pub const Y: Arg = must("y", Number, "pixels from the top of what is shown").into("at.y").kind("point").one_of(TARGET);
pub const IN_FIELD: Arg = SELECTOR.may("what has the keyboard in the page");
pub const RECT: Arg = may("rect", Takes::Numbers(&["x", "y", "w", "h"]), "only this part, in pixels: `0,0,800,600`", "all that is shown");

pub const fn paths(about: &'static str) -> Arg {
    must("paths", Path, about).many(Again)
}
/// Several ids or words.
pub const fn some(name: &'static str, about: &'static str) -> Arg {
    must(name, Text, about).many(Commas).flag()
}
/// Only in some projects and folders, with some harnesses, for some models. `within`: the object that says so.
macro_rules! scope {
    ($within:literal, $need:ident($says:expr)) => {
        [
            EVERYWHERE.into(concat!($within, ".all")).$need($says),
            some("projects", "only in these projects, like `prj_2`").into(concat!($within, ".projects")).$need($says),
            must("folders", Path, "only in this folder, if it is no project. Say it again for each one").many(Again).flag().into(concat!($within, ".folders")).$need($says),
            some("harnesses", "only with these harnesses").into(concat!($within, ".harnesses")).$need($says),
            some("models", "only for these models").takes(Line).into(concat!($within, ".models")).$need($says),
        ]
    };
}
pub const SCOPE: [Arg; 5] = scope!("scope", one_of("{--everywhere}, or {--projects}, {--folders}, {--harnesses} or {--models}"));
pub const CHANGED_SCOPE: [Arg; 5] = scope!("scope", one_of(SKILL_CHANGE));
/// (of a skill: where it is offered, whether Atlas may change it, or both)
pub const SKILL_CHANGE: &str = "{--everywhere}, or {--projects}, {--folders}, {--harnesses} and {--models}, which take the place of all that was said before, or {--atlas_may_change}";
pub const NEW_SCOPE: [Arg; 5] = scope!("scope", may("it stays as it is. A new one has to say it"));
