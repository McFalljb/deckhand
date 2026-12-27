//! A command on its link, until there is a reply or something to say instead of one, and what is shown of the reply. For the
//! command line and for the MCP server alike.

use std::time::{Duration, Instant};

use deckhand_client::{Answer, CANCEL_WAIT, Client, Done, Fate, Place, Question, Unanswered, Why};
use deckhand_protocol::{
    catalogue::{
        self, Does,
        given::{Again, Named, Next, Understood},
        names::{Names, Reader},
        replies,
    },
    command::{Command, CommandArgs, CommandName, desk::RequestCancel},
    error::Refusal,
    json::Typed,
    text::Line,
};

use crate::{
    edge,
    show::{self, Form, Look, Page, data::Hidden, failed::Failed},
};

/// For the link and the hello. A core that is there answers in a few milliseconds.
pub const HELLO: Duration = Duration::from_secs(5);
/// For the core to hear that a question isn't wanted any more.
const GOES: Duration = Duration::from_millis(500);

pub fn connect(until: Instant) -> Result<Client, Why> {
    Client::connect(Place::of_this_program(Line::new(env!("CARGO_PKG_VERSION")).ok())?, until)
}
/// The reply, if there is one, and all is over by then: also that a core which doesn't answer is told that nobody waits any more.
pub fn reply_by<C: CommandArgs>(core: &mut Client, command: C, until: Instant) -> Option<C::Reply> {
    const REST: Duration = Duration::from_millis(50);
    let cancel = edge::patience(CANCEL_WAIT);
    core.cancels_within(cancel);
    if let Ok(Answer::Done(done)) = core.call(command, until - cancel - edge::patience(REST)) { Some(done.reply) } else { None }
}
/// `command`: what it types into a page is hidden, too.
pub fn hidden(command: Option<&Command>) -> Hidden {
    Hidden { token: edge::token(), typed: if let Some(Command::BrowserType(it)) = command { Some(it.text.to_string()) } else { None } }
}
/// Whether it changes nothing, and can be asked again.
pub fn reads(name: CommandName) -> bool {
    name.entry().is_some_and(|entry| entry.does == Does::Reads)
}
/// How long it is waited for, unless the line says so itself.
pub fn patience(command: &Command, line: &Understood) -> Duration {
    line.wait_ms.map_or_else(|| catalogue::patience(command), Duration::from_millis)
}

/// Whoever waits for an answer.
pub struct Asker<'a> {
    pub reader: Reader<'a>,
    /// Which commands they may use, and so can be told of.
    pub may: &'a dyn Fn(CommandName) -> bool,
    pub hidden: &'a Hidden,
    /// Hears that the user is asked first. That can take long.
    pub hears: &'a dyn Fn(&Question<Typed>),
    /// Whether they wait no longer. Then a question to the user goes away as well.
    pub is_gone: &'a dyn Fn() -> bool,
}

impl Asker<'_> {
    /// How they do that. `None`: they can't.
    fn says(&self, command: CommandName, rest: &str) -> Option<String> {
        if (self.may)(command) { self.reader.says(Names::Line(Named::Command(command), rest), &[]) } else { None }
    }
    /// `about`: what the help has more on.
    pub fn refused(&self, refusal: &Refusal, about: &str) -> Failed {
        Failed::refused(refusal, &|command| self.says(command, if command == CommandName::Help { about } else { "" }), self.hidden)
    }
    /// `reads`: it changes nothing, so whether it was done doesn't matter.
    pub fn unanswered(&self, end: &Unanswered, reads: bool, about: &str) -> Failed {
        Failed::unanswered(end, reads, &|command| self.says(command, if command == CommandName::Help { about } else { "" }), self.hidden)
    }

    /// The reply, as the core sent it. The user is waited for as long as the command itself would be.
    pub fn ask(&self, core: &mut Client, command: Command, until: Instant) -> Result<Typed, Failed> {
        let (reads, about) = (reads(command.name()), command.name().words());
        let mut answer = core.call_any(command, until);
        if let Ok(Answer::Asks(question)) = answer {
            (self.hears)(&question);
            answer = core.wait_on(question, until);
        }
        match answer {
            Ok(Answer::Done(done)) => Done::whole(done).ok_or_else(|| self.unanswered(&Unanswered { fate: Fate::Done, why: Why::Lost }, reads, &about)),
            Ok(Answer::Refused(refusal)) => Err(self.refused(&refusal, &about)),
            Ok(Answer::Asks(question)) => {
                if (self.is_gone)() {
                    // (nobody hears what comes of it)
                    let _ = core.call(RequestCancel { request: question.request }, Instant::now() + GOES);
                }
                let [outcome, cancel] =
                    [(CommandName::RequestOutcome, question.request.to_string()), (CommandName::ConfirmCancel, question.ask.to_string())].map(|(command, id)| self.says(command, &id));
                Err(Failed::still_asked(&question, outcome.as_deref(), cancel.as_deref(), self.hidden))
            }
            Err(end) => Err(self.unanswered(&end, reads, &about)),
        }
    }

    /// A page of the reply to what this line says. `note`: what else there is to say with it.
    pub fn page(&self, name: CommandName, line: &Understood, reply: &Typed, note: Option<String>) -> Page {
        let entry = name.entry().expect("agents get this command");
        let budget = entry.budget as usize;
        let after = entry.after(reply);
        let more = |rest: Option<&str>| {
            let next = rest.map(|cursor| Next::Rest(cursor.into())).or_else(|| after.clone().map(Next::After))?;
            Some(match (line.again(name, &next, budget / 4), self.reader) {
                (Again::Line(line), Reader::Agent(agent)) => agent.runs(name, &line).unwrap_or_else(|| "you have nothing that could ask for it.".into()),
                (said, _) => said.to_string(),
            })
        };
        let look = Look {
            form: if line.json { Form::Json } else { Form::Text },
            // (of what is confirmed the core gives as much as fits)
            budget: if reads(name) && entry.confirms.is_none() { budget } else { usize::MAX },
            confirms: entry.confirms,
            now: edge::now(),
            from: line.rest.as_deref(),
            hidden: self.hidden,
            more: &more,
            then: entry.said_with(reply).map(|text| self.reader.sentences(text, entry.args)).into_iter().chain(note).reduce(|then, note| format!("{then} {note}")),
        };
        show::page(reply.text(), replies::of(name), &look)
    }
}
