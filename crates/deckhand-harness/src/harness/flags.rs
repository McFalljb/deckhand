//! What the user has Deckhand give a harness besides: **words, and never a shell's text.** Nothing in them is evaluated.
//!
//! One place knows what each flag of a harness means: its [`Flags`]. So the same choice in another spelling takes the place of the first
//! one and doesn't stand beside it, and a model that somebody writes as a flag is the model.
//!
//! | Who starts it | Their own | The project's | The user's for everywhere |
//! |---|---|---|---|
//! | the user, by hand | all | all | all, where the project has none |
//! | whoever else | without those that weaken it, but for a script's own, and what the user gave this very agent | those that are `Safe` | none |
//!
//! **What somebody says now is refused if it is wrong. What was saved falls away as a whole, and that is said.** Neither sentence has what
//! stands behind a flag, nor a word that is none: that can be a secret.

use std::collections::BTreeSet;

use deckhand_files::parsers::shell::{Unfinished, arguments, quote};
use deckhand_protocol::{
    error::{ErrorCode, Refusal},
    text::Line,
};

use super::adapter::Facts;
use crate::limits::{FLAG_BYTES_MAX, FLAG_WORDS_MAX, FLAGS_BYTES_MAX, client::LINE_CHARS_MAX};

/// What a harness takes.
#[derive(Debug)]
pub struct Flags {
    pub these: &'static [Flag],
    /// The user may give others, too. Each counts as one that weakens.
    pub others: bool,
    /// It reads `--flag=value` as one word. (Else that is another flag.)
    pub joins: bool,
    /// How much it can think, if only these words say it. Then a model can end in `:` and one of them.
    pub thinks: &'static [&'static str],
    /// With this one it never asks: what the user's own switch for that gives it.
    pub never_asks: Option<&'static str>,
}
#[derive(Debug)]
pub struct Flag {
    /// As it is written, like `--model`.
    pub name: &'static str,
    /// The same with one letter.
    pub short: Option<char>,
    pub value: Value,
    pub means: Means,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Value {
    None,
    /// It can say `=false`, and then it is as if it weren't there.
    Switch,
    One,
    /// All words up to the next flag.
    Many,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Means {
    /// Deckhand gives it itself, from what stands in a wish. Nobody else does.
    Ours,
    /// Nobody gives it, and why, as a sentence.
    Never(&'static str),
    /// Which account it is, and in which folder it works, is chosen elsewhere: with these it would be another one than is shown.
    Account,
    Folder,
    Model,
    Thinking,
    /// Whoever sees it, and whoever gives it, nothing can come of that.
    Safe,
    /// It gives the agent no more, and only the user gives it.
    Plain,
    /// How much it asks, or what it is kept from. Any other value than these weakens it.
    Asks(&'static [&'static str]),
    /// With it the agent asks less, or may more.
    Weakens,
    /// Its value is a setting and what that is to be, `key=value`. One that isn't here weakens. `key.*`: with all that is in it.
    /// Beside each stands the flag that is the same choice.
    Setting(&'static [(&'static str, Means, Option<&'static str>)]),
}

const fn flag(name: &'static str, value: Value, means: Means) -> Flag {
    Flag { name, short: None, value, means }
}
const fn short(name: &'static str, short: char, value: Value, means: Means) -> Flag {
    Flag { name, short: Some(short), value, means }
}

// ---- what is known of each harness

const EXITS: Means = Means::Never("It prints something and ends.");
const PRINTS: Means = Means::Never("It wouldn't run in a tab.");
const EXTENSIONS: Means = Means::Never("Deckhand's own integration comes as an extension.");
const TALKS: Means = Means::Never("Deckhand says which conversation it is in.");
const ELSEWHERE: Means = Means::Never("It would run somewhere else than in this tab.");
const FEATURES: Means = Means::Never("Choose its features in its own settings.");
const PROFILES: Means = Means::Never("Choose a profile with `--profile`.");

pub static PI: Flags = {
    use {Means::*, Value::*};
    const F: &[Flag] = &[
        flag("--provider", One, Safe),
        flag("--model", One, Model),
        flag("--thinking", One, Thinking),
        flag("--models", One, Safe),
        flag("--tui-mode", One, Safe),
        flag("--use-theme", One, Safe),
        flag("--offline", None, Safe),
        flag("--verbose", None, Safe),
        flag("--no-mcp", None, Safe),
        short("--extension", 'e', One, EXTENSIONS),
        flag("--no-extensions", None, EXTENSIONS),
        flag("--session", One, TALKS),
        flag("--session-id", One, TALKS),
        flag("--session-dir", One, TALKS),
        flag("--fork", One, TALKS),
        flag("--no-session", None, TALKS),
        short("--continue", 'c', None, TALKS),
        short("--resume", 'r', None, TALKS),
        short("--print", 'p', None, PRINTS),
        flag("--mode", One, PRINTS),
        flag("--export", One, EXITS),
        flag("--list-models", None, EXITS),
        short("--help", 'h', None, EXITS),
        short("--version", 'v', None, EXITS),
        // (its name is last: what follows it looks like a key to `deckhand_files::secrets`)
        Flag { value: One, means: Never("Every program of yours could read the key."), short: Option::None, name: "--api-key" },
        flag("--no-tools", None, Never("Deckhand's own tools would be gone.")),
    ];
    Flags { these: F, others: false, joins: false, thinks: &["off", "minimal", "low", "medium", "high", "xhigh"], never_asks: Option::None }
};
pub static CLAUDE: Flags = {
    use {Means::*, Value::*};
    const F: &[Flag] = &[
        flag("--model", One, Model),
        flag("--effort", One, Thinking),
        flag("--verbose", None, Safe),
        flag("--permission-mode", One, Asks(&["default", "plan"])),
        flag("--dangerously-skip-permissions", Switch, Asks(&[])),
        flag("--allow-dangerously-skip-permissions", Switch, Asks(&[])),
        flag("--allowedTools", Many, Weakens),
        flag("--allowed-tools", Many, Weakens),
        flag("--permission-prompt-tool", One, Weakens),
        flag("--settings", One, Weakens),
        flag("--agents", One, Weakens),
        flag("--add-dir", Many, Weakens),
        flag("--plugin-dir", Many, Ours),
        flag("--session-id", One, Ours),
        flag("--fork-session", None, Ours),
        short("--resume", 'r', Many, TALKS),
        short("--continue", 'c', None, TALKS),
        short("--print", 'p', None, PRINTS),
    ];
    Flags { these: F, others: true, joins: true, thinks: &[], never_asks: Some("--dangerously-skip-permissions") }
};
pub static CODEX: Flags = {
    use {Means::*, Value::*};
    const SANDBOX: Means = Asks(&["read-only", "workspace-write"]);
    const APPROVAL: Means = Asks(&["untrusted", "on-request"]);
    const HOOKS: Means = Never("Deckhand's own hooks are there.");
    const F: &[Flag] = &[
        short("--model", 'm', One, Model),
        short("--sandbox", 's', One, SANDBOX),
        short("--ask-for-approval", 'a', One, APPROVAL),
        flag("--approve-for-me", None, Asks(&[])),
        flag("--dangerously-bypass-approvals-and-sandbox", None, Asks(&[])),
        short(
            "--config",
            'c',
            One,
            Setting(&[
                ("model", Model, Some("--model")),
                ("model_reasoning_effort", Thinking, Option::None),
                ("sandbox_mode.*", SANDBOX, Some("--sandbox")),
                ("approval_policy.*", APPROVAL, Some("--ask-for-approval")),
                ("sandbox_workspace_write.*", Asks(&[]), Option::None),
                ("hooks.*", HOOKS, Option::None),
                ("mcp_servers", Never("Deckhand's own tools are in there."), Option::None),
                ("mcp_servers.deckhand.*", Never("Those are Deckhand's own tools."), Option::None),
                ("features.*", FEATURES, Option::None),
                ("profile.*", PROFILES, Option::None),
                ("profiles.*", PROFILES, Option::None),
            ]),
        ),
        flag("--add-dir", One, Weakens),
        flag("--local-provider", One, Weakens),
        flag("--oss", None, Plain),
        flag("--search", None, Plain),
        flag("--no-alt-screen", None, Safe),
        flag("--strict-config", None, Safe),
        // (it can say anything that a setting can)
        short("--profile", 'p', One, Weakens),
        flag("--no-daemon", None, Ours),
        short("--cd", 'C', One, Folder),
        flag("--worktree", Many, Folder),
        flag("--dangerously-bypass-hook-trust", None, Never("Every hook would run, a repository's too.")),
        flag("--remote", One, ELSEWHERE),
        flag("--remote-auth-token-env", One, ELSEWHERE),
        flag("--last", None, TALKS),
        flag("--all", None, TALKS),
        flag("--include-non-interactive", None, TALKS),
        short("--image", 'i', One, Never("Deckhand gives it its first prompt.")),
        flag("--enable", One, FEATURES),
        flag("--disable", One, FEATURES),
        short("--help", 'h', None, EXITS),
        short("--version", 'V', None, EXITS),
    ];
    Flags { these: F, others: false, joins: true, thinks: &[], never_asks: Some("--dangerously-bypass-approvals-and-sandbox") }
};
pub static ANTIGRAVITY: Flags = {
    use {Means::*, Value::*};
    const PROJECTS: Means = Never("Its projects are its own.");
    const F: &[Flag] = &[
        flag("--model", One, Model),
        flag("--effort", One, Thinking),
        flag("--mode", One, Asks(&["plan"])),
        flag("--dangerously-skip-permissions", Switch, Asks(&[])),
        flag("--sandbox", Switch, Safe),
        flag("--add-dir", One, Weakens),
        // (an agent's file can say which tools it has)
        flag("--agent", One, Weakens),
        short("--print", 'p', None, PRINTS),
        flag("--prompt", One, PRINTS),
        flag("--output-format", One, PRINTS),
        flag("--input-format", One, PRINTS),
        flag("--json-schema", One, PRINTS),
        flag("--print-timeout", One, PRINTS),
        flag("--disable-slash-commands", None, PRINTS),
        flag("--remote-agent", One, ELSEWHERE),
        flag("--remote-control", One, ELSEWHERE),
        flag("--conversation", One, TALKS),
        short("--resume", 'r', One, TALKS),
        short("--continue", 'c', None, TALKS),
        flag("--settings", One, Ours),
        flag("--project", One, PROJECTS),
        flag("--new-project", None, PROJECTS),
        flag("--gemini_dir", One, Account),
        flag("--gemini-dir", One, Account),
        flag("--app_data_dir", One, Account),
        flag("--app-data-dir", One, Account),
    ];
    Flags { these: F, others: false, joins: true, thinks: &[], never_asks: Some("--dangerously-skip-permissions") }
};
pub static COPILOT: Flags = {
    use {Means::*, Value::*};
    const F: &[Flag] = &[
        flag("--model", One, Model),
        flag("--effort", One, Thinking),
        flag("--reasoning-effort", One, Thinking),
        flag("--allow-all", None, Asks(&[])),
        flag("--yolo", None, Asks(&[])),
        flag("--no-sandbox", None, Asks(&[])),
        flag("--sandbox", None, Plain),
        flag("--allow-tool", One, Weakens),
        flag("--allow-url", One, Weakens),
        flag("--add-dir", One, Weakens),
        flag("--agent", One, Weakens),
        flag("--deny-tool", One, Plain),
        flag("--deny-url", One, Plain),
        flag("--no-auto-update", None, Safe),
        short("--resume", 'r', One, TALKS),
        flag("--continue", None, TALKS),
        flag("--session-id", One, Ours),
        flag("--plugin-dir", One, Ours),
        flag("--additional-mcp-config", One, Ours),
        flag("--config-dir", One, Account),
        short("--prompt", 'p', One, PRINTS),
        flag("--acp", None, PRINTS),
        flag("--server", None, PRINTS),
        flag("--port", One, PRINTS),
        flag("--remote", None, ELSEWHERE),
        flag("--connect", One, ELSEWHERE),
        flag("--worktree", One, Folder),
        short("--help", 'h', None, EXITS),
        short("--version", 'v', None, EXITS),
    ];
    Flags { these: F, others: false, joins: true, thinks: &[], never_asks: Some("--allow-all") }
};

// ---- reading them

/// One flag with all its words.
#[derive(Clone, PartialEq)]
pub(super) struct Given {
    /// What it is a choice of: the same for each spelling of that.
    of: String,
    is: Is,
    words: Vec<String>,
}
#[derive(Clone, PartialEq)]
enum Is {
    Model(String),
    Thinking(String),
    Safe,
    /// `asks`: it says how much the agent asks, or what it is kept from.
    Other {
        asks: bool,
        weakens: bool,
    },
}
impl Given {
    pub fn weakens(&self) -> bool {
        matches!(self.is, Is::Other { weakens: true, .. })
    }
    pub fn is_safe(&self) -> bool {
        self.is == Is::Safe
    }
    pub fn asks(&self) -> bool {
        matches!(self.is, Is::Other { asks: true, .. })
    }
    /// (For a sentence. Of a setting only which one it is of, and never that.)
    pub fn name(&self) -> String {
        shown(self.of.split(' ').next().unwrap_or_default())
    }
}
/// What stands in a line that the user wrote.
pub(super) fn split(line: &str) -> Result<Vec<String>, Refusal> {
    if line.len() > FLAGS_BYTES_MAX {
        return Err(too_long());
    }
    arguments(line).map_err(|why| {
        bad(match why {
            Unfinished::SingleQuote => "A ' isn't closed.",
            Unfinished::DoubleQuote => "A \" isn't closed.",
            Unfinished::Backslash => "There is a backslash at the end of the flags.",
        })
    })
}
/// In one line. [`split`] gives them back.
pub(super) fn join(words: &[String]) -> String {
    words.iter().map(|word| quote(word)).collect::<Vec<_>>().join(" ")
}
/// The same, if it can be shown like that: with its quotes it is longer than what somebody has written.
pub(super) fn in_a_line(words: &[String]) -> Result<Line, Refusal> {
    Line::new(join(words)).map_err(|_| bad(format!("With their quotes these flags are more than {LINE_CHARS_MAX} signs.")))
}
pub(super) fn words(all: &[Given]) -> Vec<String> {
    all.iter().flat_map(|it| it.words.iter().cloned()).collect()
}

/// Every flag, if this harness takes all of them.
pub(super) fn read(facts: &Facts, words: &[String]) -> Result<Vec<Given>, Refusal> {
    if words.len() > FLAG_WORDS_MAX || words.iter().map(String::len).sum::<usize>() > FLAGS_BYTES_MAX {
        return Err(too_long());
    }
    if words.iter().any(|word| word.is_empty() || word.len() > FLAG_BYTES_MAX || word.contains(['\0', '\r', '\n'])) {
        return Err(bad("A flag is empty, too long, or in several lines."));
    }
    let mut rest = words;
    let mut all = vec![];
    while !rest.is_empty() {
        let (given, len) = one(facts, rest)?;
        all.push(given);
        rest = &rest[len..];
    }
    Ok(all)
}
/// The first of them, and how many words it has.
fn one(facts: &Facts, words: &[String]) -> Result<(Given, usize), Refusal> {
    let (flags, name) = (facts.flags, facts.name);
    let word = &*words[0];
    let is_flag = word.starts_with('-') && word.len() > 1 && word != "--";
    if !is_flag {
        return Err(bad(format!("One word is no flag, and {name} would take it for a prompt or a command.")));
    }
    let letter = word[1..].chars().next().filter(|letter| *letter != '-');
    let (called, joined) = match letter {
        Some(letter) => {
            let rest = &word[1 + letter.len_utf8()..];
            (&word[..1 + letter.len_utf8()], (!rest.is_empty()).then(|| rest.strip_prefix('=').unwrap_or(rest)))
        }
        None => word.split_once('=').map_or((word, None), |(called, value)| (called, Some(value))),
    };
    let known = flags.these.iter().find(|it| if letter.is_some() { it.short == letter } else { it.name == called });
    let shown = shown(known.map_or(called, |it| it.name));
    let refused = |why: &str| Err(bad(format!("{shown}: {why}")));
    match known.map(|it| it.means) {
        Some(Means::Ours) => return Err(bad(format!("Deckhand gives {name} its {shown} itself."))),
        Some(Means::Never(why)) => return refused(why),
        Some(Means::Account) => return refused("Choose the account instead."),
        Some(Means::Folder) => return refused("It works in the folder of its tab."),
        None if !flags.others => return Err(bad(format!("Deckhand doesn't give {name} {shown}."))),
        // (several letters in one word are several flags, and one of them could be Deckhand's)
        None if letter.is_some() && joined.is_some() => return Err(bad("Write each flag by itself.")),
        _ => {}
    }
    if letter.is_none() && joined.is_some() && !flags.joins {
        return refused("Write its value as a word of its own.");
    }
    let behind = words[1..].iter().take_while(|word| !word.starts_with('-')).count();
    let (value, len) = match (known.map_or(Value::Many, |it| it.value), joined) {
        (Value::None, Some(_)) => return refused("It has no value."),
        (Value::Switch, Some(value)) if !["true", "false"].contains(&value) => return refused("It is only `true` or `false`."),
        (Value::None | Value::Switch, value) => (value, 1),
        (Value::One | Value::Many, Some("")) => return refused("It needs a value."),
        (Value::One, None) if behind == 0 => return refused("It needs a value."),
        (Value::Many, None) if behind == 0 && known.is_some() => return refused("It needs a value."),
        // (one that has its value in the same word takes no other: what follows would be a prompt)
        (Value::One | Value::Many, Some(value)) => (Some(value), 1),
        (Value::One, None) => (Some(&*words[1]), 2),
        (Value::Many, None) => (words.get(1).filter(|_| behind > 0).map(|word| &**word), 1 + behind),
    };
    let (of, is) = match known {
        None => (called.to_owned(), Is::Other { asks: false, weakens: true }),
        Some(it) => meaning(it, value.unwrap_or_default()).map_err(|why| bad(format!("{shown}: {why}")))?,
    };
    Ok((Given { of, is, words: words[..len].to_vec() }, len))
}
fn meaning(flag: &Flag, value: &str) -> Result<(String, Is), &'static str> {
    let is = |means, value: &str| match means {
        Means::Model => Is::Model(value.into()),
        Means::Thinking => Is::Thinking(value.into()),
        Means::Safe if value != "false" => Is::Safe,
        Means::Plain => Is::Other { asks: false, weakens: false },
        Means::Asks(harmless) => Is::Other { asks: true, weakens: value != "false" && !harmless.contains(&value) },
        _ => Is::Other { asks: false, weakens: true },
    };
    let Means::Setting(all) = flag.means else {
        let of = if let Means::Model | Means::Thinking = flag.means { String::new() } else { flag.name.into() };
        return Ok((of, is(flag.means, value)));
    };
    let bare = |text: &str| text.trim().trim_matches(['"', '\'']).trim().to_owned();
    let (key, value) = value.split_once('=').filter(|(key, _)| !key.trim().is_empty()).ok_or("Write it as `key=value`.")?;
    let (key, value) = (key.split('.').map(bare).collect::<Vec<_>>().join("."), bare(value));
    let is_in = |known: &str| known.strip_suffix(".*").map_or(key == known, |known| key.strip_prefix(known).is_some_and(|rest| rest.is_empty() || rest.starts_with('.')));
    let Some((_, means, same)) = all.iter().find(|(known, ..)| is_in(known)) else {
        return Ok((format!("{} {key}", flag.name), is(Means::Weakens, "")));
    };
    match means {
        Means::Never(why) => Err(why),
        means => Ok((same.map_or_else(|| format!("{} {key}", flag.name), String::from), is(*means, &value))),
    }
}
/// As a sentence may name it.
fn shown(flag: &str) -> String {
    let body = flag.trim_start_matches('-');
    let is_one = flag.len() <= 48 && !body.is_empty() && flag.len() - body.len() <= 2 && body.bytes().all(|it| it.is_ascii_alphanumeric() || b"-_".contains(&it));
    if is_one { format!("`{flag}`") } else { "that flag".into() }
}
fn bad(why: impl AsRef<str>) -> Refusal {
    let why = why.as_ref();
    let first = why.chars().next().map(|it| it.to_uppercase().to_string()).unwrap_or_default();
    Refusal::new(ErrorCode::BadArguments, format!("{first}{}", why.chars().skip(1).collect::<String>()))
}
fn too_long() -> Refusal {
    bad(format!("Those are too many flags: at most {FLAG_WORDS_MAX} words, and {FLAGS_BYTES_MAX} bytes in all."))
}

// ---- what they come to

/// The model, how much it thinks, and all other flags. Each of the first two is said once.
#[derive(Clone, PartialEq, Default)]
pub(super) struct Said {
    pub model: Option<Line>,
    pub thinking: Option<Line>,
    pub others: Vec<Given>,
}
/// What somebody says, by itself and by flags.
pub(super) fn said(facts: &Facts, model: Option<&Line>, thinking: Option<&Line>, flags: &[String]) -> Result<Said, Refusal> {
    let (mut models, mut thinkings) = (vec![], vec![]);
    models.extend(model.map(|it| it.as_str().to_owned()));
    thinkings.extend(thinking.map(|it| it.as_str().to_owned()));
    let mut others = vec![];
    for given in read(facts, flags)? {
        match given.is {
            Is::Model(model) => models.push(model),
            Is::Thinking(thinking) => thinkings.push(thinking),
            _ => others.push(given),
        }
    }
    for model in &mut models {
        if let Some((name, thinks)) = with_thinking(facts, model) {
            thinkings.push(thinks);
            *model = name;
        }
    }
    let once = |all: Vec<String>, what| match &all[..] {
        [] => Ok(None),
        [one] => Ok(Some(Line::cleaned(one.trim()))),
        _ => Err(bad(format!("Say only once {what}."))),
    };
    let (model, thinking) = (once(models, "which model it has")?, once(thinkings, "how much it thinks")?);
    let is_word = |it: &Line| !it.as_str().is_empty() && !it.as_str().starts_with('-');
    if !model.iter().chain(&thinking).all(is_word) {
        return Err(bad("A model has a name, and that is no flag."));
    }
    let knows = |it: &Line| facts.flags.thinks.is_empty() || facts.flags.thinks.contains(&&*it.as_str().to_lowercase());
    if !thinking.iter().all(knows) {
        return Err(bad(format!("{} thinks {}.", facts.name, facts.flags.thinks.join(", "))));
    }
    Ok(Said { model, thinking, others })
}
/// `demo:high` is `demo`, and that it thinks much. Anything else behind a `:` belongs to the name.
pub(super) fn with_thinking(facts: &Facts, model: &str) -> Option<(String, String)> {
    let (name, thinks) = model.rsplit_once(':').filter(|(name, _)| !name.is_empty())?;
    let thinks = thinks.to_lowercase();
    facts.flags.thinks.contains(&&*thinks).then(|| (name.into(), thinks))
}
/// What the user saves for later, a model and flags apart: so one can take the place of another.
pub(super) fn to_save(facts: &Facts, words: &[String]) -> Result<Vec<Given>, Refusal> {
    let Said { model, thinking, others } = said(facts, None, None, words)?;
    if model.is_some() || thinking.is_some() { Err(bad("Choose the model and how much it thinks by themselves, and not among the flags.")) } else { Ok(others) }
}
/// Saved ones and then somebody's own, without the saved ones that they say anew. If they can't be together, the saved ones fall away.
pub(super) fn merged(facts: &Facts, saved: &[Given], own: &[Given]) -> Result<Vec<Given>, Refusal> {
    let named: BTreeSet<_> = own.iter().map(|it| &it.of).collect();
    let all: Vec<_> = saved.iter().filter(|it| !named.contains(&it.of)).chain(own).cloned().collect();
    read(facts, &words(&all))
}
/// With the user's own switch it never asks. It is left out if a flag says already how much it asks.
pub(super) fn never_asks(facts: &Facts, all: &mut Vec<Given>) {
    let Some(flag) = facts.flags.never_asks.filter(|_| !all.iter().any(Given::asks)) else { return };
    if all.iter().map(|it| it.words.len()).sum::<usize>() < FLAG_WORDS_MAX {
        all.extend(read(facts, &[flag.into()]).expect("it is in its own table"));
    }
}
/// Refuses those that weaken, by the name of the first.
pub(super) fn only_harmless(facts: &Facts, all: &[Given]) -> Result<(), Refusal> {
    let Some(it) = all.iter().find(|it| it.weakens()) else { return Ok(()) };
    Err(bad(format!("With {} {} can ask less, or do more. Only the user starts it like that.", it.name(), facts.name)))
}
/// Whether an agent asks less with these than with those, or may more. **When in doubt, it does.** So does one that isn't told any more how
/// much it is to ask: nobody here knows what its harness does by itself. (Those that it had stay what they were, in the same order.)
pub(super) fn weakens(now: &[Given], before: &[Given]) -> bool {
    let counts = |it: &&Given| it.weakens() || it.asks();
    let mut had = before.iter().filter(counts);
    let is_less = now.iter().filter(counts).all(|it| had.any(|had| had == it));
    !is_less && now.iter().any(Given::weakens) || before.iter().any(|it| it.asks() && !it.weakens() && !now.contains(it))
}

#[test]
fn each_table_is_one_of_flags() {
    for flags in [&PI, &CLAUDE, &CODEX, &ANTIGRAVITY, &COPILOT] {
        let names: BTreeSet<_> = flags.these.iter().map(|it| it.name).collect();
        let letters: BTreeSet<_> = flags.these.iter().filter_map(|it| it.short).collect();
        assert_eq!((names.len(), letters.len()), (flags.these.len(), flags.these.iter().filter(|it| it.short.is_some()).count()));
        assert!(flags.these.iter().all(|it| it.name.starts_with("--") && shown(it.name) != "that flag"));
        assert!(flags.never_asks.is_none_or(|never| flags.these.iter().any(|it| it.name == never && it.means == Means::Asks(&[]))));
        assert!([Means::Model, Means::Thinking].iter().all(|means| flags.these.iter().any(|it| it.means == *means || matches!(it.means, Means::Setting(_)))));
    }
}
