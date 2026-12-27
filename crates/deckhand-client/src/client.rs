//! The link that there is now, and what becomes of a call when it is lost. What was asked, and how it ended, `run` knows.

use std::{
    marker::PhantomData,
    sync::Arc,
    time::{Duration, Instant},
};

use deckhand_protocol::{
    command::{Command, CommandArgs, desk::RequestCancel},
    error::{ErrorCode, Refusal},
    frame::Frame,
    hello::{Hello, Welcome, write_hello},
    id::RequestId,
    json::{self, Typed},
    limits::{CLIENT_BYTES_MAX, CORE_JSON},
    message::{Answer as Answered, ClientMessage, CoreMessage, EventsSubscribe, FromCore, NewsSeen, Ping, Received, read_core, write},
    number::Count,
    version::PROTOCOL,
};
use serde::de::DeserializeOwned;

use crate::{
    Answer, Fate, Heard, Place, Question, Unanswered, Who, Why,
    answer::typed,
    events::Events,
    run::Run,
    stop::{Stopper, Stops},
    wire::Wire,
};

/// For the end of what was cancelled: a call can take so much longer than it has.
pub const CANCEL_WAIT: Duration = Duration::from_secs(1);
/// A core that is started anew is there again by then, and one with too much to do has answered a hello. One that isn't was
/// switched off.
const COMES_BACK: Duration = Duration::from_secs(30);
/// So often is read what came while nobody looked: two megabytes at most. A core that never stops sending can't keep anybody
/// there.
const LOOK_MAX: u64 = 32;
/// Between two tries to reach it.
const PAUSE_MIN: Duration = Duration::from_millis(20);
const PAUSE_MAX: Duration = Duration::from_secs(1);

/// One run of a program, as a client of the core. Dropped, its link closes: for the core this program has ended, and what it
/// only waited for ends with it.
pub struct Client {
    place: Place,
    stops: Arc<Stops>,
    link: Option<Wire>,
    /// The last one.
    welcome: Welcome,
    run: Run,
    events: Events,
    /// The core lets this client in no more.
    over: Option<Refusal>,
    /// The last ping that was sent, and the last that was answered.
    pings: (u32, u32),
    /// `CANCEL_WAIT`, unless whoever has less time said so.
    cancel_wait: Duration,
}

/// What to do once the core has ended a link (`message`, promise 6).
#[derive(PartialEq)]
enum After {
    Stop,
    NewRun,
    ComeBack,
}
fn after(refused: ErrorCode) -> After {
    use ErrorCode as E;
    match refused {
        E::SwitchedOff | E::UnknownToken | E::NotAccepting | E::ClientOutdated | E::CoreOutdated | E::NotDeckhand | E::BadMessage | E::HelloFirst | E::TooLarge => After::Stop,
        E::AlreadyExists => After::NewRun,
        _ => After::ComeBack,
    }
}
impl Why {
    /// Whether a new link of the same run can go on where this one was.
    fn passes(&self) -> bool {
        match self {
            Self::Lost | Self::NotThere(_) => true,
            Self::Refused(refusal) => after(refusal.code()) == After::ComeBack,
            Self::NoToken | Self::Late | Self::Stopped | Self::Nonsense(_) | Self::Stranger(_) | Self::AnotherCore => false,
        }
    }
    /// Whether this program is let in no more, or never was: trying again helps only once somebody has changed something.
    pub fn is_final(&self) -> bool {
        match self {
            Self::NoToken | Self::Stranger(_) => true,
            Self::Refused(refusal) => after(refusal.code()) == After::Stop,
            Self::Lost | Self::NotThere(_) | Self::Late | Self::Stopped | Self::Nonsense(_) | Self::AnotherCore => false,
        }
    }
}

impl Client {
    /// Connects and says hello. If no core is there, that is said at once.
    pub fn connect(place: Place, until: Instant) -> Result<Self, Why> {
        let (run, stops) = (Run::new(), Arc::new(Stops::new().map_err(|e| Why::NotThere(e.to_string()))?));
        let (link, welcome) = enter(&place, &run, &stops, until)?;
        let events = Events::new(matches!(place.who, Who::Plugin { .. }));
        let mut client = Self { place, stops, link: Some(link), welcome, run, events, over: None, pings: (0, 0), cancel_wait: CANCEL_WAIT };
        client.run.came(&client.welcome);
        Ok(client)
    }

    /// Who the core takes this program for, which commands it can do something with (`Welcome::has`), and which core that is:
    /// as of the last link.
    pub fn welcome(&self) -> &Welcome {
        &self.welcome
    }

    /// For another thread, to end a wait of this one: when its user has cancelled, or this program is to end.
    pub fn stopper(&self) -> Stopper {
        self.stops.stopper.clone()
    }

    /// Why the core lets this program in no more, if it has said so by now. It waits for nothing. What happened before that,
    /// `next_event` still gives.
    pub fn over(&mut self) -> Option<Why> {
        // (what else came to an end, the next call hears)
        let _ = self.look();
        self.over.clone().map(Why::Refused)
    }

    /// From now on a call can take so much longer than it has, instead of [`CANCEL_WAIT`].
    pub fn cancels_within(&mut self, wait: Duration) {
        self.cancel_wait = wait;
    }

    /// Sends a command, and waits until it is over or the user is asked.
    pub fn call<C: CommandArgs>(&mut self, command: C, until: Instant) -> Result<Answer<C::Reply>, Unanswered> {
        typed(self.call_any(command.into(), until)?)
    }
    /// The same for a command that is known only when the program runs. Its reply is JSON (`Done::whole`).
    pub fn call_any(&mut self, command: Command, until: Instant) -> Result<Answer<Typed>, Unanswered> {
        let not_run = |why| Unanswered { fate: Fate::NotRun, why };
        self.ready(None, until).map_err(not_run)?;
        let request = self.run.next(command);
        let (id, name) = (request.id, request.command.name());
        let message = write(&ClientMessage::Command(request));
        if message.len() > CLIENT_BYTES_MAX as usize {
            let say = format!("A message has at most {CLIENT_BYTES_MAX} bytes, and this one {}.", message.len());
            return Ok(Answer::Refused(Refusal::new(ErrorCode::TooLarge, say)));
        }
        let tells = self.run.to_tell();
        let received = tells.map(|serial| write(&ClientMessage::Received(Received { serial })));
        let messages: Vec<&[u8]> = received.iter().chain([&message]).map(Vec::as_slice).collect();
        self.send(&messages, until).map_err(not_run)?;
        tells.into_iter().for_each(|serial| self.run.told(serial));
        self.run.sent(id, name);
        self.wait(id, None, until)
    }

    /// Goes on waiting for what the user was asked about, until it is over. If it isn't by then, the same question comes back:
    /// it stays open, or the user has agreed and it is being done.
    pub fn wait_on<R: DeserializeOwned>(&mut self, question: Question<R>, until: Instant) -> Result<Answer<R>, Unanswered> {
        let (id, question) = (question.request, question.of());
        self.run.take_up(id, question.command);
        match self.ready(Some(id), until) {
            Err(why) if why.is_time() => typed(Answer::Asks(question)),
            Err(why) => typed(self.leave(id, why)?),
            Ok(()) => typed(self.wait(id, Some(question), until)?),
        }
    }

    /// Once this returns, `next_event` gives what happens from then on. Whoever listens anew says which place it knows
    /// (`since`), to be given what came after it.
    pub fn listen(&mut self, to: EventsSubscribe, until: Instant) -> Result<(), Why> {
        self.ready(None, until)?;
        self.events.ask(to.clone(), self.pings.0 + 1);
        self.tell(&ClientMessage::EventsSubscribe(to), until)
    }
    /// The next one. `None`: the time is up, or it was stopped. Without any time it is one that is here already.
    pub fn next_event(&mut self, until: Instant) -> Result<Option<Heard>, Why> {
        if let Some(heard) = self.events.take() {
            return Ok(Some(heard));
        }
        let (mut was_lost, mut more) = (false, self.look());
        loop {
            if let Some(heard) = self.events.take() {
                return Ok(Some(heard));
            }
            more = match more {
                Ok(()) => self.hear_more(until),
                Err(why) if why.is_time() => return Ok(None),
                Err(why) if why.passes() && !was_lost => {
                    was_lost = true;
                    self.come_back(Some(&why), until)
                }
                Err(why) => return Err(why),
            }
        }
    }
    /// What happened until now is told to nobody, also what the core still has for this client. Once this returns, `next_event` gives
    /// what happens from then on.
    pub fn forget_events(&mut self, until: Instant) -> Result<(), Why> {
        let mut was_lost = false;
        loop {
            self.ready(None, until)?;
            self.events.forget();
            // (all that happened before the core reads this comes before its answer)
            let heard = self.ping(until).and_then(|()| self.is_heard(until));
            self.events.remember();
            match heard {
                Err(why) if why.passes() && !was_lost => was_lost = true,
                heard => return heard,
            }
        }
    }
    fn hear_more(&mut self, until: Instant) -> Result<(), Why> {
        if self.events.is_behind() && self.link.is_some() {
            self.listen_again(until)?;
        }
        self.step(Some(until))
    }
    /// Asks for what happened since the last event that is here, if somebody listens.
    fn listen_again(&mut self, until: Instant) -> Result<(), Why> {
        let Some(again) = self.events.again(self.pings.0 + 1) else { return Ok(()) };
        self.say(&ClientMessage::EventsSubscribe(again), until)
    }

    /// The agent was shown all news up to this one (`wait`). Once this returns, the core knows.
    pub fn news_seen(&mut self, seq: Count, until: Instant) -> Result<(), Why> {
        self.ready(None, until)?;
        self.tell(&ClientMessage::NewsSeen(NewsSeen { seq }), until)
    }
    /// Says something that has no answer. The next pong says that the core has heard it.
    fn say(&mut self, message: &ClientMessage, until: Instant) -> Result<(), Why> {
        self.pings.0 += 1;
        self.send(&[&write(message), &write(&ClientMessage::Ping(Ping { n: self.pings.0.into() }))], until)
    }
    fn ping(&mut self, until: Instant) -> Result<(), Why> {
        self.pings.0 += 1;
        self.send(&[&write(&ClientMessage::Ping(Ping { n: self.pings.0.into() }))], until)
    }
    /// The same, and waits for that. After an error it can be said again.
    fn tell(&mut self, message: &ClientMessage, until: Instant) -> Result<(), Why> {
        self.say(message, until)?;
        self.is_heard(until)
    }
    /// The core has heard all that was said.
    fn is_heard(&mut self, until: Instant) -> Result<(), Why> {
        while self.pings.1 != self.pings.0 {
            self.step(Some(until))?;
        }
        Ok(())
    }

    // ---- waiting

    /// Until this request is over, or the user is asked. `asked`: they were already, and now it is waited for.
    fn wait(&mut self, id: RequestId, asked: Option<Question<Typed>>, until: Instant) -> Result<Answer<Typed>, Unanswered> {
        let mut lost = None;
        let mut why = loop {
            if self.run.is_over(id) {
                break lost.unwrap_or(Why::Lost);
            }
            if asked.is_none()
                && let Some(question) = self.question(id)
            {
                return Ok(Answer::Asks(question));
            }
            let Err(why) = self.hear_of(id, until) else { continue };
            if self.run.is_over(id) || lost.is_some() || !why.passes() {
                break why;
            }
            // once more, on a new link
            match self.come_back(Some(&why), until) {
                Ok(()) => lost = Some(why),
                Err(last) => break last,
            }
        };
        if why.is_time() && !self.run.has_end(id) {
            match asked {
                Some(question) => return Ok(Answer::Asks(question)),
                None => why = self.cancel(id, why),
            }
        }
        self.leave(id, why)
    }
    /// The one way out of a wait. `why`: what kept its end, or its text, from coming.
    fn leave(&mut self, id: RequestId, why: Why) -> Result<Answer<Typed>, Unanswered> {
        if self.run.owes_text(id) {
            // (nobody will read the rest)
            self.ended(&Why::Lost);
        }
        self.run.end(id, why)
    }
    fn question(&self, id: RequestId) -> Option<Question<Typed>> {
        let (asked, command) = self.run.question(id)?;
        Some(Question { ask: asked.ask, summary: asked.summary.clone(), detail: asked.detail.clone(), request: id, command, of: PhantomData })
    }
    /// Hears more, and first asks the core about it if nobody knows whether it is there.
    fn hear_of(&mut self, id: RequestId, until: Instant) -> Result<(), Why> {
        if self.link.is_some()
            && let Some(asks) = self.run.doubts(id)
        {
            self.send(&[&write(&ClientMessage::Command(asks))], until)?;
        }
        self.step(Some(until))
    }
    /// Its time is over (`why`). It may be over itself before the core hears that, and then that counts. Why it has no end, if
    /// it has none.
    fn cancel(&mut self, id: RequestId, why: Why) -> Why {
        let until = Instant::now() + self.cancel_wait;
        let cancel = self.run.next(RequestCancel { request: id }.into());
        let mut heard = self.send(&[&write(&ClientMessage::Command(cancel))], until);
        while heard.is_ok() && !self.run.is_over(id) {
            heard = match self.step(Some(until)) {
                // (that was for this same wait)
                Err(Why::Stopped) => Ok(()),
                heard => heard,
            }
        }
        match heard {
            Ok(()) | Err(Why::Late | Why::Lost | Why::Stopped) => why,
            Err(ended) => ended,
        }
    }

    // ---- links

    /// There is a link, as far as anybody can see. So a command isn't lost to a core that ended an hour ago. Or the end of `id`
    /// is here, and nobody needs one: it can have come with the last words of a link.
    fn ready(&mut self, id: Option<RequestId>, until: Instant) -> Result<(), Why> {
        let ended = self.look().err();
        if id.is_some_and(|id| self.run.has_end(id)) {
            return Ok(());
        }
        if let Some(why) = ended.as_ref().filter(|why| !why.passes()) {
            return Err(why.clone());
        }
        self.stops.left(until)?;
        if self.link.is_some() { Ok(()) } else { self.come_back(ended.as_ref(), until) }
    }
    /// Takes in what came while nobody looked, and waits for nothing. An error: that was the end of the link.
    fn look(&mut self) -> Result<(), Why> {
        let reads = |it: &Self| it.link.as_ref().map(|link| link.reads);
        let enough = reads(self).unwrap_or_default() + LOOK_MAX;
        while reads(self).is_some_and(|reads| reads < enough) {
            match self.step(None) {
                Err(why) if why.is_time() => break,
                heard => heard?,
            }
        }
        Ok(())
    }
    /// A new link of the same run, as soon as there is a core. `why`: what ended the last one.
    fn come_back(&mut self, why: Option<&Why>, until: Instant) -> Result<(), Why> {
        if let Some(refusal) = &self.over {
            return Err(Why::Refused(refusal.clone()));
        }
        let until = until.min(Instant::now() + COMES_BACK);
        // (a core that ended the link by itself needs a moment)
        let mut pause = if matches!(why, Some(Why::Refused(_))) { PAUSE_MIN } else { Duration::ZERO };
        loop {
            self.stops.pause(pause, until)?;
            let why = match self.enter_again(until) {
                Ok(()) => return Ok(()),
                Err(why) => why,
            };
            pause = (pause * 2).clamp(PAUSE_MIN, PAUSE_MAX);
            if !why.passes() || Instant::now() + pause >= until {
                return Err(why);
            }
        }
    }
    fn enter_again(&mut self, until: Instant) -> Result<(), Why> {
        let (link, welcome) = enter(&self.place, &self.run, &self.stops, until).inspect_err(|why| self.ended(why))?;
        if welcome.caller != self.welcome.caller {
            return Err(Why::Stranger(Box::new(welcome.caller)));
        }
        // (a store that begins anew has another name for its machine)
        if welcome.core.machine != self.welcome.core.machine {
            return Err(Why::AnotherCore);
        }
        (self.link, self.welcome) = (Some(link), welcome);
        self.run.came(&self.welcome);
        self.listen_again(until)
    }
    /// The link is gone, and this is what follows from why.
    fn ended(&mut self, why: &Why) {
        self.link = None;
        self.run.lost();
        match why {
            Why::Refused(refusal) => match after(refusal.code()) {
                After::Stop => self.over = Some(refusal.clone()),
                After::NewRun => self.run.begins_anew(),
                After::ComeBack => {}
            },
            // The core would send the same again to the same run.
            Why::Nonsense(_) => self.run.begins_anew(),
            Why::NoToken | Why::NotThere(_) | Why::Lost | Why::Late | Why::Stopped | Why::Stranger(_) | Why::AnotherCore => {}
        }
    }

    /// After an error the core has no whole message of the last one, and the link is gone.
    fn send(&mut self, messages: &[&[u8]], until: Instant) -> Result<(), Why> {
        let sent = self.link.as_mut().ok_or(Why::Lost)?.send(messages, until);
        let Err(mut why) = sent else { return Ok(()) };
        // (whoever closed it may have said why)
        if why == Why::Lost
            && let Err(last) = self.look()
        {
            why = last;
        }
        if self.link.is_some() {
            self.ended(&why);
        }
        Err(why)
    }

    // ---- what comes

    /// The next thing that comes, or only what is here (`Wire::next`). After every error but one of time the link is gone.
    fn step(&mut self, until: Option<Instant>) -> Result<(), Why> {
        self.hears(until).inspect_err(|why| {
            if !why.is_time() {
                self.ended(why);
            }
        })
    }
    fn hears(&mut self, until: Option<Instant>) -> Result<(), Why> {
        let heard = match self.link.as_mut().ok_or(Why::Lost)?.next(until)? {
            Frame::Message(message) => match read(message)? {
                FromCore::Message(message) => return self.heard(message, until),
                FromCore::Answer(answer) => return self.answers(answer, until),
                FromCore::Skip => Ok(()),
            },
            Frame::Data { channel, offset, bytes } => self.run.piece(channel, offset, bytes),
            Frame::Close { channel } => self.run.closed(channel),
            Frame::Unknown { .. } => Ok(()),
            Frame::Snapshot { .. } | Frame::Resize { .. } | Frame::Scroll { .. } | Frame::Report { .. } | Frame::Credit { .. } | Frame::Focus { .. } => Err("a terminal that nobody asked for".into()),
        };
        heard.map_err(Why::Nonsense)
    }
    fn heard(&mut self, message: CoreMessage, until: Option<Instant>) -> Result<(), Why> {
        match message {
            CoreMessage::Result(it) => return self.run.result(it).map_err(Why::Nonsense),
            CoreMessage::Finished(it) => return self.run.finished(it).map_err(Why::Nonsense),
            CoreMessage::Refused(it) => return Err(Why::Refused(it.refusal)),
            CoreMessage::Event(it) => self.events.came(it),
            CoreMessage::Missed(it) => self.events.missed(&it),
            CoreMessage::Pong(it) => {
                self.pings.1 = u32::try_from(it.n.get()).unwrap_or_default();
                self.events.pong(self.pings.1);
            }
            CoreMessage::Welcome(_) => return Err(Why::Nonsense("a second welcome".into())),
            // Whoever could do it said so in its hello, and none of ours does.
            CoreMessage::Call(it) => {
                let refusal = Refusal::new(ErrorCode::Unsupported, "This program can't do that.");
                return self.answers(Answered { call: it.call, answer: refusal.into() }, until);
            }
            // For clients that show something.
            CoreMessage::ViewFull(_) | CoreMessage::ViewDelta(_) | CoreMessage::ViewLarge(_) | CoreMessage::PluginBundles(_) | CoreMessage::Toast(_) | CoreMessage::News(_) => {}
            CoreMessage::AppEnv(_) | CoreMessage::AppSaid(_) | CoreMessage::AppLink(_) => {}
            CoreMessage::DocPatch(_) | CoreMessage::DocAnew(_) | CoreMessage::DocSyntax(_) | CoreMessage::TerminalAttached(_) | CoreMessage::TerminalGone(_) => {}
        }
        Ok(())
    }
    fn answers(&mut self, answer: Answered, until: Option<Instant>) -> Result<(), Why> {
        // (nothing may follow half a message)
        self.link.as_mut().ok_or(Why::Lost)?.send(&[&write(&ClientMessage::Answer(answer))], until.unwrap_or_else(Instant::now)).map_err(|_| Why::Lost)
    }
}

/// Opens a link, and looks at who the core takes this program for before anything is asked.
fn enter(place: &Place, run: &Run, stops: &Arc<Stops>, until: Instant) -> Result<(Wire, Welcome), Why> {
    let mut link = Wire::connect(&place.socket, stops, until)?;
    let until = until.min(Instant::now() + COMES_BACK);
    let hello = Hello { protocol: PROTOCOL, client: place.who.hello(), version: place.version.clone(), run: Some(run.in_hello()) };
    match link.send(&[&write_hello(&hello)], until) {
        // (whoever closed it may have said why)
        Ok(()) | Err(Why::Lost) => {}
        Err(why) => return Err(why),
    }
    let welcome = loop {
        match link.next(Some(until))? {
            Frame::Message(message) => match read(message)? {
                FromCore::Message(CoreMessage::Welcome(welcome)) => break welcome,
                FromCore::Message(CoreMessage::Refused(it)) => return Err(Why::Refused(it.refusal)),
                FromCore::Message(_) | FromCore::Answer(_) => return Err(Why::Nonsense("something before its welcome".into())),
                FromCore::Skip => {}
            },
            Frame::Unknown { .. } => {}
            _ => return Err(Why::Nonsense("something before its welcome".into())),
        }
    };
    if !(PROTOCOL.accepts..=PROTOCOL.speaks).contains(&welcome.protocol) {
        return Err(Why::Nonsense(format!("a welcome in protocol {}", welcome.protocol)));
    }
    if place.who.can_be(&welcome.caller) { Ok((link, welcome)) } else { Err(Why::Stranger(Box::new(welcome.caller))) }
}
/// A message of the core's. What is wrong with one is said without anything that was in it: that could be a secret.
fn read(message: &[u8]) -> Result<FromCore, Why> {
    read_core(message).map_err(|_| {
        let why = json::check_quietly(message, CORE_JSON).err().map_or("none of its messages".into(), |why| format!("not valid JSON: {why}"));
        Why::Nonsense(why)
    })
}
