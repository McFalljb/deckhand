//! One command, from what was typed to how it ended. The catalogue says which commands there are and reads their arguments,
//! `deckhand-client` asks the core, and `show` says what came of it.
//!
//! | It ends with | Exit code |
//! |---|---|
//! | an answer, all of it printed | 0 |
//! | a refusal, no answer, the user still asked, or an answer that couldn't be printed | 1 |
//! | words that are no command, or arguments that it doesn't take: nothing was sent | 2 |

use std::{io::ErrorKind, time::Instant};

use deckhand_client::{Fate, Unanswered};
use deckhand_protocol::{
    catalogue::{
        self, ANSWER_BYTES, GROUPS,
        given::{self, Called, Named},
        names::{self, Reader},
    },
    command::{Command, CommandName},
    error::{ErrorCode, Refusal},
};

use crate::{
    ask::{Asker, HELLO, connect, hidden, patience, reads},
    diagnostics,
    edge::{self, Here},
    help, hooks, mcp,
    show::{
        Form,
        failed::{self, Failed},
    },
    statusline,
};

pub const DONE: u8 = 0;
pub const FAILED: u8 = 1;
pub const USAGE: u8 = 2;

pub fn run(typed: &[String]) -> u8 {
    // (a harness runs these two. Neither ever complains, so they come before everything that does)
    match typed.split_first() {
        Some((word, rest)) if word == hooks::WORD => return hooks::run(rest),
        Some((word, [])) if word == statusline::WORD => return statusline::run(),
        _ => {}
    }
    if let Some(why) = typed.iter().find_map(|word| edge::may_say(word).err()) {
        return refused(&Refusal::new(ErrorCode::BadArguments, why), "", form(typed));
    }
    let typed = typed.strip_prefix(&["deckhand".to_string()]).unwrap_or(typed);
    // (for a harness: it is in no help)
    if let Some((word, rest)) = typed.split_first()
        && word == mcp::WORD
    {
        return mcp::run(rest);
    }
    match given::found(typed) {
        Some((Named::Own(own), rest)) => by_itself(own, &rest),
        Some((Named::Command(name), rest)) => one(name, &rest),
        None => no_command(typed),
    }
}

/// What this program does without a command of the core's. `rest`: what stands behind its word.
fn by_itself(own: catalogue::Own, rest: &[String]) -> u8 {
    if own == catalogue::Own::Do {
        use std::os::unix::process::CommandExt;
        use std::process::Command;

        // Never look on PATH: the host inherits the caller's authority. The window's
        // copy of the CLI shares the host in its nested core bundle.
        let error = match std::env::current_exe().and_then(std::fs::canonicalize) {
            Ok(cli) => {
                let mut host = cli.with_file_name("deckhand-plugin-host");
                if cli.ends_with("Contents/MacOS/deckhand-cli") && !host.exists() {
                    host = cli.with_file_name("../Helpers/Deckhand Core.app/Contents/MacOS/deckhand-plugin-host");
                }
                Command::new(host).arg(own.word()).args(rest).exec()
            }
            Err(why) => why,
        };
        edge::complain(&format!("deckhand do: cannot start the installed plugin host: {error}\n"));
        return FAILED;
    }
    if own == catalogue::Own::Diagnostics {
        return diagnostics::run(rest);
    }
    edge::complain(&format!("deckhand: `deckhand {}` isn't written yet.\n", own.word()));
    FAILED
}

/// The words begin no command: whoever typed them wants to know of all there are, or of a group, or made a mistake.
fn no_command(typed: &[String]) -> u8 {
    let is_flag = |word: &&String| word.starts_with('-');
    let words: Vec<_> = typed.iter().skip_while(is_flag).take_while(|word| !is_flag(word)).cloned().collect();
    let group = GROUPS.iter().flat_map(|(_, groups)| *groups).find(|group| words.first().is_some_and(|word| word == group.name));
    match (group, &words[..]) {
        _ if typed == ["--version"] => print(&format!("deckhand {}\n", option_env!("DECKHAND_VERSION").unwrap_or(env!("CARGO_PKG_VERSION")))),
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
    let help = help::help(about, may.as_ref().map(|may| may as &dyn Fn(CommandName) -> bool).map_err(|why| hidden(None).out_of(why.to_string())), true);
    help.map_or_else(|refusal| refused(&refusal, "", Form::Text), |text| print(&text))
}

/// `rest`: what stands behind the command's words.
fn one(name: CommandName, rest: &[String]) -> u8 {
    let (line, command) = match given::called(name, rest, &Here) {
        Ok(Called { line, command: Some(Command::Help(it)), .. }) if !line.json => return explain(&it.command.iter().map(ToString::to_string).collect::<Vec<_>>()),
        Ok(Called { line, command: Some(command), .. }) => (line, command),
        Ok(Called { command: None, .. }) => return explain(&[name.words()]),
        Err(refusal) => return refused(&refusal, &name.words(), form(rest)),
    };
    let hidden = hidden(Some(&command));
    let hears = |question: &_| edge::complain(&failed::asked(question, &hidden));
    let asker = |may| Asker { reader: Reader::Line, may, hidden: &hidden, hears: &hears, is_gone: &|| false };
    let (begun, patience) = (Instant::now(), patience(&command, &line));
    let failed = |failed: Failed| {
        fail(&failed, if line.json { Form::Json } else { Form::Text }, name.entry().map_or(ANSWER_BYTES, |entry| entry.budget) as usize);
        FAILED
    };
    // (it stays until everything is printed: whoever tells the core what was read needs it then)
    let mut core = match connect(begun + HELLO.min(patience)) {
        Ok(core) => core,
        Err(why) => return failed(asker(&|_| true).unanswered(&Unanswered { fate: Fate::NotRun, why }, reads(name), "")),
    };
    let commands = core.welcome().clone();
    let may = |command| commands.has(command);
    let asker = asker(&may);
    match asker.ask(&mut core, command, begun + patience) {
        Ok(reply) => print(&asker.page(name, &line, &reply, None).text),
        Err(why) => failed(why),
    }
}
