//! The session: which link there is, how far it is, and what the owner is told next.

use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    fmt, mem,
    sync::Arc,
    time::{Duration, Instant},
};

use deckhand_protocol::{
    caller::Caller,
    command::Command,
    error::{ErrorCode, Refusal},
    frame::{Channel, Frame, Grid},
    hello::Welcome,
    id::{AskId, PluginId, RequestId, TabId},
    limits::VIEWS_BYTES_MAX,
    message::{Answer, AppStarts, Call, CallWhat, ClientMessage, CoreMessage, Facts, Final, FromCore, Panes, Ping, PluginBundles, TabReportMessage, ToApp, ViewSubscribe, write},
    number::Count,
    plugin::PluginBundle,
    stream::Incoming,
    text::Line,
    version::PROTOCOL,
    view::{EachView, OneView, Replica, Selector, ViewDelta, ViewLarge, ViewName, ViewRev, Views, ViewsDelta, each_view},
};

use crate::{
    ModCode,
    in_terminal::InTerminal,
    io::{Came, Door, Link, Piece, Wake},
    plugin_is_live,
    redial::Redial,
    requests::{End, Nonsense, Requests, WhyNot},
    retain_selected,
    terminals::Terminals,
};

/// So many messages about documents wait for an answer that came before them.
const LATER_MAX: usize = 1024;

// The package limits also bound a delivery. Messages may overtake the last stream of another
// package, but never let stalled streams pin an unbounded number of packages on this link.
const PACKAGES_IN_FLIGHT: usize = 16;
const PACKAGE_BYTES: u64 = 4 << 20;
const PACKAGE_FILES: usize = 256;

struct Package {
    one: ModCode,
    waiting: BTreeMap<Channel, (usize, Incoming)>,
}
impl Package {
    fn new(bundle: PluginBundle) -> Option<Self> {
        if bundle.files.len() > PACKAGE_FILES {
            return None;
        }
        let mut left = PACKAGE_BYTES;
        let mut waiting = BTreeMap::new();
        for (index, file) in bundle.files.iter().enumerate() {
            let stream = Incoming::new(file.code.clone(), left).ok()?;
            left -= file.code.bytes.get();
            if waiting.insert(file.code.channel, (index, stream)).is_some() {
                return None;
            }
        }
        let code = vec![String::new(); bundle.files.len()];
        Some(Self { one: ModCode { bundle, code }, waiting })
    }
    fn placement(&self) -> bool {
        self.one.bundle.manifest.panel_overrides.iter().flatten().next().is_some()
    }
    fn piece(&mut self, channel: Channel, piece: Piece) -> Option<()> {
        match piece {
            Piece::Data { offset, bytes } => self.waiting.get_mut(&channel)?.1.piece(offset, &bytes).ok(),
            Piece::Close => {
                let (i, stream) = self.waiting.remove(&channel)?;
                self.one.code[i] = String::from_utf8(stream.done().ok()?).ok()?;
                Some(())
            }
            _ => None,
        }
    }
}

/// What the owner is told, one thing after the other.
#[derive(Debug)]
#[allow(clippy::large_enum_variant, reason = "one at a time")]
pub enum News {
    /// How the link is now.
    Link(LinkIs),
    /// [`Session::views`] are others now.
    Views(Seen),
    /// The user has to agree first. The question is a row of the view `confirmations`.
    Asks { id: RequestId, ask: AskId },
    /// This command is over.
    Ended { id: RequestId, end: End },
    /// Of a terminal that is attached.
    Terminal(TabId, InTerminal),
    /// `doc.patch`, `doc.anew` or `doc.syntax`, in their order, and never before the answer that opened the document. They end with
    /// the link: once it is live again, open each document anew.
    Doc(CoreMessage),
    /// The core asks for something: [`Session::answer`] it.
    Call(Called),
    /// Forget the previous package immediately, even if its replacement never finishes.
    PluginGone(PluginId),
    /// A placement change may stream the very same package. Compare the header
    /// against what is running, never use it to start a pane.
    PluginRefresh(PluginBundle),
    /// Every file is complete, verified and from this link.
    Plugin(ModCode),
    /// `app.env`, `app.said`, `app.link` or `toast`.
    Says(CoreMessage),
}
/// What of the views is another.
#[derive(Debug)]
pub enum Seen {
    /// They came whole. Everything can be.
    All,
    /// This moved, since the news before.
    Moved(Box<ViewsDelta>),
}
#[derive(Debug, Clone, PartialEq)]
pub enum LinkIs {
    /// There was none yet, since `start`.
    Starting,
    /// The views are those of now, and commands go out.
    Live,
    /// It comes back by itself.
    Lost(String),
    /// It doesn't, until `start`.
    Ended(Over),
}
#[derive(Debug, Clone, PartialEq)]
pub enum Over {
    /// The core lets this window in no more. By its code: `already_exists`: a newer window is there. `client_outdated` and
    /// `core_outdated`: one of the two is too old for the other. `window_too_old`: a newer one was used here. These three end no
    /// request: after `start` the core is asked what became of them.
    Refused(Refusal),
    /// The core has ended on purpose, and the window ends, too.
    Closed(Line),
    /// There is no core, or it is lost again and again. This is what went wrong last.
    GaveUp(String),
}
impl fmt::Display for Over {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Refused(refusal) => f.write_str(refusal.message()),
            Self::Closed(why) => write!(f, "{why}"),
            Self::GaveUp(why) => f.write_str(why),
        }
    }
}

/// Something that the core asks of the window. It waits for the answer, however late that comes.
#[derive(Debug)]
#[must_use = "the core waits for its answer"]
pub struct Called {
    pub what: CallWhat,
    call: Count,
    link: u64,
}
/// What the window tells of the pages and apps that live in it.
#[derive(Debug, Clone)]
#[allow(clippy::large_enum_variant, reason = "one at a time")]
pub enum Tell {
    Report(TabReportMessage),
    AppStarts(AppStarts),
    App(ToApp),
}

#[derive(Debug, Clone, Copy, PartialEq)]
enum Stage {
    /// No link, or it waits for a core.
    Down,
    /// The hello is on its way.
    Hello,
    /// Welcomed. The views aren't whole yet, or it isn't known what became of each request.
    Welcomed,
    Live,
}

/// See the head of this crate.
pub struct Session {
    door: Arc<Door>,
    wake: Wake,
    link: Option<Link>,
    /// Which link it is: it goes up with each.
    no: u64,
    stage: Stage,
    is: LinkIs,
    redial: Redial,
    /// Since there was a core on this link.
    since: Option<Instant>,
    /// The core didn't know the token that this window read. It can have been the one of the core before.
    was_unknown: bool,
    /// The core said that it ends.
    closing: Option<Line>,
    /// The number of the ping that has no pong yet, and whether anything came since the last look.
    ping: Option<u64>,
    has_heard: bool,

    welcome: Option<Welcome>,
    replica: Replica,
    has_views: bool,
    /// They came whole on this link.
    is_whole: bool,
    /// They come in pieces now.
    large: Option<(ViewRev, Channel, Incoming)>,
    packages: BTreeMap<PluginId, Package>,
    requests: Requests,
    terminals: Terminals,
    panes: Option<Panes>,
    facts: Option<Facts>,
    ready: VecDeque<News>,
    /// What came of documents while an answer waits that may have opened one.
    later: Vec<CoreMessage>,
}

impl Session {
    /// `wake`: when `news` may have something. From any thread, also from within a call here: it only passes that on.
    pub fn new(door: Door, wake: impl Fn() + Send + Sync + 'static) -> Self {
        Self {
            wake: Arc::new(wake),
            link: None,
            no: 0,
            stage: Stage::Down,
            redial: Redial::new(&door.waits),
            door: Arc::new(door),
            is: LinkIs::Starting,
            since: None,
            was_unknown: false,
            closing: None,
            ping: None,
            has_heard: false,
            welcome: None,
            replica: Replica::default(),
            has_views: false,
            is_whole: false,
            large: None,
            packages: BTreeMap::new(),
            requests: Requests::new(),
            terminals: Terminals::default(),
            panes: None,
            facts: None,
            ready: VecDeque::new(),
            later: vec![],
        }
    }

    // ---- for the owner

    /// Dials: at first, and when the user says try again. With a link that is there it does nothing.
    pub fn start(&mut self) {
        if self.link.is_none() {
            (self.is, self.closing, self.was_unknown, self.redial) = (LinkIs::Starting, None, false, Redial::new(&self.door.waits));
            self.dial(Duration::ZERO);
        }
    }
    /// The next news. `None`: `wake` says when there is more.
    pub fn news(&mut self) -> Option<News> {
        // (whoever asks for the next has dealt with the last)
        if let Some(link) = &self.link {
            self.terminals.gives_back(link, false);
        }
        loop {
            if let Some(news) = self.ready.pop_front() {
                return Some(news);
            }
            if let Some(came) = self.link.as_ref().and_then(Link::take) {
                self.has_heard = true;
                if let Err(why) = self.comes(came) {
                    self.lost(format!("Deckhand's core sent {why}"), false);
                }
            } else if self.link.as_ref().is_some_and(Link::is_due) {
                self.is_late();
            } else {
                if let Some(link) = &self.link {
                    self.terminals.gives_back(link, true);
                }
                return None;
            }
        }
    }
    pub fn link(&self) -> &LinkIs {
        &self.is
    }
    /// Which core it is, and which commands it takes: as of the last link.
    pub fn welcome(&self) -> Option<&Welcome> {
        self.welcome.as_ref()
    }
    /// The last whole ones. They are those of now only while the link is live. `None`: nobody knows what there is. That isn't
    /// *nothing*.
    pub fn views(&self) -> Option<&Views> {
        self.has_views.then(|| self.replica.views())
    }

    /// Runs a command as the user. How it ended, the news says, also if it wasn't sent at all.
    pub fn ask(&mut self, command: impl Into<Command>) -> RequestId {
        let id = self.requests.next();
        let asked = match &self.link {
            Some(link) if self.stage == Stage::Live => self.requests.ask(link, id, command.into()),
            _ => Err(WhyNot::Offline),
        };
        if let Err(why) = asked {
            self.ready.push_back(News::Ended { id, end: End::NotRun(why) });
            (self.wake)();
        }
        id
    }
    /// If the link that the core asked on is gone, nobody waits for it any more.
    pub fn answer(&mut self, called: Called, answer: Final) {
        if called.link == self.no
            && let Some(link) = &self.link
        {
            says(link, &ClientMessage::Answer(Answer { call: called.call, answer }));
        }
    }
    /// The size of every pane. Say it whenever one changes, with a link or without: each new link is told the last of them, before
    /// anything that could start a program.
    pub fn panes(&mut self, panes: Panes) {
        self.says_welcomed(&ClientMessage::Panes(panes.clone()));
        self.panes = Some(panes);
    }
    /// The same for what the window knows of itself.
    pub fn facts(&mut self, facts: Facts) {
        self.says_welcomed(&ClientMessage::Facts(facts.clone()));
        self.facts = Some(facts);
    }
    /// `false`: no link is live, and nothing was told. Whoever has something to tell on each link does it when that is live.
    pub fn tell(&mut self, what: Tell) -> bool {
        self.says_live(&match what {
            Tell::Report(it) => ClientMessage::TabReport(it),
            Tell::AppStarts(it) => ClientMessage::AppStarts(it),
            Tell::App(it) => ClientMessage::AppLine(it),
        })
    }

    /// Shows the terminal of this tab from now on, on this link and all later ones. Once more, and the core looks anew.
    pub fn attach(&mut self, tab: TabId) {
        let link = self.link.as_ref().filter(|_| self.stage == Stage::Live);
        self.terminals.attach(link, tab);
    }
    /// It is shown no more, and forgotten.
    pub fn detach(&mut self, tab: TabId) {
        let link = self.link.as_ref().filter(|_| self.stage == Stage::Live);
        self.ready.extend(self.terminals.detach(link, tab));
        (self.wake)();
    }
    /// What the user typed there or, `by_itself`, what the terminal says: the mouse, a wheel that turns into arrow keys. `false`:
    /// nothing is taken there now, and none of this ever will be.
    #[must_use = "what isn't taken is lost"]
    pub fn types(&mut self, tab: &TabId, by_itself: bool, bytes: &[u8]) -> bool {
        self.link.as_ref().is_some_and(|link| self.terminals.types(link, tab, by_itself, bytes))
    }
    /// How large the place for it is on the screen. How large it is itself, only the core says.
    pub fn fits(&mut self, tab: &TabId, grid: Grid) {
        self.terminals.fits(self.link.as_ref(), tab, grid);
    }
    pub fn focus(&mut self, tab: &TabId, gained: bool) {
        self.terminals.focus(self.link.as_ref(), tab, gained);
    }

    // ---- links

    fn live(&self) -> Option<&Link> {
        self.link.as_ref().filter(|_| self.stage == Stage::Live)
    }
    fn says_live(&self, message: &ClientMessage) -> bool {
        self.live().map(|link| says(link, message)).is_some()
    }
    /// Also before the views are here: what goes out once they are could start a program.
    fn says_welcomed(&self, message: &ClientMessage) {
        self.link.iter().filter(|_| matches!(self.stage, Stage::Welcomed | Stage::Live)).for_each(|link| says(link, message));
    }
    fn dial(&mut self, after: Duration) {
        self.no += 1;
        match Link::dial(self.door.clone(), self.requests.in_hello(), after, self.wake.clone()) {
            Ok(link) => self.link = Some(link),
            Err(e) => self.ends(Over::GaveUp(format!("this program can't open a link: {e}"))),
        }
    }
    fn is(&mut self, is: LinkIs) {
        if self.is != is {
            self.is = is.clone();
            self.ready.push_back(News::Link(is));
        }
    }
    /// Everything that was only of this link goes with it.
    fn drops(&mut self) {
        (self.link, self.stage, self.ping, self.large, self.is_whole) = (None, Stage::Down, None, None, false);
        self.packages.clear();
        self.later.clear();
        self.requests.lost();
        self.terminals.lost();
    }
    fn lost(&mut self, why: String, never: bool) {
        let took = self.since.take().map_or(Duration::ZERO, |since| since.elapsed());
        self.drops();
        if let Some(why) = self.closing.take() {
            return self.ends(Over::Closed(why));
        }
        let Some(wait) = self.redial.next(Instant::now(), took).filter(|_| !never) else { return self.ends(Over::GaveUp(why)) };
        if self.is != LinkIs::Starting {
            self.is(LinkIs::Lost(why));
        }
        self.dial(wait);
    }
    fn ends(&mut self, over: Over) {
        self.drops();
        self.ready.extend(self.terminals.gives_up());
        // (another build can still ask what became of them)
        if !matches!(&over, Over::Refused(it) if is_of_build(it.code())) {
            self.ready.extend(self.requests.gives_up());
        }
        self.is(LinkIs::Ended(over));
    }
    /// The core's last word. It ends the link, and not what was asked.
    fn refused(&mut self, refusal: Refusal) {
        use ErrorCode as E;
        let was_unknown = mem::replace(&mut self.was_unknown, refusal.code() == E::UnknownToken);
        match refusal.code() {
            E::UnknownToken if !was_unknown => self.lost(refusal.message().into(), false),
            E::UnknownToken | E::SwitchedOff | E::NotAccepting | E::NotDeckhand | E::BadMessage | E::HelloFirst | E::TooLarge | E::AlreadyExists => self.ends(Over::Refused(refusal)),
            code if is_of_build(code) => self.ends(Over::Refused(refusal)),
            _ => self.lost(refusal.message().into(), false),
        }
    }
    /// The time is up that was given last.
    fn is_late(&mut self) {
        let is_quiet = !mem::take(&mut self.has_heard);
        match self.stage {
            Stage::Down => {}
            Stage::Hello => self.lost("Deckhand's core didn't answer in time".into(), false),
            Stage::Welcomed => self.lost("Deckhand's core didn't show in time what there is".into(), false),
            Stage::Live if self.ping.is_some() => self.lost("Deckhand's core isn't answering".into(), false),
            Stage::Live if is_quiet || self.requests.is_waiting() => {
                let n = self.requests.mark();
                self.ping = Some(n);
                self.says_live(&ClientMessage::Ping(Ping { n: Count::new(n).unwrap_or(Count::MAX) }));
                self.wakes_in(self.door.waits.pong);
            }
            Stage::Live => self.wakes_in(self.door.waits.quiet),
        }
    }
    fn wakes_in(&self, time: Duration) {
        if let Some(link) = &self.link {
            link.wakes_at(Instant::now() + time);
        }
    }

    // ---- what comes

    fn comes(&mut self, came: Came) -> Result<(), Nonsense> {
        let is_welcomed = matches!(self.stage, Stage::Welcomed | Stage::Live);
        match came {
            Came::Connected => {
                (self.stage, self.since) = (Stage::Hello, Some(Instant::now()));
                self.wakes_in(self.door.waits.welcome);
            }
            Came::Ended { why, never } => self.lost(why, never),
            Came::Message(message) => match *message {
                FromCore::Skip => {}
                FromCore::Message(CoreMessage::Refused(it)) => self.refused(it.refusal),
                FromCore::Message(CoreMessage::Welcome(it)) if self.stage == Stage::Hello => self.welcomed(it)?,
                FromCore::Message(it) if is_welcomed => self.message(it)?,
                FromCore::Answer(it) if is_welcomed => self.replies(it),
                _ => return Err("something before its welcome"),
            },
            Came::Frame(channel, piece) if is_welcomed => self.piece(channel, piece)?,
            Came::Frame(..) => return Err("something before its welcome"),
        }
        Ok(())
    }
    fn welcomed(&mut self, welcome: Welcome) -> Result<(), Nonsense> {
        if !(PROTOCOL.accepts..=PROTOCOL.speaks).contains(&welcome.protocol) || !matches!(welcome.caller, Caller::UserHere {}) {
            return Err("a welcome that isn't for this window");
        }
        let link = self.link.as_ref().expect("it came over one");
        says(link, &ClientMessage::ViewSubscribe(ViewSubscribe { views: all_views() }));
        // (before anything that is sent again: it could start a program)
        self.panes.iter().for_each(|panes| says(link, &ClientMessage::Panes(panes.clone())));
        self.facts.iter().for_each(|facts| says(link, &ClientMessage::Facts(facts.clone())));
        self.requests.welcome(link, &welcome);
        (self.stage, self.welcome, self.was_unknown) = (Stage::Welcomed, Some(welcome), false);
        self.wakes_in(self.door.waits.live);
        Ok(())
    }
    fn message(&mut self, message: CoreMessage) -> Result<(), Nonsense> {
        let link = self.link.as_ref().expect("it came over one");
        match message {
            CoreMessage::Result(it) => self.requests.result(link, it)?,
            CoreMessage::Finished(it) => self.requests.finished(link, it)?,
            CoreMessage::ViewFull(it) => {
                self.replica.full(it);
                self.is_seen(Seen::All);
            }
            CoreMessage::ViewLarge(ViewLarge { at, views }) => {
                let channel = views.channel;
                self.large = Some((at, channel, Incoming::new(views, VIEWS_BYTES_MAX).map_err(|_| "more views than there can be")?));
            }
            CoreMessage::ViewDelta(it) => self.moved(it)?,
            CoreMessage::DocPatch(_) | CoreMessage::DocAnew(_) | CoreMessage::DocSyntax(_) => {
                if self.later.len() >= LATER_MAX {
                    return Err("too much about its documents, and not what it was asked");
                }
                self.later.push(message);
            }
            CoreMessage::TerminalAttached(it) => self.ready.extend(self.terminals.attached(link, it)?),
            CoreMessage::TerminalGone(it) => self.ready.extend(self.terminals.gone(it)),
            CoreMessage::Call(Call { call, what }) => {
                if let CallWhat::CloseWindow(it) = &what {
                    self.closing = Some(it.why.clone());
                }
                if what.is_for_window() {
                    self.ready.push_back(News::Call(Called { what, call, link: self.no }));
                } else {
                    self.replies(Answer { call, answer: Refusal::new(ErrorCode::Unsupported, "Deckhand's window can't do that.").into() });
                }
            }
            CoreMessage::Pong(it) => {
                if !self.requests.proves(it.n.get()) {
                    return Err("no answer to something that it was asked");
                }
                if self.ping.is_some_and(|ping| ping <= it.n.get()) {
                    self.ping = None;
                    self.wakes_in(self.door.waits.quiet);
                }
            }
            CoreMessage::PluginBundles(it) => self.bundles(it),
            CoreMessage::AppEnv(_) | CoreMessage::AppSaid(_) | CoreMessage::AppLink(_) | CoreMessage::Toast(_) => self.ready.push_back(News::Says(message)),
            CoreMessage::Welcome(_) => return Err("a second welcome"),
            CoreMessage::Refused(_) => unreachable!("it was looked at before"),
            // (nobody asked for them)
            CoreMessage::Event(_) | CoreMessage::Missed(_) | CoreMessage::News(_) => {}
        }
        self.settles();
        Ok(())
    }
    fn replies(&self, answer: Answer) {
        self.link.as_ref().inspect(|link| says(link, &ClientMessage::Answer(answer)));
    }
    fn bundles(&mut self, changes: PluginBundles) {
        for id in changes.removed {
            self.packages.remove(&id);
            self.ready.push_back(News::PluginGone(id));
        }
        let mut seen = BTreeSet::new();
        for mut bundle in changes.plugins {
            let id = bundle.plugin.clone();
            self.packages.remove(&id);
            // A header can overtake the final pieces of a large view. Its files cannot.
            if !seen.insert(id.clone()) || self.packages.len() >= PACKAGES_IN_FLIGHT || (self.large.is_none() && (!self.is_whole || !plugin_is_live(&bundle, self.replica.views()))) {
                self.ready.push_back(News::PluginGone(id));
                continue;
            }
            if self.large.is_none() {
                retain_selected(&mut bundle, self.replica.views());
            }
            let Some(package) = Package::new(bundle).filter(|p| !self.packages.values().any(|other| p.waiting.keys().any(|c| other.waiting.contains_key(c)))) else {
                self.ready.push_back(News::PluginGone(id));
                continue;
            };
            self.ready.push_back(if package.placement() { News::PluginRefresh(package.one.bundle.clone()) } else { News::PluginGone(id.clone()) });
            self.packages.insert(id, package);
        }
    }
    fn piece(&mut self, channel: Channel, piece: Piece) -> Result<(), Nonsense> {
        if self.large.as_ref().is_some_and(|it| it.1 == channel) {
            self.of_views(piece)?;
        } else if !self.requests.piece(channel, &piece) {
            if let Some((id, package)) = self.packages.iter_mut().find(|(_, p)| p.waiting.contains_key(&channel)) {
                if package.piece(channel, piece).is_none() {
                    if package.placement() {
                        self.ready.push_back(News::PluginGone(id.clone()));
                    }
                    let id = id.clone();
                    self.packages.remove(&id);
                }
            } else {
                self.ready.extend(self.terminals.piece(channel, piece)?);
            }
        }
        self.settles();
        Ok(())
    }
    fn of_views(&mut self, piece: Piece) -> Result<(), Nonsense> {
        const BAD: Nonsense = "views that aren't those that it announced";
        let (at, _, views) = self.large.as_mut().expect("whoever asks has looked");
        match piece {
            Piece::Data { offset, bytes } => views.piece(offset, &bytes).map_err(|_| BAD),
            _ => {
                let at = *at;
                let (_, _, views) = self.large.take().expect("just seen");
                self.replica.large(at, &views.done().map_err(|_| BAD)?).map_err(|_| BAD)?;
                self.is_seen(Seen::All);
                Ok(())
            }
        }
    }
    fn moved(&mut self, delta: ViewDelta) -> Result<(), Nonsense> {
        const BAD: Nonsense = "a change of views that this window doesn't have";
        if !self.is_whole {
            return Err(BAD);
        }
        let moved = Box::new(delta.moved.clone());
        if self.replica.delta(delta).is_err() {
            self.has_views = false; // (it holds nothing after that)
            return Err(BAD);
        }
        self.is_seen(Seen::Moved(moved));
        Ok(())
    }
    fn is_seen(&mut self, seen: Seen) {
        (self.is_whole, self.has_views) = (true, true);
        self.packages.retain(|_, p| {
            retain_selected(&mut p.one.bundle, self.replica.views());
            plugin_is_live(&p.one.bundle, self.replica.views())
        });
        self.ready.push_back(News::Views(seen));
    }

    /// What the owner can be told by now.
    fn settles(&mut self) {
        let (is_whole, replica) = (self.is_whole, &self.replica);
        self.ready.extend(self.requests.ready(|needs| is_whole && needs.is_none_or(|needs| replica.covers(needs))));
        if !self.requests.holds_one() {
            self.ready.extend(self.later.drain(..).map(News::Doc));
        }
        if self.stage == Stage::Welcomed && self.is_whole && !self.requests.is_in_doubt() {
            self.stage = Stage::Live;
            self.redial.works();
            self.is(LinkIs::Live);
            self.terminals.attach_all(self.link.as_ref().expect("it is live"));
            self.wakes_in(self.door.waits.quiet);
        }
        if self.stage == Stage::Live && self.large.is_none() {
            for (_, package) in self.packages.extract_if(.., |_, p| p.waiting.is_empty()) {
                if plugin_is_live(&package.one.bundle, self.replica.views()) {
                    self.ready.push_back(News::Plugin(package.one));
                }
            }
        }
    }
}

pub fn says(link: &Link, message: &ClientMessage) {
    link.send(&Frame::Message(&write(message)));
}
/// One of the two programs is too old: another build comes.
fn is_of_build(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::ClientOutdated | ErrorCode::CoreOutdated | ErrorCode::WindowTooOld)
}
fn all_views() -> Vec<Selector> {
    struct All(Vec<Selector>);
    impl EachView for All {
        fn visit<T: deckhand_protocol::command::Wire>(&mut self, view: ViewName) {
            self.0.push(Selector::View(OneView { view }));
        }
    }
    let mut all = All(vec![]);
    each_view(&mut all);
    all.0
}
