//! One command, from what was typed to how it ended. The catalogue says which commands there are and reads their arguments,
//! `deckhand-client` asks the core, and `show` says what came of it.
//!
//! | It ends with | Exit code |
//! |---|---|
//! | an answer, all of it printed | 0 |
//! | a refusal, no answer, the user still asked, or an answer that couldn't be printed | 1 |
//! | words that are no command, or arguments that it doesn't take: nothing was sent | 2 |

use std::{
    io::ErrorKind,
    time::{Duration, Instant},
};

use deckhand_client::{Answer, Client, Done, Fate, Place, Unanswered, Why};
use deckhand_protocol::{
    catalogue::{
        self, ANSWER_BYTES, Does, GROUPS,
        given::{self, Named},
        names::{self, Reader},
    },
    command::{Command, CommandName},
    error::{ErrorCode, Refusal},
    json::Typed,
    number::Count,
    text::Line,
};
use serde::Deserialize;

use crate::{
    edge::{self, Here},
    help,
    show::{
        self, Form, Look, Next,
        failed::{self, Failed},
    },
};

pub const DONE: u8 = 0;
pub const FAILED: u8 = 1;
pub const USAGE: u8 = 2;

/// For the link and the hello. A core that is there answers in a few milliseconds.
const HELLO: Duration = Duration::from_secs(5);
/// So long a command is waited for that doesn't say it itself.
const USUAL: Duration = Duration::from_secs(30);
/// The same for one that acts in a page or an app: the window has half a minute for it.
const IN_TAB: Duration = Duration::from_secs(40);
/// The user is asked before a page gets a file, for two minutes.
const UPLOAD: Duration = Duration::from_secs(130);
/// What is asked of the user waits for them, however long they are away.
const FOR_USER: Duration = Duration::from_secs(7 * 24 * 60 * 60);
/// What a command that was given a time needs besides, for the way there and back.
const ON_THE_WAY: Duration = Duration::from_secs(5);

/// What this program itself takes with every command.
#[derive(Debug, Default, PartialEq)]
struct Own {
    json: bool,
    /// Where an answer goes on that was longer than a page (`show::pages`).
    rest: Option<String>,
    help: bool,
}

pub fn run(typed: &[String]) -> u8 {
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed);
    // (what stands behind it may belong to the program that it starts)
    if let Some((Named::Own(own), _)) = given::find(typed) {
        return by_itself(own);
    }
    let (words, own) = match own(typed) {
        Ok(own) => own,
        Err(refusal) => return refused(&refusal, "", Form::Text),
    };
    let form = if own.json { Form::Json } else { Form::Text };
    match (&words[..], given::find(&words)) {
        ([], _) if own.help => explain(&[]),
        ([], _) => explain(&[]).max(USAGE),
        ([version], None) if version == "--version" => print(&format!("deckhand {}\n", env!("CARGO_PKG_VERSION"))),
        (words, found) if own.help => explain(&words[..words.len() - found.map_or(0, |(_, rest)| rest.len())]),
        (_, None) => no_command(&words, form),
        (_, Some((Named::Command(CommandName::Help), about))) if !own.json => explain(about),
        (_, Some((Named::Command(command), rest))) => one(command, &words[..words.len() - rest.len()], rest, &own),
        (_, Some((Named::Own(own), _))) => by_itself(own),
    }
}

/// What this program does without a command of the core's.
fn by_itself(own: catalogue::Own) -> u8 {
    edge::complain(&format!("deckhand: `deckhand {}` isn't written yet.\n", own.word()));
    FAILED
}

/// Takes out what this program takes itself, up to a `--`.
fn own(typed: &[String]) -> Result<(Vec<String>, Own), Refusal> {
    let (mut words, mut own) = (vec![], Own::default());
    let mut typed = typed.iter();
    while let Some(word) = typed.next() {
        match word.as_str() {
            "--json" => own.json = true,
            "--help" => own.help = true,
            "--rest" => own.rest = Some(typed.next().cloned().ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "A value is missing after --rest: what the last answer ended with."))?),
            _ if word.starts_with("--rest=") => own.rest = Some(word["--rest=".len()..].into()),
            "--" => {
                words.push(word.clone());
                words.extend(typed.by_ref().cloned());
            }
            _ => words.push(word.clone()),
        }
    }
    if words.last().is_some_and(|last| last == "-h") && (words.len() == 1 || given::find(&words).is_none_or(|(_, rest)| rest.len() == 1)) {
        words.pop();
        own.help = true;
    }
    Ok((words, own))
}

fn no_command(words: &[String], form: Form) -> u8 {
    let group = GROUPS.iter().flat_map(|(_, groups)| *groups).find(|group| words.first().is_some_and(|word| word == group.name));
    match (group, words.len()) {
        (Some(group), 1) => refused(&Refusal::new(ErrorCode::UnknownCommand, format!("`deckhand {}` is a group of commands. Say which one of them.", group.name)), group.name, form),
        (group, _) => refused(&given::no_command(words), group.map_or("", |group| group.name), form),
    }
}

/// How the command is typed, with these words behind its own.
fn typed(command: CommandName, rest: &str) -> String {
    format!("`{}`", names::line(Named::Command(command), rest))
}

/// Nothing was sent. `about`: what the help has more on.
fn refused(refusal: &Refusal, about: &str, form: Form) -> u8 {
    let says = |command| Some(typed(command, if command == CommandName::Help { about } else { "" }));
    fail(&Failed::refused(refusal, &says), form);
    USAGE
}
/// A program reads its answers in one place, whatever they are. A person's answers and errors go different ways.
fn fail(failed: &Failed, form: Form) {
    let said = failed.show(form, edge::now());
    if form == Form::Text || edge::print(&said).is_err() {
        edge::complain(&said);
    }
}

fn print(text: &str) -> u8 {
    match edge::print(text) {
        Ok(()) => DONE,
        // (whoever closed it has read what they wanted)
        Err(why) if why.kind() == ErrorKind::BrokenPipe => FAILED,
        Err(why) => {
            edge::complain(&format!("deckhand: the answer couldn't be printed: {why}. What was asked for is done all the same.\n"));
            FAILED
        }
    }
}

fn explain(about: &[String]) -> u8 {
    let core = connect(Instant::now() + HELLO);
    let may = core.as_ref().map(|core| |command| core.welcome().has(command));
    let help = help::help(about, may.as_ref().map(|may| may as &dyn Fn(CommandName) -> bool).map_err(|why| why.to_string()));
    help.map_or_else(|refusal| refused(&refusal, "", Form::Text), |text| print(&text))
}

fn connect(until: Instant) -> Result<Client, Why> {
    Client::connect(Place::of_this_program(Line::new(env!("CARGO_PKG_VERSION")).ok())?, until)
}

/// `words`: the command's own, and `rest`: what stands behind them.
fn one(name: CommandName, words: &[String], rest: &[String], own: &Own) -> u8 {
    let entry = name.entry().expect("only such a command is found");
    let form = if own.json { Form::Json } else { Form::Text };
    let about = name.words();
    let reads = entry.does == Does::Reads;
    if own.rest.is_some() && !reads {
        let why = format!("`--rest` is for the next page of an answer, and `deckhand {about}` would do it all again.");
        return refused(&Refusal::new(ErrorCode::BadArguments, why), &about, form);
    }
    let command = match given::words(entry.args, rest, &Here).and_then(|given| given::command(name, given, &Here)) {
        Ok(command) => command,
        Err(refusal) => return refused(&refusal, &about, form),
    };
    let patience = patience(&command, entry.does);
    match ask(command, reads, patience) {
        Ok(reply) => {
            let line = Again { words, rest, own };
            let after = entry.args.iter().any(|arg| arg.name == "after").then(|| after(&reply)).flatten();
            let next = |rest: Option<&str>| match (rest, &after) {
                (Some(_), _) if !reads => Next::Lost,
                (Some(cursor), _) => Next::By(line.with("--rest", cursor)),
                (None, Some(after)) => Next::By(line.with("--after", after)),
                (None, None) => Next::Nothing,
            };
            let look = Look { form, budget: entry.budget as usize, now: edge::now(), from: own.rest.as_deref(), by_user: show::fields::by_user(name), next: &next };
            show::page(reply.text(), &look).map_or(FAILED, |page| print(&page.text))
        }
        Err(failed) => {
            fail(&failed, form);
            FAILED
        }
    }
}

/// The reply, as the core sent it. The user is waited for as long as the command itself would be.
fn ask(command: Command, reads: bool, patience: Duration) -> Result<Typed, Failed> {
    let begun = Instant::now();
    let not_run = |why| Unanswered { fate: Fate::NotRun, why };
    let mut core = connect(begun + HELLO.min(patience)).map_err(|why| Failed::unanswered(&not_run(why), reads, &failed::says(Reader::Line, &|_| true)))?;
    let commands = core.welcome().clone();
    let may = |command| commands.has(command);
    let others = failed::says(Reader::Line, &may);
    let about = command.name().words();
    let says = |command| if command == CommandName::Help { Some(typed(command, &about)) } else { others(command) };
    let until = begun + patience;
    let secret = if let Command::BrowserType(it) = &command { it.text.to_string() } else { String::new() };
    let mut answer = core.call_any(command, until);
    if let Ok(Answer::Asks(question)) = answer {
        edge::complain(&failed::asked(&question));
        answer = core.wait_on(question, until);
    }
    match answer {
        Ok(Answer::Done(done)) => Done::whole(done).ok_or_else(|| Failed::unanswered(&Unanswered { fate: Fate::Done, why: Why::Lost }, reads, &says)),
        Ok(Answer::Refused(refusal)) => Err(Failed::refused(&refusal, &says).without(&secret)),
        Ok(Answer::Asks(question)) => {
            Err(Failed::still_asked(&question, &typed(CommandName::RequestOutcome, &question.request.to_string()), &typed(CommandName::ConfirmCancel, &question.ask.to_string())))
        }
        Err(end) => Err(Failed::unanswered(&end, reads, &says)),
    }
}

fn patience(command: &Command, does: Does) -> Duration {
    // (0 is none given)
    let given = |ms: Option<u64>| ms.filter(|ms| *ms > 0).map(|ms| Duration::from_millis(ms).min(FOR_USER) + ON_THE_WAY);
    match command {
        Command::BrowserWait(it) => given(it.timeout_ms.map(Into::into)).unwrap_or(USUAL),
        Command::AppCall(it) => given(it.timeout_ms.map(Into::into)).unwrap_or(USUAL),
        Command::Wait(it) => given(it.timeout_ms.map(Count::get)).unwrap_or(FOR_USER),
        Command::AskUser(it) => given(it.timeout_ms.map(Count::get)).unwrap_or(FOR_USER),
        Command::BrowserUpload(_) => UPLOAD,
        _ if does == Does::ActsInTab => IN_TAB,
        _ => USUAL,
    }
}

/// What a reply says of where its list goes on, if there is more of it.
fn after(reply: &Typed) -> Option<String> {
    #[derive(Deserialize)]
    struct After {
        after: Option<String>,
    }
    reply.read::<After>().ok()?.after
}

/// The same command, asked for what comes next.
struct Again<'a> {
    words: &'a [String],
    rest: &'a [String],
    own: &'a Own,
}
impl Again<'_> {
    /// As it can be typed. `flag` takes the place of the one that is there.
    fn with(&self, flag: &str, value: &str) -> String {
        const LONGEST: usize = ANSWER_BYTES as usize / 8;
        let mut rest = vec![];
        let mut typed = self.rest.iter();
        while let Some(word) = typed.next() {
            match word.strip_prefix(flag) {
                Some("") => drop(typed.next()),
                Some(value) if value.starts_with('=') => {}
                _ if word == "--" => {
                    rest.push(word);
                    rest.extend(typed.by_ref());
                }
                _ => rest.push(word),
            }
        }
        let own = [flag, value].into_iter().chain(self.own.json.then_some("--json"));
        let line = ["deckhand"].into_iter().chain(self.words.iter().map(String::as_str)).chain(own).chain(rest.iter().map(|word| word.as_str())).map(for_shell).collect::<Vec<_>>().join(" ");
        // (what was read from the input isn't there a second time)
        if line.len() > LONGEST || line.contains(char::is_control) || rest.iter().any(|word| *word == "-") { format!("the same command with {flag} {}", for_shell(value)) } else { line }
    }
}
/// The word as a shell takes it for one.
fn for_shell(word: &str) -> String {
    let plain = |b: u8| b.is_ascii_alphanumeric() || b"_-./:=@%+,#".contains(&b);
    if !word.is_empty() && !word.starts_with(['#', '=']) && word.bytes().all(plain) { word.into() } else { format!("'{}'", word.replace('\'', r"'\''")) }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// As v1 did: longer than the core itself takes for it, so that its own answer comes first.
    #[test]
    fn each_command_is_waited_for_as_long_as_it_may_take() {
        const WEEK: u64 = 7 * 24 * 60 * 60;
        for (line, seconds) in [
            ("state", 30),
            ("browser tabs", 30),
            ("browser click tab_7 a", 40),
            ("app input tab_9 [{}]", 40),
            ("browser upload tab_7 a /b", 130),
            ("browser wait tab_7 --loaded", 30),
            ("browser wait tab_7 --loaded --timeout-ms 120000", 125),
            ("app call tab_9 a", 30),
            ("app call tab_9 a --timeout-ms 60000", 65),
            ("app call tab_9 a --timeout-ms 0", 30),
            ("ask-user 'Which one?'", WEEK),
            ("ask-user 'Which one?' --timeout-ms 1000", 6),
            ("wait", WEEK),
            ("wait --timeout-ms 600000", 605),
        ] {
            let typed = given::split(line).unwrap();
            let Some((Named::Command(name), rest)) = given::find(&typed) else { panic!("{line}") };
            let entry = name.entry().unwrap();
            let command = given::command(name, given::words(entry.args, rest, &Here).unwrap(), &Here).unwrap();
            assert_eq!(patience(&command, entry.does), Duration::from_secs(seconds), "{line}");
        }
    }

    #[test]
    fn default_page_and_app_waits_include_five_seconds_for_transport() {
        for line in ["browser wait tab_7 --loaded", "app call tab_9 game.pause"] {
            let words = given::split(line).unwrap();
            let Some((Named::Command(name), rest)) = given::find(&words) else {
                panic!("{line}");
            };
            let entry = name.entry().unwrap();
            let args = given::words(entry.args, rest, &Here).unwrap();
            let command = given::command(name, args, &Here).unwrap();
            assert_eq!(patience(&command, entry.does), Duration::from_secs(15), "{line}");
        }
    }
}
