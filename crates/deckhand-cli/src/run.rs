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
        given::{self, Named, Next},
        names::{self, Reader},
        patience, replies,
    },
    command::{Command, CommandName},
    error::{ErrorCode, Refusal},
    json::Typed,
    text::Line,
};

use crate::{
    edge::{self, Here},
    help,
    show::{
        self, Form, Look,
        data::Hidden,
        failed::{self, Failed},
    },
};

pub const DONE: u8 = 0;
pub const FAILED: u8 = 1;
pub const USAGE: u8 = 2;

/// For the link and the hello. A core that is there answers in a few milliseconds.
const HELLO: Duration = Duration::from_secs(5);

pub fn run(typed: &[String]) -> u8 {
    if let Some(why) = typed.iter().find_map(|word| edge::may_say(word).err()) {
        return refused(&Refusal::new(ErrorCode::BadArguments, why), "", form(typed));
    }
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed);
    // (it is the same before the command and behind it)
    let (first, words) = typed.split_at(typed.iter().take_while(|word| word.split('=').next() == Some("--json")).count());
    match given::find(words) {
        Some((Named::Own(own), rest)) => by_itself(own, rest),
        Some((Named::Command(name), rest)) => one(name, &[first, rest].concat()),
        None => no_command(typed),
    }
}

/// What this program does without a command of the core's. `rest`: what stands behind its word.
fn by_itself(own: catalogue::Own, _rest: &[String]) -> u8 {
    edge::complain(&format!("deckhand: `deckhand {}` isn't written yet.\n", own.word()));
    FAILED
}

/// The words begin no command: whoever typed them wants to know of all there are, or of a group, or made a mistake.
fn no_command(typed: &[String]) -> u8 {
    let is_flag = |word: &&String| word.starts_with('-');
    let words: Vec<_> = typed.iter().skip_while(is_flag).take_while(|word| !is_flag(word)).cloned().collect();
    let group = GROUPS.iter().flat_map(|(_, groups)| *groups).find(|group| words.first().is_some_and(|word| word == group.name));
    match (group, &words[..]) {
        _ if typed == ["--version"] => print(&format!("deckhand {}\n", env!("CARGO_PKG_VERSION"))),
        _ if given::asks(typed, "help") || typed.iter().any(|word| word == "-h") => explain(&words),
        (_, []) if typed.is_empty() => explain(&[]).max(USAGE),
        (Some(group), [_]) => refused(&Refusal::new(ErrorCode::UnknownCommand, format!("`deckhand {}` is a group of commands. Say which one of them.", group.name)), group.name, form(typed)),
        (group, _) => refused(&given::no_command(typed, |_| true), group.map_or("", |group| group.name), form(typed)),
    }
}

/// The form that was asked for, by whoever made a mistake: everything that stands there can have been meant.
fn form(typed: &[String]) -> Form {
    if given::asks(typed, "json") { Form::Json } else { Form::Text }
}
/// `typed`: into a page.
fn hidden(typed: Option<String>) -> Hidden {
    Hidden { token: edge::token(), typed }
}

/// How the command is typed, with these words behind its own.
fn typed(command: CommandName, rest: &str) -> String {
    format!("`{}`", names::line(Named::Command(command), rest))
}

/// Nothing was sent. `about`: what the help has more on.
fn refused(refusal: &Refusal, about: &str, form: Form) -> u8 {
    let says = |command| Some(typed(command, if command == CommandName::Help { about } else { "" }));
    fail(&Failed::refused(refusal, &says, &hidden(None)), form, ANSWER_BYTES as usize);
    USAGE
}
/// A program reads its answers in one place, whatever they are. A person's answers and errors go different ways.
fn fail(failed: &Failed, form: Form, budget: usize) {
    let said = failed.show(form, edge::now(), budget);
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
    let help = help::help(about, may.as_ref().map(|may| may as &dyn Fn(CommandName) -> bool).map_err(|why| hidden(None).out_of(why.to_string())));
    help.map_or_else(|refusal| refused(&refusal, "", Form::Text), |text| print(&text))
}

fn connect(until: Instant) -> Result<Client, Why> {
    Client::connect(Place::of_this_program(Line::new(env!("CARGO_PKG_VERSION")).ok())?, until)
}

/// `rest`: what stands behind the command's words.
fn one(name: CommandName, rest: &[String]) -> u8 {
    let entry = name.entry().expect("only such a command is found");
    let about = name.words();
    let reads = entry.does == Does::Reads;
    let understood = given::line(entry.args, rest, &Here).and_then(|line| {
        if line.rest.is_some() && !reads {
            let why = format!("`--rest` is for the next page of an answer, and `deckhand {about}` would do it all again.");
            return Err(Refusal::new(ErrorCode::BadArguments, why));
        }
        // (whoever asks for help gets it, whatever else is missing)
        let command = if line.help { None } else { Some(given::command(name, line.given.clone(), &Here)?) };
        Ok((line, command))
    });
    let (line, command) = match understood {
        Ok((line, Some(Command::Help(it)))) if !line.json => return explain(&it.command.iter().map(ToString::to_string).collect::<Vec<_>>()),
        Ok((line, Some(command))) => (line, command),
        Ok((_, None)) => return explain(&[about]),
        Err(refusal) => return refused(&refusal, &about, form(rest)),
    };
    let form = if line.json { Form::Json } else { Form::Text };
    let budget = entry.budget as usize;
    let patience = line.wait_ms.map_or_else(|| patience(&command), Duration::from_millis);
    let hidden = hidden(if let Command::BrowserType(it) = &command { Some(it.text.to_string()) } else { None });
    // (it stays until everything is printed: whoever tells the core what was read needs it then)
    let mut core = None;
    match ask(&mut core, command, reads, patience, &hidden) {
        Ok(reply) => {
            let after = entry.after(&reply);
            let more = |rest: Option<&str>| {
                let next = rest.map(|cursor| Next::Rest(cursor.into())).or_else(|| after.clone().map(Next::After))?;
                Some(line.again(name, &next, budget / 4))
            };
            let look = Look {
                form,
                budget: if reads { budget } else { usize::MAX },
                now: edge::now(),
                from: line.rest.as_deref(),
                hidden: &hidden,
                more: &more,
                then: entry.said_with(&reply).map(|text| Reader::Line.sentences(text, entry.args)),
            };
            print(&show::page(reply.text(), replies::of(name), &look).text)
        }
        Err(failed) => {
            fail(&failed, form, budget);
            FAILED
        }
    }
}

/// The reply, as the core sent it. The user is waited for as long as the command itself would be. `link`: where the client
/// stays.
fn ask(link: &mut Option<Client>, command: Command, reads: bool, patience: Duration, hidden: &Hidden) -> Result<Typed, Failed> {
    let begun = Instant::now();
    let not_run = |why| Unanswered { fate: Fate::NotRun, why };
    let core = link.insert(connect(begun + HELLO.min(patience)).map_err(|why| Failed::unanswered(&not_run(why), reads, &failed::says(Reader::Line, &|_| true), hidden))?);
    let commands = core.welcome().clone();
    let may = |command| commands.has(command);
    let others = failed::says(Reader::Line, &may);
    let about = command.name().words();
    let says = |command| if command == CommandName::Help { Some(typed(command, &about)) } else { others(command) };
    let until = begun + patience;
    let mut answer = core.call_any(command, until);
    if let Ok(Answer::Asks(question)) = answer {
        edge::complain(&failed::asked(&question, hidden));
        answer = core.wait_on(question, until);
    }
    match answer {
        Ok(Answer::Done(done)) => Done::whole(done).ok_or_else(|| Failed::unanswered(&Unanswered { fate: Fate::Done, why: Why::Lost }, reads, &says, hidden)),
        Ok(Answer::Refused(refusal)) => Err(Failed::refused(&refusal, &says, hidden)),
        Ok(Answer::Asks(question)) => {
            let [outcome, cancel] = [(CommandName::RequestOutcome, question.request.to_string()), (CommandName::ConfirmCancel, question.ask.to_string())].map(|(command, id)| typed(command, &id));
            Err(Failed::still_asked(&question, &outcome, &cancel, hidden))
        }
        Err(end) => Err(Failed::unanswered(&end, reads, &says, hidden)),
    }
}
