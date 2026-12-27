//! What the window asked, one record for each from when it is sent until its end is told. A lost link ends none: on the next one
//! the core tells again what it had answered, and is asked about the rest (`request.outcome`). Only what it says never ran is
//! sent again, under the same id.

use std::{collections::BTreeMap, mem};

use deckhand_protocol::{
    command::{
        Command, CommandName,
        desk::{RequestOutcome, RequestOutcomeReply},
    },
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame},
    hello::{ClientRun, Welcome},
    id::{AskId, ClientId, RequestId, Seq, StoreEpoch},
    json::{BadJson, Typed},
    limits::{CLIENT_BYTES_MAX, DOC_BYTES_MAX, IMAGE_BYTES_MAX},
    message::{ClientMessage, Final, Finished, NeedsConfirmation, Received, Request, ResultMessage, Said, WithRefusal, WithReply, write},
    number::Count,
    stream::{Incoming, Streamed},
    version::OrNew,
    view::ViewRev,
};
use serde::Deserialize;

use crate::{
    io::{Link, Piece},
    session::News,
};

/// The core lets no more of one client wait. What ends one of them, or lets it go on, doesn't count there: here it has a bound of
/// its own, as large.
const ASKED_MAX: usize = 64;
/// They are kept until they end, for they may have to be sent again.
const ASKED_BYTES_MAX: usize = 32 << 20;

/// How a command ended.
#[derive(Debug, Clone, PartialEq)]
pub enum End {
    /// `texts`: what the reply only names, by its field there: a document's text, an image. `None`: it was lost on the way, and
    /// never comes again. Ask anew for it.
    Done {
        reply: Typed,
        texts: Vec<(&'static str, Option<Vec<u8>>)>,
    },
    /// It is done, by this or before it, and its answer isn't there any more.
    AlreadyDone,
    Refused(Refusal),
    /// It did nothing, and never will.
    NotRun(WhyNot),
    /// It may have been done, all or in part. Show that, and never send it again without the user.
    Unknown(Option<Refusal>),
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WhyNot {
    /// The link isn't live.
    Offline,
    /// It is larger than the core takes.
    TooLarge,
    /// Too many wait already.
    TooMany,
    /// It was a yes or a no to a question, and its link was lost before the core had it.
    LinkLost,
}

/// What the core knows of a request, as far as this side can tell.
#[derive(Debug, Clone, Copy, PartialEq)]
enum With {
    /// It was sent on this link.
    Sent,
    /// The core said that it has it.
    Core,
    /// Its link was lost.
    Nobody,
    /// The same, and the core is being asked by this request.
    AskedBy(RequestId),
    /// It never ran, and was sent once more.
    SentAgain,
}
struct Asked {
    command: CommandName,
    message: Vec<u8>,
    with: With,
    /// What was sent of it on this link has no answer yet, not even a first one. It was the so-many-th there.
    awaits: Option<u64>,
    /// The user is asked first, and the owner wasn't told that yet. It is, once the views have this.
    asks: Option<(AskId, Option<ViewRev>)>,
    answer: Option<Answer>,
}
struct Answer {
    end: End,
    /// `None`: it came over an earlier link. The first views of the next one show it, whatever their number.
    needs: Option<ViewRev>,
    /// Those of its texts that are on their way.
    comes: BTreeMap<Channel, (&'static str, Option<Incoming>)>,
}

pub struct Requests {
    run: ClientId,
    epoch: StoreEpoch,
    last: u64,
    table: BTreeMap<RequestId, Asked>,
    /// How many requests and pings this link was sent.
    sent: u64,
    /// Up to this serial every answer is here, and up to that one the core was told so.
    has: Count,
    told: Count,
    /// Up to this serial the answers come again on this link, and their texts don't.
    again: Count,
}

/// What came can't be so.
pub type Nonsense = &'static str;

impl Requests {
    pub fn new() -> Self {
        let mut run = [0; 8];
        deckhand_os::machine::random(&mut run);
        let none = Count::default();
        Self { run: ClientId(u64::from_ne_bytes(run)), epoch: StoreEpoch(0), last: 0, table: BTreeMap::new(), sent: 0, has: none, told: none, again: none }
    }
    fn check(&self) {
        assert!(self.told <= self.has && self.table.len() <= 2 * ASKED_MAX, "the core is told only of answers that are here, and only so many wait");
    }

    // ---- what is read from the table

    /// Something was sent to which the core has said nothing yet.
    pub fn is_waiting(&self) -> bool {
        self.table.values().any(|it| it.awaits.is_some())
    }
    /// It isn't known yet of each what became of it on earlier links.
    pub fn is_in_doubt(&self) -> bool {
        self.table.values().any(|it| matches!(it.with, With::Nobody | With::AskedBy(_)))
    }
    /// An answer is here, and its owner wasn't told yet.
    pub fn holds_one(&self) -> bool {
        self.table.values().any(|it| it.answer.is_some())
    }
    /// The number of a ping, in one row with the requests of this link.
    pub fn mark(&mut self) -> u64 {
        self.sent += 1;
        self.sent
    }
    /// The core answers in order, so a pong comes after the first answer to all that was sent before its ping. `false`: one is
    /// missing, and would never come.
    pub fn proves(&self, mark: u64) -> bool {
        self.table.values().all(|it| it.awaits.is_none_or(|sent| sent > mark))
    }

    // ---- sending

    pub fn next(&mut self) -> RequestId {
        self.last += 1;
        RequestId { epoch: self.epoch, client: self.run.0, seq: Seq::new(self.last) }
    }
    pub fn ask(&mut self, link: &Link, id: RequestId, command: Command) -> Result<(), WhyNot> {
        let name = command.name();
        let message = write(&ClientMessage::Command(Request { id, command }));
        if message.len() > CLIENT_BYTES_MAX as usize {
            return Err(WhyNot::TooLarge);
        }
        let same = self.table.values().filter(|it| is_about_another(it.command) == is_about_another(name));
        let (all, waits) = same.fold((0, 0), |(all, waits), it| (all + 1, waits + it.message.len()));
        if all >= ASKED_MAX || waits + message.len() > ASKED_BYTES_MAX {
            return Err(WhyNot::TooMany);
        }
        link.send(&Frame::Message(&message));
        let awaits = Some(self.mark());
        self.table.insert(id, Asked { command: name, message, with: With::Sent, awaits, asks: None, answer: None });
        self.check();
        Ok(())
    }

    // ---- links

    /// Not always the last answer that is here: `acknowledges`.
    pub fn in_hello(&self) -> ClientRun {
        ClientRun { id: self.run, received: self.told }
    }
    pub fn lost(&mut self) {
        self.sent = 0;
        for it in self.table.values_mut() {
            it.awaits = None;
            it.asks.iter_mut().for_each(|(_, needs)| *needs = None);
            match &mut it.answer {
                None => it.with = With::Nobody,
                Some(answer) => {
                    answer.needs = None;
                    answer.loses_texts();
                }
            }
        }
    }
    /// What the core had answered comes again right after this.
    pub fn welcome(&mut self, link: &Link, welcome: &Welcome) {
        self.epoch = welcome.store_epoch;
        // The core says from where it counts, and nobody else. Less than it was told: it counts anew. More: those between are gone,
        // and it is asked about their requests. (What is here already and comes again changes nothing.)
        (self.has, self.again) = welcome.again.map_or_else(Default::default, |again| (again.after, again.up_to));
        self.told = self.has;
        for id in self.table.iter().filter(|(_, it)| it.with == With::Nobody && it.answer.is_none()).map(|(id, _)| *id).collect::<Vec<_>>() {
            let (question, awaits) = (self.next(), self.mark());
            link.send(&Frame::Message(&write(&ClientMessage::Command(Request { id: question, command: RequestOutcome { request: id }.into() }))));
            let it = self.table.get_mut(&id).expect("just seen");
            (it.with, it.awaits) = (With::AskedBy(question), Some(awaits));
        }
        self.check();
    }
    /// Nobody will ask the core any more. An answer that is here is still the truth, though its view may never come. Of the others
    /// nobody knows.
    pub fn gives_up(&mut self) -> impl Iterator<Item = News> + use<> {
        mem::take(&mut self.table).into_iter().map(|(id, it)| News::Ended { id, end: it.answer.map_or(End::Unknown(None), Answer::ends) })
    }

    // ---- answers

    pub fn result(&mut self, link: &Link, it: ResultMessage) -> Result<(), Nonsense> {
        self.counts(it.id, it.serial)?;
        match it.result {
            Said::Final(end) => self.ends(link, it.id, it.serial, it.needs, end.answer),
            said => {
                if let Some(asked) = self.table.get_mut(&it.id).filter(|it| it.answer.is_none()) {
                    (asked.with, asked.awaits) = (With::Core, None);
                    // (its token stays here: whoever may say yes has it from the view of the questions)
                    if let Said::NeedsConfirmation(NeedsConfirmation { ask, .. }) = said {
                        asked.asks = Some((ask, Some(it.needs)));
                    }
                }
            }
        }
        self.acknowledges(link);
        Ok(())
    }
    pub fn finished(&mut self, link: &Link, it: Finished) -> Result<(), Nonsense> {
        self.counts(it.id, it.serial)?;
        self.ends(link, it.id, it.serial, it.needs, it.answer);
        self.acknowledges(link);
        Ok(())
    }
    fn counts(&mut self, id: RequestId, serial: Count) -> Result<(), Nonsense> {
        if id.client != self.run.0 || id.seq.get() > self.last {
            return Err("an answer to something that this window never asked");
        }
        if serial != self.has.plus(1) {
            return Err("an answer, and the one before it is missing");
        }
        self.has = serial;
        Ok(())
    }
    fn ends(&mut self, link: &Link, id: RequestId, serial: Count, needs: ViewRev, answer: Final) {
        let Some(it) = self.table.get_mut(&id) else {
            if let Some(about) = self.table.iter().find(|(_, it)| it.with == With::AskedBy(id)).map(|(about, _)| *about) {
                self.became(link, about, needs, answer);
            }
            return;
        };
        if it.answer.is_some() {
            return; // (it came again)
        }
        let end = match answer {
            Final::Ok(WithReply { reply }) => End::Done { reply, texts: vec![] },
            Final::Refused(WithRefusal { refusal }) => refused(refusal),
        };
        it.is_over(end, needs, serial > self.again);
    }
    /// What the core says of a request whose link was lost. Whoever can't be told that knows no more than before.
    fn became(&mut self, link: &Link, id: RequestId, needs: ViewRev, said: Final) {
        let sent = self.sent + 1;
        let it = self.table.get_mut(&id).expect("whoever asks has looked");
        let outcome = if let Final::Ok(WithReply { reply }) = &said { reply.read().ok() } else { None };
        let end = match outcome {
            Some(RequestOutcomeReply::Running(_)) => {
                (it.with, it.awaits) = (With::Core, None);
                return;
            }
            Some(RequestOutcomeReply::NotRun(_)) if matches!(it.command, CommandName::ConfirmAccept | CommandName::ConfirmCancel) => End::NotRun(WhyNot::LinkLost),
            Some(RequestOutcomeReply::NotRun(_)) => {
                link.send(&Frame::Message(&it.message));
                (it.with, it.awaits, it.asks, self.sent) = (With::SentAgain, Some(sent), None, sent);
                return;
            }
            Some(RequestOutcomeReply::Refused(its)) if its.command == OrNew::Known(it.command) => refused(its.refusal),
            Some(RequestOutcomeReply::Done(_)) => match said {
                Final::Ok(WithReply { reply }) => match reply.read::<AsWritten>() {
                    Ok(AsWritten { answer }) if answer.command == OrNew::Known(it.command) => answer.reply.map_or(End::AlreadyDone, |reply| End::Done { reply, texts: vec![] }),
                    _ => End::Unknown(None),
                },
                Final::Refused(_) => unreachable!("it was read from a reply"),
            },
            _ => End::Unknown(None),
        };
        it.is_over(end, needs, false);
    }
    /// Tells the core which answers it needn't keep. With them it forgets which earlier requests it never saw, and would say
    /// `unknown` of those. So it isn't told while one may still have to be sent again.
    fn acknowledges(&mut self, link: &Link) {
        if self.told < self.has && !self.table.values().any(|it| matches!(it.with, With::Nobody | With::AskedBy(_) | With::SentAgain)) {
            self.told = self.has;
            link.send(&Frame::Message(&write(&ClientMessage::Received(Received { serial: self.told }))));
        }
        self.check();
    }

    /// What its owner can be told now. `covers`: whether the views show that.
    pub fn ready(&mut self, covers: impl Fn(Option<ViewRev>) -> bool) -> Vec<News> {
        let mut news = vec![];
        for (id, it) in &mut self.table {
            if let Some((ask, _)) = it.asks.take_if(|(_, needs)| covers(*needs) && it.answer.is_none()) {
                news.push(News::Asks { id: *id, ask });
            }
        }
        let is_ready = |answer: &Answer| answer.comes.is_empty() && covers(answer.needs);
        let over = self.table.extract_if(.., |_, it| it.answer.as_ref().is_some_and(is_ready));
        news.extend(over.map(|(id, it)| News::Ended { id, end: it.answer.expect("just seen").ends() }));
        news
    }

    // ---- texts

    /// A piece on a channel. `false`: no text comes there.
    pub fn piece(&mut self, channel: Channel, piece: &Piece) -> bool {
        let Some(answer) = self.table.values_mut().filter_map(|it| it.answer.as_mut()).find(|it| it.comes.contains_key(&channel)) else { return false };
        let (field, text) = answer.comes.get_mut(&channel).expect("just seen");
        match piece {
            Piece::Data { offset, bytes } => {
                // (one that isn't whole is lost, and the rest of it passes by)
                if text.as_mut().is_some_and(|text| text.piece(*offset, bytes).is_err()) {
                    *text = None;
                }
            }
            _ => {
                let (field, text) = (*field, text.take().and_then(|text| text.done().ok()));
                answer.comes.remove(&channel);
                answer.has_text(field, text);
            }
        }
        true
    }
}

impl Asked {
    /// `is_new`: its texts come right behind it.
    fn is_over(&mut self, end: End, needs: ViewRev, is_new: bool) {
        let mut answer = Answer { end, needs: Some(needs), comes: BTreeMap::new() };
        if let End::Done { reply, .. } = &answer.end {
            match texts_of(self.command, reply) {
                Ok(texts) => answer.comes = texts.into_iter().map(|(field, most, text)| (text.channel, (field, Incoming::new(text, most).ok()))).collect(),
                // (nobody can read what it says, but it was done)
                Err(_) => answer.end = End::AlreadyDone,
            }
        }
        if !is_new {
            answer.loses_texts();
        }
        (self.with, self.awaits, self.answer) = (With::Core, None, Some(answer));
    }
}
impl Answer {
    fn has_text(&mut self, field: &'static str, text: Option<Vec<u8>>) {
        if let End::Done { texts, .. } = &mut self.end {
            texts.push((field, text));
        }
    }
    fn loses_texts(&mut self) {
        for (field, _) in mem::take(&mut self.comes).into_values() {
            self.has_text(field, None);
        }
    }
    fn ends(mut self) -> End {
        self.loses_texts();
        self.end
    }
}

/// The user's yes, no or cancel to one that waits.
fn is_about_another(command: CommandName) -> bool {
    matches!(command, CommandName::ConfirmAccept | CommandName::ConfirmCancel | CommandName::RequestCancel)
}
/// Two of the core's refusals aren't any: there was nothing left to do, or nobody can tell.
fn refused(refusal: Refusal) -> End {
    match refusal.code() {
        ErrorCode::AlreadyDone => End::AlreadyDone,
        ErrorCode::Interrupted => End::Unknown(Some(refusal)),
        _ => End::Refused(refusal),
    }
}

/// Where a reply names a text, and how large that may be.
fn names_texts(command: CommandName) -> &'static [(&'static str, u64)] {
    match command {
        CommandName::DocOpen | CommandName::DocCompare => &[("text", DOC_BYTES_MAX)],
        CommandName::DocRecover => &[("text", DOC_BYTES_MAX), ("disk", DOC_BYTES_MAX)],
        CommandName::DocImage => &[("image", IMAGE_BYTES_MAX)],
        _ => &[],
    }
}
fn texts_of(command: CommandName, reply: &Typed) -> Result<Vec<(&'static str, u64, Streamed)>, BadJson> {
    let names = names_texts(command);
    if names.is_empty() {
        return Ok(vec![]);
    }
    let fields: BTreeMap<String, Typed> = reply.read()?;
    names.iter().filter_map(|(field, most)| Some(fields.get(*field)?.read().map(|text| (*field, *most, text)))).collect()
}
/// `desk::AnsweredRequest`, with the reply as it was written.
#[derive(Deserialize)]
struct AsWritten {
    answer: Its,
}
#[derive(Deserialize)]
struct Its {
    command: OrNew<CommandName>,
    reply: Option<Typed>,
}

#[cfg(test)]
mod tests {
    use deckhand_protocol::command::{CommandArgs, EachCommand, each_command};

    use super::*;

    /// No script of the window's is told what answers a question. Whoever hands replies on takes it out of these (`End::json` in
    /// window/crates/deckhand-shell/src/trust.rs), or lets no script send them.
    #[test]
    fn only_these_replies_have_what_answers_a_question() {
        struct Find(Vec<CommandName>);
        impl EachCommand for Find {
            fn visit<C: CommandArgs>(&mut self) {
                let schema = serde_json::to_value(schemars::schema_for!(C::Reply)).unwrap();
                if schema.to_string().contains("AcceptToken") {
                    self.0.push(C::NAME);
                }
            }
        }
        let mut found = Find(vec![]);
        each_command(&mut found);
        assert_eq!(found.0, [CommandName::RequestOutcome, CommandName::StateGet]);
    }

    /// A new command whose reply names something beside it has to stand here. Else its text would pass by.
    #[test]
    fn every_reply_that_names_a_text_is_known() {
        struct Find(Vec<(CommandName, usize)>);
        impl EachCommand for Find {
            fn visit<C: CommandArgs>(&mut self) {
                let schema = serde_json::to_value(schemars::schema_for!(C::Reply)).unwrap();
                let texts = schema["properties"].as_object().map_or(0, |all| all.values().filter(|it| it.to_string().contains("/Streamed\"")).count());
                // (`request.outcome` names the replies of all others)
                if C::NAME != CommandName::RequestOutcome {
                    assert_eq!(schema.to_string().contains("Streamed"), texts > 0, "{} names one deeper inside", C::NAME);
                    self.0.push((C::NAME, texts));
                }
            }
        }
        let mut found = Find(vec![]);
        each_command(&mut found);
        assert!(found.0.iter().any(|it| it.1 > 1));
        for (command, texts) in found.0 {
            assert_eq!(names_texts(command).len(), texts, "{command}");
        }
    }
}
