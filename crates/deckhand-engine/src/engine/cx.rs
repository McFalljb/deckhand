//! What a handler works with: the model, and everything else it may do.

use std::{
    any::Any,
    cell::Cell,
    collections::{BTreeSet, VecDeque},
    fmt::{Debug, Display},
    rc::Rc,
    sync::Arc,
    time::Duration,
};

use serde::{Serialize, de::DeserializeOwned};

use deckhand_holder_wire::{
    ChildKey,
    launch::{Launch, Role},
    message::{Fault, ToHolder},
};
use deckhand_protocol::{
    agent::IntegrationAbility,
    caller::Caller,
    command::Wire,
    error::{ErrorCode, Refusal},
    frame::Channel,
    id::{ClientId, Id, Kind, RequestId, Seq, SessionId, TabId},
    json::Typed,
    message::{CallWhat, CoreMessage, Final, Happened, WithReply},
    stream::Streamed,
    text::{AppLine, FileArg, Secret, Sha256},
    view::NoticeRow,
};

use super::{
    above::{SpeaksForTerminals, StartsPrograms},
    command::{Answer, Later, Outcome, Told, told},
    ends::Ending,
    events::About,
    gate::Seen,
    hex,
    io::{Effect, Guarded, Io, LinkId, Now, Pool, ProcessId},
    life::Life,
    links, next_channel,
    on::{EndOf, On, To, What},
    requests::Asked,
};
use crate::{
    limits::FAR_READS_MAX,
    model::{
        IsNews, Model, News,
        place::Place,
        rows::{Far, json},
    },
    views::See,
};

/// What goes on once something came. It holds ids and what the caller said, never what the model says: that has moved on.
pub trait Step: Debug + Clone + PartialEq + 'static {
    /// What it waits for.
    type Came: 'static;
    type Reply: Wire;
    /// `came`, or why it doesn't: too late, cancelled, whoever was asked is gone. `came?` refuses the request with that. Whether anybody can
    /// have done some of it, [`Cx::never_left`] says.
    ///
    /// If what it changes or begins can't be stored, that is undone, and this is called again with the reason. What it refuses
    /// is said, whatever the disk says.
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply>;
    /// It is over with a refusal, by itself or because nobody wants it any more, and then `go_on` wasn't even called. A refusal undoes
    /// its unit. So here goes whatever stands in the model for this wait: in a unit of its own, as something that has happened. `said`: the
    /// refusal, as whoever asked is told it.
    fn given_up(self, _: &mut Cx<'_>, _: GivenUp, _said: &Refusal) {}
}
/// Why a step was given up.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GivenUp {
    /// Whoever asked is gone, so nobody hears what comes of it. They haven't said that they don't want it.
    Unheard,
    /// It was refused, took too long, or whoever asked took it back.
    Refused,
}
/// For a request that nobody wants any more.
impl From<GivenUp> for Refusal {
    fn from(why: GivenUp) -> Self {
        Self::new(ErrorCode::Cancelled, if why == GivenUp::Unheard { "Whoever asked for it is gone." } else { "It was cancelled." })
    }
}
/// A step of what nobody asked for: `Cx::begin`.
pub trait Unasked: Step {
    /// Whether it is still wanted, asked just before it leaves: at once, or when it gets its place. If not, it never starts.
    /// (For a request, its `about` is asked instead.)
    fn still(&self, _: &Cx<'_>) -> bool {
        true
    }
    /// It is a part of what somebody waits for the end of (`on::end_of`), and only for them: whatever is asked of a request before
    /// anything of its own leaves is asked of theirs, too. If nobody waits any more, or they may not have it any more, it never
    /// starts.
    fn is_for(&self) -> Option<EndOf> {
        None
    }
    /// It is begun and heard also once its core has ended ([`Core::end`](super::Core::end)), and nothing else is then. So it stores nothing.
    fn is_for_the_end(&self) -> bool {
        false
    }
}

pub(super) type Came = Result<Box<dyn Any>, Refusal>;
pub(super) trait AnyStep: Debug {
    fn go_on(&self, cx: &mut Cx<'_>, came: Came) -> Result<Told, Refusal>;
    fn given_up(&self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal);
    fn still(&self, _: &Cx<'_>) -> bool {
        unreachable!("a request's command is asked")
    }
    fn is_for(&self) -> Option<EndOf> {
        None
    }
    fn is_for_the_end(&self) -> bool {
        false
    }
    fn as_any(&self) -> &dyn Any;
    fn is(&self, other: &dyn AnyStep) -> bool;
}
impl<S: Step> AnyStep for S {
    fn go_on(&self, cx: &mut Cx<'_>, came: Came) -> Result<Told, Refusal> {
        let came = came.map(|came| *came.downcast::<S::Came>().expect("what this step waits for"));
        Step::go_on(self.clone(), cx, came).map(told)
    }
    fn given_up(&self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        Step::given_up(self.clone(), cx, why, said);
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is(&self, other: &dyn AnyStep) -> bool {
        other.as_any().downcast_ref() == Some(self)
    }
}
/// Whether it is one of those that somebody means.
type Which<'a> = &'a dyn Fn(&dyn AnyStep) -> bool;
fn like<S: Step>(which: impl Fn(&S) -> bool) -> impl Fn(&dyn AnyStep) -> bool {
    move |step| step.as_any().downcast_ref().is_some_and(&which)
}
/// The step itself, for whoever looks for it, and it can say whether it is wanted.
#[derive(Debug)]
struct Nobodys<S>(S);
impl<S: Unasked> AnyStep for Nobodys<S> {
    fn go_on(&self, cx: &mut Cx<'_>, came: Came) -> Result<Told, Refusal> {
        AnyStep::go_on(&self.0, cx, came)
    }
    fn given_up(&self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        AnyStep::given_up(&self.0, cx, why, said);
    }
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.still(cx)
    }
    fn is_for(&self) -> Option<EndOf> {
        self.0.is_for()
    }
    fn is_for_the_end(&self) -> bool {
        self.0.is_for_the_end()
    }
    fn as_any(&self) -> &dyn Any {
        &self.0
    }
    fn is(&self, other: &dyn AnyStep) -> bool {
        self.0.is(other)
    }
}

/// In which unit of this core something came, or was changed last. A clock couldn't say what was first: two things can be
/// in one moment, and it can be set back.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct UnitNo(pub(super) u64);

/// Something to wait for, and what goes on then.
#[derive(Debug)]
pub(super) struct Begun {
    pub what: What,
    pub at_most: Duration,
    pub step: Rc<dyn AnyStep>,
}
/// What a unit decides about another request, or about a wait. It counts once the unit is stored.
pub(super) enum Decided {
    /// The user has agreed to it.
    Agreed(RequestId, Seen),
    /// Nobody wants it any more.
    Cancelled(RequestId, GivenUp),
    /// It ends, or its part does, without having gone on. That is stored in the same unit, and counts whatever the disk says: somebody said no.
    Over(RequestId, Final),
    /// The same with what somebody has said to it, which counts only once it is stored.
    Answered(RequestId, Final),
    /// What this waits for has come.
    Came(u64, Came),
    /// It isn't to wait any longer, and why.
    Ended(u64, Refusal),
}

/// A frame for the session holder. (It has no `Debug`: there can be a secret in it.)
pub(super) struct ForHolder {
    pub child: Option<ChildKey>,
    pub frame: Vec<u8>,
    pub effect: Effect,
}

/// What a client is told, beside its views.
pub(super) enum ForClient {
    Message(Box<CoreMessage>),
    App(AppLine),
    /// Of a terminal, as it is on the wire.
    Frame(Vec<u8>),
}

/// What was done besides changing the model. It leaves once that is stored.
#[derive(Default)]
pub(super) struct Turn {
    /// Policy wants a yes, but the command hasn't said what it found yet.
    pub preflight: bool,
    pub news: VecDeque<News>,
    /// What this request goes on with.
    pub waiting: Option<Begun>,
    /// What nobody waits for.
    pub begun: Vec<Begun>,
    pub decided: Vec<Decided>,
    pub events: Vec<(About, Happened)>,
    /// It leaves in this order.
    pub to_clients: Vec<(LinkId, ForClient)>,
    /// After everything that this unit waits for is registered.
    pub to_holder: Vec<ForHolder>,
    /// Lifecycle control actions for the runtime holder link (`holder.recover`, `holder.replace`).
    pub holder_controls: Vec<super::io::HolderControl>,
    /// See `Cx::watches`.
    pub watches: Option<BTreeSet<Place>>,
    /// Before anything that this unit begins. See `Cx::guards`.
    pub guards: Option<Vec<Guarded>>,
    /// After the answer.
    pub streams: Vec<(Option<LinkId>, Channel, Arc<[u8]>)>,
    /// Which links end, and why.
    pub ended: Vec<(LinkId, Refusal)>,
    /// Callers whose client runs are permanently revoked and must be forgotten immediately once stored.
    pub forgotten: Vec<Caller>,
    /// Tokens whose programs have ended, as the gate has found.
    pub dead: Vec<Sha256>,
    /// Why the engine itself couldn't do something for it: `Life::because`.
    pub why: Option<Refusal>,
    /// See `Cx::has_happened`.
    pub has_happened: bool,
    /// See `Cx::is_noticed`.
    pub is_noticed: bool,
    /// See `Cx::lasts`.
    pub lasts: bool,
    /// This unit entered `Handle::propose` instead of `Handle::run`.
    pub proposed: bool,
    /// The core ends after it: `ends`.
    pub ends: Option<Ending>,
    /// How many rows it has read: `Cx::read`.
    pub reads: Cell<usize>,
}
impl Turn {
    fn all_begun(&self) -> impl Iterator<Item = &Begun> {
        self.waiting.iter().chain(&self.begun)
    }
    pub fn did(&self) -> bool {
        self.waiting.is_some() || self.did_besides_waiting()
    }
    pub fn did_besides_waiting(&self) -> bool {
        !self.begun.is_empty()
            || self.ends.is_some()
            || self.watches.is_some()
            || self.guards.is_some()
            || !(self.decided.is_empty()
                && self.to_holder.is_empty()
                && self.events.is_empty()
                && self.to_clients.is_empty()
                && self.streams.is_empty()
                && self.ended.is_empty()
                && self.forgotten.is_empty())
    }
    /// The most that anything does which leaves, and so how well this unit has to be stored.
    pub fn effect(&self) -> Effect {
        if self.lasts {
            return Effect::Acts;
        }
        self.all_begun().map(|begun| begun.what.effect()).chain(self.to_holder.iter().map(|word| word.effect)).max().unwrap_or(Effect::Looks)
    }
}

pub struct Cx<'a> {
    pub model: &'a mut Model,
    /// Whose command this is; the core's own for what nobody asked for.
    pub caller: &'a Caller,
    pub(super) token: Option<Sha256>,
    pub(super) asked: Option<&'a Asked>,
    /// See `Cx::granted`.
    pub(super) granted: bool,
    /// See `Cx::never_left`.
    pub(super) never_left: bool,
    pub(super) now: Now,
    pub(super) unit: UnitNo,
    pub(super) turn: &'a mut Turn,
    pub(super) io: &'a mut dyn Io,
    pub(super) life: &'a Life,
    pub(super) last_channel: &'a Cell<u32>,
}

impl Cx<'_> {
    pub fn still_authorized(&self, id: RequestId, who: &Caller) -> bool {
        self.life.get(id).is_some_and(|request| {
            let asked = &request.task().asked;
            request.cancelled.is_none() && &asked.caller == who && asked.token.is_none_or(|key| self.model.engine.whose(&*self.io, &key, None).is_some_and(|(caller, _)| caller == who))
        })
    }
    pub fn now(&self) -> Now {
        self.now
    }
    /// How long this unit has taken until now.
    pub fn took(&self) -> Duration {
        self.io.now().mono.since(self.now.mono)
    }
    /// This unit: for whatever a user may decide about later, when it changes.
    pub fn unit(&self) -> UnitNo {
        self.unit
    }
    /// The last unit that was done when this command came, however long ago by now. Its sender decided about what was there
    /// then, and about nothing newer.
    pub fn came_after(&self) -> UnitNo {
        self.asked.map_or(self.unit, |asked| asked.after)
    }
    /// Whether this command waits for something, or has: this isn't the first look at it. (It has a first look of its own also if another
    /// one has it done.) `about` is asked again before each later step, and by then what the command is about can be gone, also by its own doing. A domain that says yes to that looks in the step what became of it.
    pub fn has_begun(&self) -> bool {
        self.asked.is_some_and(|asked| self.life.has_begun(asked.id))
    }
    /// The link of the client whose command this is, if it is still there. It can be another one than the command came over.
    pub fn link(&self) -> Option<LinkId> {
        self.model.engine.link_of(self.asked?.id.client)
    }
    /// The request that this is done for.
    pub fn request(&self) -> Option<RequestId> {
        self.asked.map(|asked| asked.id)
    }
    /// Whether the link over which this is asked is that of an integration that can do this.
    pub fn can(&self, what: IntegrationAbility) -> bool {
        let link = self.link().and_then(|link| self.model.engine.links.get(&link));
        link.and_then(|link| link.integration.as_ref()).is_some_and(|it| it.abilities.contains(&what))
    }
    /// Whether the client that sent this request is there now.
    pub fn is_there(&self, request: RequestId) -> bool {
        self.model.engine.link_of(request.client).is_some()
    }
    /// The program whose token this is, if Deckhand started it.
    pub fn child(&self) -> Option<ChildKey> {
        (self.model.above().programs.whose)(self.model, self.token.as_ref()?)
    }
    /// Which run of a client that is. It is the same over every link that it has.
    pub fn client(&self) -> Option<ClientId> {
        self.asked.map(|asked| ClientId(asked.id.client))
    }
    /// The tab and the session that the caller is in itself.
    pub fn at(&self) -> (Option<TabId>, Option<SessionId>) {
        self.model.engine.at(self.token)
    }
    /// Whether a grant of the user's has answered for them, or they would have been asked. Then the change belongs to that
    /// grant's undo group.
    pub fn granted(&self) -> bool {
        self.granted
    }
    /// What comes to this step is an error, and it is the engine that never let the work leave which it waited for: a job or a call that does
    /// more than look. **So nobody has done anything of it, nor ever will.** Without this an error says that nobody knows how far it came.
    ///
    /// If what a step makes of that can't be stored, it is called again with that reason, and then this isn't said any more: the store has
    /// what it had before, and whoever goes on goes by that.
    pub fn never_left(&self) -> bool {
        self.never_left
    }
    /// Refuses what somebody would do to the tab, or to the whole session, that they are in themselves.
    pub fn not_itself(&self, tab: Option<TabId>, session: Option<SessionId>) -> Result<(), Refusal> {
        let (own_tab, own_session) = self.at();
        let itself = tab.is_some() && tab == own_tab || session.is_some() && session == own_session;
        if itself { Err(Refusal::new(ErrorCode::NotNow, "This is where you run yourself.")) } else { Ok(()) }
    }
    /// The model for whoever sent the command: to say something with a path or somebody else's words in it.
    pub fn see(&self) -> See<'_> {
        See { model: self.model, who: self.caller, client: self.client() }
    }
    /// What the caller means by a path. `base`: the folder of their session.
    pub fn place(&self, arg: &FileArg, base: Option<&Place>) -> Result<Place, Refusal> {
        self.see().place(arg, base)
    }
    /// A row that isn't in the model, as this unit has it by now. `None`: there is none. **Refused, nobody can tell:** the disk is broken, or
    /// a newer Deckhand wrote it. Then nothing may be decided as if there were none. Read before you write over one.
    pub fn read<K: Ord + Serialize, V: Clone + DeserializeOwned>(&self, table: &Far<K, V>, key: &K) -> Result<Option<V>, Refusal> {
        table.find(key).map_or_else(|| self.read_store(table.name(), &json(key))?.map(|row| table.parsed(&row)).transpose(), Ok)
    }
    fn read_store(&self, table: &str, key: &str) -> Result<Option<String>, Refusal> {
        if self.turn.reads.replace(self.turn.reads.get() + 1) >= FAR_READS_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, "This would read too much of Deckhand's store at once."));
        }
        self.io.row(table, key)
    }
    /// One that was never used, and never will be again.
    pub fn new_id<K: Kind<Local = Seq>>(&mut self) -> Id<K> {
        Id::here(self.model.engine.count(K::PREFIX))
    }
    /// From now on somebody elsewhere can be told of this folder and of what is in it: as a handle, and never its path.
    pub fn show_folder(&mut self, folder: &Place) {
        if !self.model.engine.folders.iter().any(|(_, it)| it == folder) {
            let handle = hex(&self.io.random()[..16]);
            self.model.engine.folders.insert(handle, folder.clone());
        }
    }
    /// For the end of a name that nobody else may know, as in `task.removing-0123456789abcdef`. Whoever begins something with it stores it
    /// before, so that a later core can find that.
    pub fn nonce(&mut self) -> String {
        hex(&self.io.random()[..8])
    }
    /// Nobody can guess it.
    pub fn random_secret(&mut self) -> Secret {
        Secret::new(Sha256(self.io.random()).to_string())
    }
    /// Whether this very program still runs. When in doubt, no.
    pub fn runs(&self, process: ProcessId) -> bool {
        self.io.runs(process)
    }
    /// To the domains that use this one: each hears it in this turn, after the handler.
    pub fn tell(&mut self, news: impl IsNews) {
        self.turn.news.push_back(News::new(news));
    }
    /// An event, for whoever listens. Say it before you take away what it is about: whose that was is noted here.
    pub fn happened(&mut self, what: Happened) {
        self.turn.events.push((About::of(self.model, &what), what));
    }
    /// That of an entry of the bell. Whoever is shown the entry hears of it, and nobody else.
    pub fn rang(&mut self, it: NoticeRow) {
        self.turn.events.push(About::of_notice(self.model, it));
    }
    /// Credential, not just the caller name, for run-private work and responses.
    pub fn credential(&self) -> Option<Sha256> {
        self.token
    }
    /// Only this worker may hear the event, now or later.
    pub fn private_event(&mut self, recipient: Sha256, what: Happened) {
        assert!(matches!(what, Happened::PluginAction(_) | Happened::PluginExecDone(_)));
        let mut about = About::of(self.model, &what);
        about.recipient = Some(recipient);
        self.turn.events.push((about, what));
    }
    /// To one client, after its views.
    pub fn send(&mut self, link: LinkId, message: CoreMessage) {
        let who = self.model.engine.links.get(&link).and_then(|link| link.caller.as_ref());
        assert!(!message.is_for_window() || matches!(who, None | Some(Caller::UserHere {})), "{who:?} is sent something of the apps in this machine's window");
        assert!(!matches!(who, Some(Caller::App { .. })), "an app is sent lines of its own protocol, and nothing else");
        self.turn.to_clients.push((link, ForClient::Message(Box::new(message))));
    }
    /// One line of the app's own protocol. Only for a link whose hello has been answered.
    pub fn send_app(&mut self, link: LinkId, line: AppLine) {
        assert!(matches!(self.model.engine.links.get(&link).and_then(|it| it.caller.as_ref()), Some(Caller::App { .. })));
        self.turn.to_clients.push((link, ForClient::App(line)));
    }
    /// A frame of a terminal for one client, behind all that this unit has said to it before. Only `terminal` can call this, and
    /// only if the link `flows`: so no link ever has more of them than its limit and one frame.
    pub fn show(&mut self, _: impl SpeaksForTerminals, link: LinkId, frame: Vec<u8>) {
        assert!(self.flows(link), "whoever has a frame asks first");
        self.turn.to_clients.push((link, ForClient::Frame(frame)));
    }
    /// Whether the link has room for one more frame of its terminals. If not, `terminal` is told when.
    pub fn flows(&self, link: LinkId) -> bool {
        let of_this_unit = self.turn.to_clients.iter().filter(|(to, _)| *to == link).map(|(_, what)| if let ForClient::Frame(frame) = what { frame.len() } else { 0 }).sum();
        self.io.flows(link, of_this_unit)
    }
    /// What to say in a reply, or in a message, of something too large for it. Its bytes follow the answer, on a channel that no
    /// link has used. `to`: `link()`, for a reply. If nobody is there, they hear of it without the bytes, and an answer that
    /// names some is kept for nobody who asks once more: nothing would follow it.
    pub fn stream(&mut self, to: Option<LinkId>, bytes: Arc<[u8]>) -> Streamed {
        let channel = next_channel(self.last_channel);
        let streamed = Streamed::new(channel, &bytes);
        self.turn.streams.push((to, channel, bytes));
        streamed
    }
    /// One that no link has used.
    pub fn new_channel(&self) -> Channel {
        next_channel(self.last_channel)
    }
    /// One line for the core's log: no secrets, no texts of the user's.
    pub fn note(&mut self, line: &str) {
        self.io.note(line);
    }
    /// Whether this unit is about what the world did, so that nothing of it can be undone: nothing is to begin in it that must
    /// be on the drive first.
    pub fn has_happened(&self) -> bool {
        self.turn.has_happened
    }
    /// This unit has to be on the drive before anybody hears of it, though nothing leaves that acts: it takes something away from
    /// somebody, like a grant, and a power cut must not give it back.
    pub fn lasts(&mut self) {
        self.turn.lasts = true;
    }
    /// From now on somebody wants to hear when something changes in these folders, and in no others. Only `workspace` calls this.
    pub fn watches(&mut self, folders: BTreeSet<Place>) {
        self.turn.watches = Some(folders);
    }
    /// See [`Process::guards`](super::io::Process::guards). Only `harness` calls this.
    pub fn guards(&mut self, all: Vec<Guarded>) {
        self.turn.guards = Some(all);
    }
    /// See [`Process::own_file`](super::io::Process::own_file). Only `harness` calls this, in its `start`.
    pub fn own_file(&self, file: &Place, most: usize) -> Result<Option<Vec<u8>>, Refusal> {
        self.io.own_file(file, most)
    }
    /// To the session holder, once this unit is stored. What came of it is news. An error: it doesn't fit into a frame. Only
    /// `terminal` can call this, and only for what neither starts a child nor lets it go.
    pub fn tell_holder(&mut self, _: impl SpeaksForTerminals, message: &ToHolder<'_>, effect: Effect) -> Result<(), Fault> {
        use ToHolder as T;
        let child = match message {
            T::Spawn { .. } | T::Release { .. } => panic!("that is `launch`'s to say"),
            T::Confirm { key, .. } | T::Input { key, .. } | T::CloseInput { key, .. } | T::InputIfIdle { key, .. } | T::Resize { key, .. } | T::Signal { key, .. } | T::Front { key, .. } => Some(*key),
            T::Hello { .. } | T::Upgrade { .. } | T::Stored { .. } | T::Ping { .. } | T::Supervise(_) | T::Goodbye(_) | T::KeepLock | T::Keep { .. } => None,
        };
        self.say_to_holder(child, message, effect)
    }
    /// Whether the runtime edge supports holder lifecycle control (`holder.recover`, `holder.replace`).
    pub fn holder_can_control(&self) -> bool {
        self.io.has_control()
    }
    /// Request a lifecycle control action on the runtime holder link. Only `terminal` can call this.
    pub fn control_holder(&mut self, _: impl SpeaksForTerminals, action: super::io::HolderControl) {
        self.turn.holder_controls.push(action);
    }
    /// Starts this child, once its key is on the drive. Only `launch` can call this.
    pub fn start_child(&mut self, _: impl StartsPrograms, child: ChildKey, launch: Launch) -> Result<(), Fault> {
        let is_terminal = matches!(launch.role, Role::Terminal(_));
        self.say_to_holder(Some(child), &ToHolder::Spawn { key: child, launch }, Effect::Acts)?;
        if is_terminal {
            (self.model.above().terminals.starts)(self, child);
        }
        Ok(())
    }
    /// The holder forgets this child, and ends it if it runs: once it is stored that nobody wants it. Only `launch` can call this.
    pub fn release_child(&mut self, _: impl StartsPrograms, child: ChildKey) {
        self.say_to_holder(Some(child), &ToHolder::Release { key: child }, Effect::Writes).expect("a frame without anything in it");
    }
    fn say_to_holder(&mut self, child: Option<ChildKey>, message: &ToHolder<'_>, effect: Effect) -> Result<(), Fault> {
        let mut frame = vec![];
        message.put(&mut frame)?;
        self.turn.to_holder.push(ForHolder { child, frame, effect });
        Ok(())
    }
    /// Where a program reaches this core.
    pub fn socket(&self) -> String {
        self.model.engine.setup().socket.path().to_str().expect("a place is text").into()
    }
    /// The folder that this core was installed in. Empty if it wasn't.
    pub fn installed(&self) -> String {
        self.model.engine.setup().installed.as_ref().map_or(String::new(), |folder| folder.as_str().into())
    }
    /// A name for a child that none has had: not even one that a later core started, before this store was put back.
    pub fn new_child(&mut self) -> ChildKey {
        let mut some = [0; 8];
        some.copy_from_slice(&self.io.random()[..8]);
        ChildKey::new(u64::from_le_bytes(some) | 1).expect("not 0")
    }
    /// Whether the holder may be told something large now. If not, `terminal` tells when.
    pub fn holder_has_room(&self) -> bool {
        self.io.has_room()
    }
    /// Ends a link: whoever is there may nothing any more, whatever they have sent already. They are told why, and by its code
    /// they know what to do.
    pub fn end_link(&mut self, link: LinkId, why: Refusal) {
        let Some(it) = self.model.engine.links.change(&link).filter(|link| !link.has_ended()) else { return };
        it.until = None;
        it.waits_no_more();
        if it.caller.is_some() {
            (it.caller, it.events, it.views) = (None, None, vec![]);
            self.tell(links::News::Went(link));
        }
        self.turn.ended.push((link, why));
    }
    /// Disposes of every client run belonging to `caller` once this unit commits (sending `links::News::Left`
    /// immediately rather than waiting `CLIENT_WAIT`). Call after ending every live link of `caller`.
    pub fn forget_caller(&mut self, caller: Caller) {
        self.turn.forgotten.push(caller);
    }

    /// The request goes on with `step` once `on` came. It is the last thing a handler does: `return cx.wait(…)`.
    pub fn wait<S: Step>(&mut self, on: On<S::Came>, step: S) -> Outcome<S::Reply> {
        self.goes_on_after(on.what, on.at_most, Rc::new(step))?;
        Ok(Answer::Later(Later(None)))
    }
    // (Each of these that is generic is a thin shell over one that isn't: only the shell is compiled in every package that uses it.)
    fn goes_on_after(&mut self, what: What, at_most: Duration, step: Rc<dyn AnyStep>) -> Result<(), Refusal> {
        let asked = self.asked.expect("nobody asked for this: `cx.begin`, which can say whether it is still wanted");
        let begun = self.wanted().and_then(|()| self.has_room(asked)).and_then(|()| self.hold(what, at_most, step));
        let begun = begun.map_err(|why| self.because(why))?;
        assert!(self.turn.waiting.replace(begun).is_none(), "a request waits for one thing at a time");
        Ok(())
    }
    /// Begins something that nobody asked for: from `hear`, `due` or beside a request, which doesn't wait for it. The same
    /// again, while the first hasn't started, is one. If there is no room, keep a mark and come back in `due`.
    ///
    /// Beside a request, what does more than look counts as done by that request from this unit on, also if it isn't wanted any
    /// more before it has started. So if the rest can't be done, whoever asked hears `interrupted`. That is too careful in a rare
    /// case, and better than a second record of who still wants what.
    pub fn begin<S: Unasked>(&mut self, on: On<S::Came>, step: S) -> Result<(), Refusal> {
        self.begins(on.what, on.at_most, Rc::new(Nobodys(step)))
    }
    fn begins(&mut self, what: What, at_most: Duration, step: Rc<dyn AnyStep>) -> Result<(), Refusal> {
        if let What::Job { job, pool, .. } = &what {
            let of_this_unit = self.turn.begun.iter().filter_map(|other| if let What::Job { job, .. } = &other.what { Some((&**job, &*other.step)) } else { None });
            if self.life.queued(*pool).chain(of_this_unit).any(|(other, its)| job.is(other) && step.is(its)) {
                return Ok(());
            }
        }
        let begun = self.hold(what, at_most, step).map_err(|why| self.because(why))?;
        self.turn.begun.push(begun);
        Ok(())
    }
    /// A reason of the engine's own, for whoever asked: `Life::as_told`.
    pub(super) fn because(&mut self, why: Refusal) -> Refusal {
        self.turn.why.insert(why).clone()
    }
    /// Whether work with such a step still waits for its place: then nothing of it has been done.
    pub fn is_queued<S: Step>(&self, which: impl Fn(&S) -> bool) -> bool {
        self.has_queued(&like(which))
    }
    fn has_queued(&self, which: Which<'_>) -> bool {
        Pool::ALL.iter().flat_map(|pool| self.life.queued(*pool)).any(|(_, step)| which(step))
    }
    /// Whether a worker with such a step has begun and not ended: also one that didn't end in time, so that its step was told that
    /// nobody knows.
    pub fn is_at_work<S: Step>(&self, which: impl Fn(&S) -> bool) -> bool {
        self.has_at_work(&like(which))
    }
    fn has_at_work(&self, which: Which<'_>) -> bool {
        self.life.at_work().any(which)
    }
    /// Whether somebody still waits for the end of this: `on::end_of`.
    pub fn is_awaited<C: 'static>(&self, what: &impl Display) -> bool {
        !self.life.waits_for_end(&EndOf::of::<C>(what)).is_empty()
    }
    /// Such steps of all requests that wait with one now.
    pub fn waiting<S: Step>(&self) -> impl Iterator<Item = &S> {
        self.life.with::<S>().map(|(_, step)| step)
    }
    /// If this command is done for another one (`on::command`): the step that goes on after it, if it is such a one.
    pub fn done_for<S: Step>(&self) -> Option<&S> {
        self.life.whole_waits_with(self.asked?.id)?.as_any().downcast_ref()
    }
    fn hold(&mut self, mut what: What, at_most: Duration, step: Rc<dyn AnyStep>) -> Result<Begun, Refusal> {
        match &mut what {
            What::Call { to, what, .. } => {
                let window = || self.model.engine.window().ok_or_else(links::no_window);
                let link = match to {
                    // A user's clipboard belongs to that client. Never redirect an explicit copy
                    // to the host when a browser disconnects.
                    To::Link(link) if matches!(what, CallWhat::CopyText(_)) => {
                        if !matches!(self.model.engine.links.get(link).and_then(|it| it.caller.as_ref()), Some(Caller::UserHere {} | Caller::UserInBrowser { .. })) {
                            return Err(Refusal::new(ErrorCode::Gone, "The clipboard isn't available any more."));
                        }
                        *link
                    }
                    To::Link(link) if !what.is_for_window() => *link,
                    _ => window()?,
                };
                if !self.model.engine.links().any(|(id, _)| *id == link) {
                    return Err(Refusal::new(ErrorCode::Gone, "Whoever could do this isn't connected any more."));
                }
                *to = To::Link(link);
                if let CallWhat::Tab(call) = what {
                    call.by = self.caller.clone();
                }
            }
            What::Job { pool, .. } => {
                let more = self.turn.all_begun().filter(|begun| matches!(&begun.what, What::Job { pool: other, .. } if other == pool)).count();
                if !self.life.has_room(*pool, more) {
                    return Err(Refusal::new(ErrorCode::QueueFull, "Too much of this is being done already."));
                }
            }
            // (so whoever stores one that names itself makes no circle)
            What::Command(_) if self.life.request(self.asked.expect("only a request does another command").id).part.is_some() => {
                return Err(Refusal::new(ErrorCode::WrongKind, "A command that was stored can't have another one done."));
            }
            What::Command(_) | What::Word | What::EndOf(_) => {}
        }
        Ok(Begun { what, at_most, step })
    }
    /// Somebody is shown something for this request, like a question. So from this unit on it was done, though nothing that lasts has
    /// changed: whoever asks after a crash hears that nobody can tell what came of it, and never that it didn't run.
    pub fn is_noticed(&mut self) {
        self.turn.is_noticed = true;
    }
    /// The end of every request with such a step: in this very unit, and stored with it. So nobody can have said something that never gets
    /// to whoever waits for it, and if it can't be stored nothing was said. No step goes on for it, so what stands in the model for that wait goes here.
    pub fn answers<S: Step>(&mut self, reply: &Result<S::Reply, Refusal>, which: impl Fn(&S) -> bool) {
        let answer: Final = match reply {
            Ok(reply) => Final::Ok(WithReply { reply: Typed::of(reply) }),
            Err(why) => why.clone().into(),
        };
        self.are_answered(&answer, &like(which));
    }
    fn are_answered(&mut self, answer: &Final, which: Which<'_>) {
        let requests = self.life.waits_with(which).filter_map(|wait| self.life.wait(wait).of);
        self.turn.decided.extend(requests.map(|request| Decided::Answered(request, answer.clone())));
    }
    /// What every request with such a step waited for has come. Each goes on in a unit of its own, right after this one.
    pub fn end<S: Step<Came: Clone>>(&mut self, came: &S::Came, which: impl Fn(&S) -> bool) {
        self.have_come(&|| Box::new(came.clone()), &like(which));
    }
    fn have_come(&mut self, came: &dyn Fn() -> Box<dyn Any>, which: Which<'_>) {
        let waits = self.life.waits_with(which);
        self.turn.decided.extend(waits.map(|wait| Decided::Came(wait, Ok(came()))));
    }
    /// The same for whoever waits for the end of this (`on::end_of`), or why there is nothing to come. `C` is what they wait for.
    pub fn end_of<C: Clone + 'static>(&mut self, what: &impl Display, came: &Result<C, Refusal>) {
        self.has_ended(&EndOf::of::<C>(what), &|| came.clone().map(|came| Box::new(came) as _));
    }
    fn has_ended(&mut self, what: &EndOf, came: &dyn Fn() -> Came) {
        let waits = self.life.waits_for_end(what);
        self.turn.decided.extend(waits.into_iter().map(|(wait, _)| Decided::Came(wait, came())));
    }
    /// Every wait with such a step ends with this refusal, whatever it is for, and goes on with that in a unit of its own, right after this
    /// one. Work that only looks is told to stop, and nobody waits until it has. **Work or a call that acts is stopped as after a cancel:**
    /// what became of it counts, and not this.
    pub fn end_with<S: Step>(&mut self, why: &Refusal, which: impl Fn(&S) -> bool) {
        self.are_ended(why, &like(which));
    }
    fn are_ended(&mut self, why: &Refusal, which: Which<'_>) {
        let waits = self.life.waits_with(which);
        self.turn.decided.extend(waits.map(|wait| Decided::Ended(wait, why.clone())));
    }
}

/// For whoever does others' commands in a test.
#[cfg(any(test, feature = "testing"))]
impl<'a> Cx<'a> {
    pub fn asked(&self) -> &'a deckhand_protocol::command::Command {
        &self.asked.expect("a request").command
    }
    /// Which request that is, and whose.
    pub fn asked_by(&self) -> (RequestId, &'a Caller) {
        let asked = self.asked.expect("a request");
        (asked.id, &asked.caller)
    }
    pub fn command_text(&self) -> String {
        match self.asked() {
            deckhand_protocol::command::Command::TerminalSendText(it) => it.text.as_str().into(),
            other => panic!("{other:?} isn't a script"),
        }
    }
}
