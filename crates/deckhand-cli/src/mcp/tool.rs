//! One call of a tool, on a link of its own: from its arguments to what the harness is given. It is the same command as on a
//! command line, with the same page of its answer.

use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};

use deckhand_client::{Client, Fate, Stopper, Unanswered};
use deckhand_protocol::{
    catalogue::{
        ANSWER_BYTES,
        given::{Called, Edge, Named},
        help::{Topic, find as topic},
        names::Reader,
        tools::{self, Agent, Profile, Tool},
    },
    command::{
        Command, CommandName,
        agents::ImageData,
        pages::{AppScreenshotReply, ScreenshotReply},
    },
    error::{ErrorCode, Refusal},
    json::Typed,
    number::Count,
};

use super::{
    offers::{Looked, Offers, Unknown},
    rpc::Done,
};
use crate::{
    ask::{Asker, HELLO, connect, hidden, patience},
    edge::{self, Here},
    help, pictures,
    show::{Form, failed::Failed, text::quoted},
};

/// Of a picture's file. In base64 that is 5 MiB: some models refuse a larger one, and with it the whole conversation from then on.
const PICTURE_BYTES_MAX: usize = (5 << 20) / 4 * 3;
/// For the core to hear that news was read.
const SEEN: Duration = Duration::from_secs(2);

/// Ends a call from another thread, wherever it is.
#[derive(Default)]
pub struct Stop(Mutex<(bool, Option<Stopper>)>);
impl Stop {
    pub fn stop(&self) {
        let mut it = self.0.lock().expect("nobody fails with it");
        it.0 = true;
        it.1.iter().for_each(Stopper::stop);
    }
    fn is_said(&self) -> bool {
        self.0.lock().expect("nobody fails with it").0
    }
    /// From now on this ends that link's waits.
    fn reaches(&self, link: Stopper) {
        self.0.lock().expect("nobody fails with it").1 = Some(link);
    }
}

/// A call that is under way. The link is there until its answer was taken: who is told what was read needs it then.
#[derive(Default)]
pub struct Doing {
    core: Option<Client>,
    /// The last of the news that stands in the answer.
    news: Option<Count>,
}

impl Doing {
    /// `looked`: hears what the core says of this agent's tools: each link brings it.
    pub fn does(&mut self, tool: Tool, arguments: &Typed, profile: Profile, stop: &Stop, looked: impl FnOnce(Looked)) -> Done {
        let begun = Instant::now();
        let core = match connect(begun + HELLO) {
            Ok(core) => self.core.insert(core),
            Err(why) => {
                looked(Err(Unknown::of(&why)));
                let nothing = Offers::default();
                let reader = Reader::Agent(nothing.agent(profile));
                let failed = Asker { reader, may: &|_| false, hidden: &hidden(None), hears: &|_| {}, is_gone: &|| false }.unanswered(&Unanswered { fate: Fate::NotRun, why }, false, "");
                return error(&failed, Form::Text, ANSWER_BYTES);
            }
        };
        stop.reaches(core.stopper());
        let offers = Offers::of(profile, core.welcome());
        looked(Ok(offers.clone()));
        let agent = offers.agent(profile);
        let (name, line, command) = match called(tool, arguments, agent) {
            Ok(Called { name, line, command: Some(command) }) if name != CommandName::Help || line.json => (name, line, command),
            Ok(Called { command: Some(Command::Help(about)), .. }) => return explained(&about.command.iter().map(ToString::to_string).collect::<Vec<_>>(), tool, &offers, profile),
            Ok(Called { name, .. }) => return explained(&[name.words()], tool, &offers, profile),
            Err(refusal) => return refused(&refusal, &offers, profile),
        };
        let hidden = hidden(Some(&command));
        let asker = Asker { reader: Reader::Agent(agent), may: &|command| offers.may(command), hidden: &hidden, hears: &|_| {}, is_gone: &|| stop.is_said() };
        if stop.is_said() {
            return Done::default();
        }
        let until = begun + patience(&command, &line);
        let reply = match asker.ask(core, command, until) {
            Ok(reply) => reply,
            Err(failed) => return error(&failed, if line.json { Form::Json } else { Form::Text }, name.entry().map_or(ANSWER_BYTES, |entry| entry.budget)),
        };
        let (picture, note) = match picture(name, &reply) {
            None => (None, None),
            Some(Ok(picture)) => (Some(picture), None),
            Some(Err(why)) => (None, Some(format!("The picture itself isn't in this answer. The reason: {}", quoted(&hidden.out_of(why))))),
        };
        let page = asker.page(name, &line, &reply, note);
        self.news = page.read.and_then(Count::new);
        Done { text: page.text, picture, is_error: false }
    }

    /// The harness has all of the answer. So the news in it counts as read.
    pub fn was_read(mut self) {
        if let (Some(core), Some(news)) = (&mut self.core, self.news) {
            // (if the core doesn't hear it, the next `wait` has the same news with the same number)
            let _ = core.news_seen(news, Instant::now() + SEEN);
        }
    }
}

fn called(tool: Tool, arguments: &Typed, agent: Agent<'_>) -> Result<Called, Refusal> {
    let given: BTreeMap<_, _> = arguments.read().map_err(|_| Refusal::new(ErrorCode::BadArguments, "The `arguments` of a call are an object."))?;
    tools::call(tool, given, &InCall(agent))
}
/// Where a harness runs this program is the folder that its agent is in.
struct InCall<'a>(Agent<'a>);
impl Edge for InCall<'_> {
    fn reader(&self) -> Reader<'_> {
        Reader::Agent(self.0)
    }
    fn whole(&self, path: &str) -> Result<String, String> {
        Here.whole(path)
    }
    /// (there the harness speaks)
    fn input(&self) -> Result<String, String> {
        Err("A call has no standard input.".into())
    }
    fn picture(&self, path: &str) -> Result<ImageData, String> {
        Here.picture(path)
    }
    fn folder(&self, path: &str) -> Result<BTreeMap<String, String>, String> {
        Here.folder(path)
    }
    fn may_say(&self, json: &str) -> Result<(), String> {
        Here.may_say(json)
    }
}

/// Nothing was sent.
pub fn refused(refusal: &Refusal, offers: &Offers, profile: Profile) -> Done {
    let asker = Asker { reader: Reader::Agent(offers.agent(profile)), may: &|command| offers.may(command), hidden: &hidden(None), hears: &|_| {}, is_gone: &|| false };
    error(&asker.refused(refusal, ""), Form::Text, ANSWER_BYTES)
}
fn error(failed: &Failed, form: Form, budget: u32) -> Done {
    Done { text: failed.show(form, edge::now(), budget as usize), picture: None, is_error: true }
}
/// What it names is what this tool takes itself. If that is nothing of it, what the other one does, and always that there is one.
fn explained(about: &[String], tool: Tool, offers: &Offers, profile: Profile) -> Done {
    let these = match topic(about, |_| true) {
        Ok(Topic::One(one)) => vec![one],
        Ok(Topic::Group(_, these)) => these,
        _ => Named::all().collect(),
    };
    let takes = |tool, command| offers.may(command) && tools::takes(tool, command);
    let by = if these.iter().any(|named| matches!(named, Named::Command(command) if takes(tool, *command))) { tool } else { Tool::Run };
    let other = offers.agent(profile).shows(Tool::Run).filter(|_| tool == Tool::Read);
    match help::help(about, Ok(&|command| takes(by, command)), profile.shell) {
        Ok(text) => {
            Done { text: text + &other.map_or(String::new(), |other| format!("\nThis tool only reads. What changes something is for {other}, whose `deckhand help` lists it.\n")), ..Done::default() }
        }
        Err(refusal) => refused(&refusal, offers, profile),
    }
}

/// That this reply names, if it is of a command that takes one. Or why it can't be given.
fn picture(name: CommandName, reply: &Typed) -> Option<Result<Vec<u8>, String>> {
    let file = match name {
        CommandName::BrowserScreenshot => reply.read::<ScreenshotReply>(),
        CommandName::AppScreenshot => reply.read::<AppScreenshotReply>().map(|reply| reply.picture),
        _ => return None,
    };
    let bytes = file.map_err(|why| why.to_string()).and_then(|file| pictures::read(file.path.as_str()));
    Some(bytes.and_then(|bytes| {
        if bytes.len() <= PICTURE_BYTES_MAX {
            Ok(bytes)
        } else {
            Err(format!("it has {} bytes, and here one has at most {PICTURE_BYTES_MAX}. Take a smaller part of it, or open its file.", bytes.len()))
        }
    }))
}
