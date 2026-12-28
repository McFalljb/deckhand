//! What a start of an agent is, from the wish to the program that runs, and what becomes of both afterwards.
//!
//! **Who may write into a conversation `harness` decides, and nothing here.** Here is whose start it is, and what the user reads.
//!
//! **A start that somebody asked for is their request's own, step by step** (`LaidOut`, `Theirs`, `Began`), so the engine asks before each
//! whether they may still have it. One that nobody waits for goes `ByItself`: for a row in `later`, which knows who wanted it and is judged
//! by that, or with a new core for what the user looks at. Both do the same, and end in one of two ways: `began`, or `fails`.
//!
//! `Sessions::going` has the number of the start that is at it, from the first moment of its tab until the holder is told. **Whatever takes
//! that away ends the start** (`drops`): a late look finds another number, or none. What the agent was is asked anew in each step
//! (`Start::wish`), and until its next program runs its tab shows the last one's screen (`Its::next`).
//!
//! Of one that works for another agent all of that is the same. It has no tab, and so no pane, no size and nobody who types.
//!
//! (A script's token that is taken back isn't noticed by a row: `Caller::Script` doesn't say which one it had.)

use std::{fmt, time::Duration};

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::ActivityState,
    agent::Fact,
    authority::{Verdict, decide},
    caller::{Caller, Placement},
    command::{
        CommandName, Wire,
        agents::AgentStarted,
        desk::{Done, SessionReply, StartSize},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, PaneId, ProjectId, SessionId, TabId},
    message::{Happened, SessionOpened},
    text::{HarnessId, Line, Text},
};

use super::{
    Change, Closes, Sessions, Side, Viewer,
    again::{self, Later},
    agents::{self, is_atlas, its, tab_of},
    change, checkout, children,
    delivery::{self, Agent, AgentLaunch, Queue},
    shown,
};
use crate::{
    activity,
    engine::{Cx, GivenUp, LinkId, Outcome, Step, Unasked, UnitNo, on, tokens::Given},
    harness::{self, Begun, Chosen, Looks, Profile, Saw, Talk, Wish},
    launch::{self, How, Launches, MayRun, Owner},
    library,
    model::{
        self, Model,
        place::{Place, Words},
    },
    policy::{self, StartedBy},
    terminal::{self, Terminals},
    views::See,
    workspace,
};

/// How long a start waits for the pane that comes with its tab.
const LAID_OUT_WAIT: Duration = Duration::from_secs(2);

/// Somebody has an agent start.
#[derive(Clone, PartialEq)]
pub(super) struct Start {
    /// `None`: it works for another agent.
    pub tab: Option<TabId>,
    pub agent: AgentId,
    /// Which one it is: the unit that wanted it. That of a row has the row's own (`Later::made`).
    pub no: UnitNo,
    /// Who wants it. The core, if nobody does.
    pub by: Caller,
    /// Of one that begins: all but its place. `None`: it goes on as what it was.
    pub new: Option<Box<Wish>>,
    pub prompt: Option<Text>,
    pub model: Option<Line>,
    pub size: Option<StartSize>,
    pub pick_model: bool,
    /// It does what it was started for once more, in a new conversation.
    pub anew: bool,
    /// What was looked for had become something else once already.
    pub again: bool,
}
/// (Without its prompt: this ends in logs.)
impl fmt::Debug for Start {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Start({} in {:?}, {:?})", self.agent, self.tab, self.no)
    }
}

/// A wish for an agent that says nothing more. Its place and its size `Start::wish` adds.
pub(super) fn plain(owner: Owner, agent: AgentId, harness: HarnessId, by: StartedBy, (folder, project): (Place, Option<ProjectId>)) -> Wish {
    let (session, title, chosen, picked, prompt, size, warned, tools, by_hand, gives_flags, unwatched, anew) = Default::default();
    let (placement, talk, use_default_for_now) = (Placement::Host, Talk::New, false);
    Wish {
        agent,
        owner,
        session,
        harness,
        by,
        by_hand,
        gives_flags,
        unwatched,
        use_default_for_now,
        warned,
        project,
        folder,
        placement,
        title,
        talk,
        atlas: None,
        anew,
        chosen,
        picked,
        prompt,
        tools,
        size,
    }
}
/// **A prompt for an agent that goes on is a message to it,** from everybody but the user. So whatever refuses that refuses this: that
/// the user muted it, that it is Atlas on Strict, or that a plugin wasn't approved for it. (What the user is asked, the row of
/// `agent.resume` says.)
pub(super) fn may_tell(model: &Model, by: &Caller, agent: AgentId) -> Result<(), Refusal> {
    if by.is_user() {
        return Ok(());
    }
    let about = activity::target(&See { model, who: by, client: None }, agent);
    if let Verdict::Refuse(why) = decide(by.asker(&Given(model)), CommandName::AgentSend, &about) { Err(why) } else { Ok(()) }
}

impl Start {
    pub fn on(cx: &Cx<'_>, agent: AgentId) -> Self {
        let (new, prompt, model, size) = Default::default();
        Self { tab: tab_of(cx.model, agent), agent, no: cx.unit(), by: cx.caller.clone(), new, prompt, model, size, pick_model: false, anew: false, again: false }
    }
    /// The wish that it is for, if that had to wait.
    fn row<'a>(&self, model: &'a Model) -> Option<&'a Later> {
        model[Sessions].later.get(&self.agent).filter(|row| row.made == self.no)
    }
    /// What it comes to now, with what its profile says by now. Flags that weaken it only the user has it given again.
    pub fn wish(&self, cx: &Cx<'_>) -> Result<Wish, Refusal> {
        let (sessions, row) = (&cx.model[Sessions], self.row(cx.model));
        if sessions.has_child(self.agent) && sessions.children.get(&self.agent).is_none() {
            return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand has written what this agent is for, and this one can't read it."));
        }
        let session = if let Some(tab) = self.tab { Some(sessions.tab(tab)?.session) } else { children::session_of(cx.model, self.agent) };
        let mut wish = if let Some(new) = &self.new {
            (**new).clone()
        } else {
            let its = harness::started(cx.model, self.agent).zip(policy::origin(cx.model, &self.agent));
            let (its, origin) = its.ok_or_else(|| Refusal::new(ErrorCode::Gone, "Nothing ever ran here that could go on. Start another agent."))?;
            let or_new = agents::its_of(cx.model, self.agent).is_some_and(|its| !its.talked);
            let talk = its.conversation.clone().filter(|_| !self.anew).map_or(Talk::New, |conversation| Talk::GoesOn { conversation, began: None, or_new });
            let is_told = children::is_told(cx.model, self, or_new || talk == Talk::New);
            let anew = is_told.is_some() && talk == Talk::New;
            let (prompt, first_model) = is_told.map_or_else(|| (self.prompt.clone(), None), |(prompt, model)| (Some(prompt), model));
            let model = self.model.clone().or(if self.anew { first_model } else { its.chosen.model.clone() });
            let chosen = Chosen { model, ..its.chosen.clone() };
            let (by_hand, unwatched, owner) = (self.by.is_user() && row.is_none(), !self.by.is_user(), self.tab.map_or(Owner::Agent(self.agent), Owner::Tab));
            Wish { by_hand, unwatched, talk, anew, chosen, prompt, ..plain(owner, self.agent, its.harness.clone(), origin.by.clone(), (its.folder.clone(), origin.project)) }
        };
        (wish.session, wish.warned) = (session, row.map_or(vec![], |row| row.warned.clone()));
        wish.size = self.starts_with(cx)?.map(|it| it.size);
        let starters = || {
            let StartedBy::Agent { agent, .. } = &wish.by else { return None };
            activity::harness_of(cx.model, *agent).filter(|(harness, _)| *harness == wish.harness).and_then(|_| activity::runs_on(cx.model, *agent))
        };
        let runs_on = wish.chosen.model.clone().filter(|name| !name.as_str().eq_ignore_ascii_case("inherit")).or_else(starters);
        let its = wish.chosen.profile.as_ref().map(|role| library::profile(cx.model, &wish.harness, wish.project, runs_on.as_ref(), role)).transpose()?;
        harness::with_its_profile(cx.model, wish, its.as_ref().map(|its| Profile { role: &its.role, builtin: its.builtin, fields: &its.fields }))
    }
    fn starts_with(&self, cx: &Cx<'_>) -> Result<Option<terminal::StartsWith>, Refusal> {
        let (Some(tab), sessions) = (self.tab, &cx.model[Sessions]) else { return Ok(None) };
        let said = if let Some(StartSize::Pane(grid)) = self.size { Some(grid) } else { None };
        let pane = sessions.layout(sessions.tab(tab)?.session)?.pane_of(tab);
        Ok(Some(terminal::size_for(cx.model, cx.link(), said, pane, None)))
    }
    /// With all doubts that whoever asked has agreed to: **only in their own command and its steps,** where the engine has just compared
    /// those with what they read.
    fn agreed(&self, cx: &Cx<'_>) -> Result<Wish, Refusal> {
        let wish = self.wish(cx)?;
        Ok(Wish { warned: harness::agreed(cx.model, &wish), ..wish })
    }
    /// The request waits until it runs. Its program is looked for, if nothing speaks against it already.
    pub fn for_them(self, cx: &mut Cx<'_>) -> Outcome<AgentStarted> {
        self.for_reply(cx)
    }
    /// The same, answering with `SessionReply` and emitting `Happened::SessionOpened`.
    pub fn for_session(self, cx: &mut Cx<'_>) -> Outcome<SessionReply> {
        self.for_reply(cx)
    }
    fn for_reply<R: StartedReply>(self, cx: &mut Cx<'_>) -> Outcome<R> {
        children::has_room(cx, self.agent)?;
        let looks = harness::looks(cx, &self.agreed(cx)?)?;
        cx.model[Sessions].going.insert(self.agent, self.no);
        match cx.link().zip(self.tab).filter(|_| self.size == Some(StartSize::NotLaidOut)) {
            Some((link, tab)) if !shows(cx.model, link, tab) => cx.wait(on::end_of(&the_pane_of(tab), LAID_OUT_WAIT), LaidOut::<R>(self, tab, link, Box::new(looks), std::marker::PhantomData)),
            _ => match looks.before_start(cx)? {
                Some(on) => cx.wait(on, ReadyFor::<R>(self, Box::new(looks), std::marker::PhantomData)),
                None => cx.wait(on::work(looks), Theirs::<R>(self, std::marker::PhantomData)),
            },
        }
    }
    /// The same where nobody waits for it. An error: it has failed already, and that is said.
    pub fn by_itself(self, cx: &mut Cx<'_>) -> Result<(), Refusal> {
        cx.model[Sessions].going.insert(self.agent, self.no);
        let looks = self.wish(cx).and_then(|wish| harness::looks(cx, &wish));
        looks
            .and_then(|looks| match looks.before_start(cx)? {
                Some(on) => cx.begin(on, ReadyAlone(self.clone(), Box::new(looks))),
                None => cx.begin(on::work(looks), ByItself(self.clone())),
            })
            .inspect_err(|why| self.fails(cx, why))
    }
    fn is_on(&self, model: &Model) -> Result<(), Refusal> {
        if model[Sessions].going.get(&self.agent) == Some(&self.no) { Ok(()) } else { Err(cancelled()) }
    }
    /// What was looked for is another one by now, so it looks again. Once.
    fn once_more(self, why: Refusal) -> Result<Self, Refusal> {
        if why.code() == ErrorCode::Stale && !self.again { Ok(Self { again: true, ..self }) } else { Err(why) }
    }
    /// It may, just now: nobody else writes where it is to. Then its last program ends, or its next one begins.
    fn may(&self, cx: &Cx<'_>, wish: &Wish, saw: &Saw) -> Result<(), Refusal> {
        if let Talk::GoesOn { conversation, .. } = &wish.talk
            && let Some(found) = saw.conversation.as_ref().and_then(|it| it.them.first())
            && let Some(file) = &found.file
        {
            let saved = cx.model[Sessions].chats.get(conversation);
            let matches = |chat: &super::history::Chat| {
                chat.harness == wish.harness
                    && (self.new.is_none() && !chat.verified() || chat.file.as_ref() == Some(file))
                    && chat.folder == wish.folder
                    && chat.account.as_ref().is_some_and(|it| it.folder == *saw.looked.home())
                    && (self.new.is_none() || chat.verified() && !chat.gone)
            };
            if found.folder.as_ref() != Some(&wish.folder) || saved.is_some_and(|chat| !matches(chat)) {
                return Err(Refusal::new(ErrorCode::Gone, "The transcript, its account or its project changed. Refresh history."));
            }
        }
        if self.new.is_some()
            && let Talk::GoesOn { conversation, .. } = &wish.talk
        {
            let chat = super::history::find(&cx.see(), conversation)?;
            let project_changed = super::agents::history_project(cx.model, chat, wish.project).ok() != Some(wish.project);
            let changed = chat.folder(cx.model) != &wish.folder || chat.harness != wish.harness || project_changed;
            let different =
                saw.conversation.as_ref().is_some_and(|found| found.them.iter().any(|it| it.conversation != *conversation || it.folder.as_ref().is_some_and(|folder| *folder != wish.folder)));
            let another_account = chat.account.as_ref().is_some_and(|account| account.folder != *saw.looked.home()) || chat.account.is_none() && wish.chosen.account.is_some();
            if chat.gone || changed || different || another_account {
                return Err(Refusal::new(ErrorCode::Stale, "The conversation moved while it was being opened."));
            }
        }
        checkout::is_free(cx, wish, &saw.works_in)
    }
    /// The holder is told to start it.
    fn began(&self, cx: &mut Cx<'_>, wish: &Wish, begun: &Begun) {
        children::began(cx, wish);
        if self.pick_model {
            let until = cx.now().mono.after(Duration::from_secs(15));
            cx.model[Sessions].pickers.insert(self.agent, Picker { child: begun.child, until, state: Pick::WaitingForPi });
        }
        let sessions = &mut cx.model[Sessions];
        sessions.going.remove(&self.agent);
        sessions.later.remove(&self.agent);
        sessions.tries.remove(&self.agent);
        begun.prompt.iter().for_each(|prompt| _ = sessions.first.insert(self.agent, prompt.clone()));
        if begun.prompt.is_some() {
            harness::set_first_pending(cx, self.agent, true);
        }
        if let Some(tab) = self.tab {
            self.began_in(cx, tab, begun.child);
        }
    }
    fn began_in(&self, cx: &mut Cx<'_>, tab: TabId, child: ChildKey) {
        let with = self.starts_with(cx).ok().flatten();
        atlas_tab_began(cx, tab, child, with);
    }
    /// Nothing comes of it, and nothing waits for it any more. (Whoever took it away has seen to the rest.)
    fn fails(&self, cx: &mut Cx<'_>, why: &Refusal) {
        if self.is_on(cx.model).is_ok() {
            let harness = self.new.as_ref().map(|wish| &wish.harness).or(harness::started(cx.model, self.agent).map(|its| &its.harness)).cloned();
            harness.iter().for_each(|harness| harness::looks_again(cx, harness));
            cx.model[Sessions].going.remove(&self.agent);
            cx.model[Sessions].later.remove(&self.agent);
            fell(cx, self.agent, why);
        }
    }
}
pub(super) fn cancelled() -> Refusal {
    Refusal::new(ErrorCode::Cancelled, "It was ended before it ran.")
}
/// Nobody has it start any more, now or later, and whoever waits for that hears why at once.
pub(super) fn drops(cx: &mut Cx<'_>, agent: AgentId, why: &Refusal) {
    cx.end_with(why, |step: &ReadyFor<AgentStarted>| step.0.agent == agent);
    cx.end_with(why, |step: &ReadyFor<SessionReply>| step.0.agent == agent);
    cx.end_with(why, |step: &ReadyAlone| step.0.agent == agent);
    cx.end_with(why, |step: &LaidOut<AgentStarted>| step.0.agent == agent);
    cx.end_with(why, |step: &LaidOut<SessionReply>| step.0.agent == agent);
    cx.end_with(why, |step: &Theirs<AgentStarted>| step.0.agent == agent);
    cx.end_with(why, |step: &Theirs<SessionReply>| step.0.agent == agent);
    cx.end_with(why, |step: &ByItself| step.0.agent == agent);
    delivery::drops(cx, why, |step: &Theirs<AgentStarted>| step.0.agent == agent);
    delivery::drops(cx, why, |step: &Theirs<SessionReply>| step.0.agent == agent);
    delivery::drops(cx, why, |step: &ByItself| step.0.agent == agent);
    cx.end(&Err(why.clone()), |step: &Began<AgentStarted>| step.start.agent == agent);
    cx.end(&Err(why.clone()), |step: &Began<SessionReply>| step.start.agent == agent);
    cx.model[Sessions].going.remove(&agent);
    cx.model[Sessions].later.remove(&agent);
}
/// A start came to nothing: a tab in which nothing ever was goes with it (and a session that was only there for that: `change`), and so does
/// one that never got to work for anybody. **Nothing else changes:** whatever became of other tabs meanwhile stays.
pub(super) fn fell(cx: &mut Cx<'_>, agent: AgentId, why: &Refusal) {
    let Some(tab) = tab_of(cx.model, agent) else { return children::came_to_nothing(cx, agent) };
    let sessions = &cx.model[Sessions];
    let Ok(row) = sessions.tab(tab) else { return };
    let Some(its) = &row.agent else { return };
    let was_there = row.child.is_some() || its.next.is_some() || harness::started(cx.model, its.agent).is_some() || sessions.typed.get(&tab).is_some();
    let session = row.session;
    let closes = Closes { tabs: vec![tab], session: None, comments: None, after: cx.unit() };
    if was_there || change(cx, session, Change::Close(closes)).is_err() {
        cx.model[Sessions].why.insert(tab, Words::new(why.message()));
    }
}
/// From the first moment of its tab until its program runs, and from the end of its last one until the next.
pub(super) fn is_starting(model: &Model, agent: AgentId) -> bool {
    is_wanted(model, agent) || harness::begins(model, agent).is_some_and(|child| launch::may_run(model, child) == MayRun::Yes)
}
/// The same, and no holder was told to start it yet.
pub(super) fn is_wanted(model: &Model, agent: AgentId) -> bool {
    model[Sessions].going.get(&agent).is_some() || model[Sessions].later.get(&agent).is_some_and(Later::is_between)
}
/// Its program can run, or is on its way.
pub(super) fn is_at_it(model: &Model, agent: AgentId) -> Result<(), Refusal> {
    if is_starting(model, agent) {
        Err(Refusal::new(ErrorCode::Busy, "It is starting already."))
    } else if activity::is_ending(model, agent) {
        Err(Refusal::new(ErrorCode::StillRunning, "It is still ending: its last result is being written down. Try again in a moment."))
    } else if again::still_runs(model, agent) {
        Err(Refusal::new(ErrorCode::StillRunning, "It still runs. Send it a message with `agent.send`."))
    } else {
        Ok(())
    }
}

// ---- its steps

fn pane_of(model: &Model, tab: TabId) -> Option<PaneId> {
    model[Sessions].layout(model[Sessions].tab(tab).ok()?.session).ok()?.pane_of(tab)
}
fn shows(model: &Model, link: LinkId, tab: TabId) -> bool {
    pane_of(model, tab).is_some_and(|pane| model[Terminals].shows_pane(link, pane))
}
fn the_pane_of(tab: TabId) -> String {
    format!("the pane of {tab}")
}
pub(super) trait StartedReply: Wire + Queue + Sized + Clone + PartialEq + fmt::Debug + Send + Sync + 'static {
    fn from_started(cx: &mut Cx<'_>, started: AgentStarted) -> Result<Self, Refusal>;
}
impl StartedReply for AgentStarted {
    fn from_started(_: &mut Cx<'_>, started: AgentStarted) -> Result<Self, Refusal> {
        Ok(started)
    }
}
impl StartedReply for SessionReply {
    fn from_started(cx: &mut Cx<'_>, started: AgentStarted) -> Result<Self, Refusal> {
        let session = started.session.ok_or_else(|| Refusal::new(ErrorCode::Internal, "The started agent has no session."))?;
        let project = super::project_of(cx.model, session);
        let its = harness::started(cx.model, started.agent);
        cx.happened(Happened::SessionOpened(SessionOpened {
            session,
            project,
            harness: its.map(|it| it.harness.clone()),
            conversation: started.conversation.or_else(|| its.and_then(|it| it.conversation.clone())),
        }));
        Ok(SessionReply { session, tab: started.tab })
    }
}

/// The pane is laid out, or doesn't come. (That isn't a word that somebody gives, so a command line that is gone has it go on.)
#[derive(Debug, Clone, PartialEq)]
struct LaidOut<R>(Start, TabId, LinkId, Box<Looks>, std::marker::PhantomData<fn() -> R>);
impl<R: StartedReply> Step for LaidOut<R> {
    type Came = ();
    type Reply = R;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<R> {
        came.or_else(|why| if why.code() == ErrorCode::Timeout { Ok(()) } else { Err(why) })?;
        self.0.is_on(cx.model)?;
        let start = Start { size: None, ..self.0 };
        harness::looks(cx, &start.agreed(cx)?)?.same_account(&self.3)?;
        start.for_reply(cx)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        self.0.fails(cx, said);
    }
}
/// Recheck the wish, account and caller after the adapter becomes ready.
#[derive(Debug, Clone, PartialEq)]
struct ReadyFor<R>(Start, Box<Looks>, std::marker::PhantomData<fn() -> R>);
impl<R: StartedReply> Step for ReadyFor<R> {
    type Came = ();
    type Reply = R;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<R> {
        came?;
        self.0.is_on(cx.model)?;
        harness::looks(cx, &self.0.agreed(cx)?)?.same_account(&self.1)?;
        self.0.for_reply(cx)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        self.0.fails(cx, said);
    }
}
#[derive(Debug, Clone, PartialEq)]
struct ReadyAlone(Start, Box<Looks>);
impl Step for ReadyAlone {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        came?;
        self.0.is_on(cx.model)?;
        harness::looks(cx, &self.0.wish(cx)?)?.same_account(&self.1)?;
        self.0.by_itself(cx)?;
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        self.0.fails(cx, said);
    }
}
impl Unasked for ReadyAlone {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.is_on(cx.model).is_ok()
    }
}
/// A worker has looked for the program and the conversation, for whoever asked.
#[derive(Debug, Clone, PartialEq)]
struct Theirs<R>(Start, std::marker::PhantomData<fn() -> R>);
impl<R: StartedReply> Step for Theirs<R> {
    type Came = Saw;
    type Reply = R;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saw, Refusal>) -> Outcome<R> {
        let saw = came?;
        self.0.is_on(cx.model)?;
        let wish = self.0.agreed(cx)?;
        self.prepare(cx, &wish, saw)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        self.0.fails(cx, said);
    }
}
impl<R: StartedReply> Unasked for Theirs<R> {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.is_on(cx.model).is_ok()
    }
}
impl<R: StartedReply> Agent for Theirs<R> {
    fn lookup_failed(self, cx: &mut Cx<'_>, why: Refusal) -> Outcome<R> {
        self.0.once_more(why)?.for_reply(cx)
    }
    fn launch(self, cx: &mut Cx<'_>, launch: AgentLaunch) -> Outcome<R> {
        let Self(start, _) = self;
        let prepared = launch.prepared();
        start.is_on(cx.model)?;
        let wish = start.agreed(cx)?;
        let shares = checkout::shares(cx.model, &wish, &launch.saw.works_in);
        let begun = match start.may(cx, &wish, &launch.saw).and_then(|()| launch.start(cx, &wish, false)) {
            Ok(begun) => begun.expect("not a restart"),
            Err(why) if prepared => return Err(why),
            Err(why) => return Self(start, std::marker::PhantomData).lookup_failed(cx, why),
        };
        start.began(cx, &wish, &begun);
        if start.new.is_some()
            && matches!(wish.talk, Talk::GoesOn { .. })
            && let Some(request) = cx.request()
        {
            cx.model[Sessions].opening.insert(start.agent, request);
        }
        let warnings = begun.warnings.into_iter().chain(shares).collect();
        cx.wait(on::word(launch::WAIT), Began::<R> { start: Start { new: None, prompt: None, ..start }, child: begun.child, warnings, _reply: std::marker::PhantomData })
    }
}
/// The same where nobody waits. **A row is asked here, in the very unit that ends or starts something:** whether its agent does nothing,
/// so a turn that began meanwhile wins, and whether whoever wanted it still may.
#[derive(Debug, Clone, PartialEq)]
struct ByItself(Start);
impl ByItself {
    fn defers(&self, cx: &Cx<'_>) -> bool {
        let agent = self.0.agent;
        self.0.row(cx.model).is_some_and(|row| activity::is_ending(cx.model, agent) || !row.begun && !row.loses && !again::is_idle(cx.model, agent, cx.now().wall))
    }
    // Check both before library work and at handoff: a new turn wins at either boundary.
    fn ready(&self, cx: &mut Cx<'_>) -> Result<bool, Refusal> {
        let start = &self.0;
        start.is_on(cx.model)?;
        if self.defers(cx) {
            cx.model[Sessions].going.remove(&start.agent);
            return Ok(false);
        }
        if let Some(row) = start.row(cx.model) {
            again::may(cx.model, start.agent, row)?;
        }
        Ok(true)
    }
}
impl Step for ByItself {
    type Came = Saw;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Saw, Refusal>) -> Outcome<Done> {
        if !self.ready(cx)? {
            return Ok(Done {}.into());
        }
        let wish = self.0.wish(cx)?;
        self.prepare(cx, &wish, came?)
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        // A file worker can fail after the next turn has already begun.
        if self.0.is_on(cx.model).is_ok() && self.defers(cx) {
            cx.model[Sessions].going.remove(&self.0.agent);
        } else {
            self.0.fails(cx, said);
        }
    }
}
impl Agent for ByItself {
    fn lookup_failed(self, cx: &mut Cx<'_>, why: Refusal) -> Outcome<Done> {
        self.0.once_more(why)?.by_itself(cx)?;
        Ok(Done {}.into())
    }
    fn launch(self, cx: &mut Cx<'_>, launch: AgentLaunch) -> Outcome<Done> {
        if !self.ready(cx)? {
            return Ok(Done {}.into());
        }
        let Self(start) = self;
        let prepared = launch.prepared();
        let restart = start.row(cx.model).is_some_and(|row| !row.begun);
        let wish = start.wish(cx)?;
        let begun = start.may(cx, &wish, &launch.saw).and_then(|()| launch.start(cx, &wish, restart));
        match begun {
            Ok(Some(begun)) => start.began(cx, &wish, &begun),
            // Its last program ends first. From this unit on the row says so, and `again::due` goes on once that is gone, in whichever core.
            Ok(None) => {
                cx.model[Sessions].later.change(&start.agent).expect("only a row ends one").begun = true;
                cx.model[Sessions].going.remove(&start.agent);
            }
            Err(why) if prepared => return Err(why),
            Err(why) => return Self(start).lookup_failed(cx, why),
        }
        Ok(Done {}.into())
    }
}
impl Unasked for ByItself {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.is_on(cx.model).is_ok() && !self.defers(cx)
    }
}

/// The holder was told, and it runs, or surely doesn't. If nobody can tell yet, it is starting, and that is the answer.
#[derive(Debug, Clone, PartialEq)]
struct Began<R> {
    start: Start,
    child: ChildKey,
    warnings: Vec<Line>,
    _reply: std::marker::PhantomData<fn() -> R>,
}
impl<R: StartedReply> Step for Began<R> {
    type Came = Result<(), Refusal>;
    type Reply = R;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<R> {
        came.unwrap_or(Ok(()))?;
        cx.model[Sessions].opening.remove(&self.start.agent);
        let warnings = Some(self.warnings).filter(|all| !all.is_empty());
        let started = AgentStarted { warnings, already_running: None, ..is_there(cx, self.start.agent, true) };
        Ok(R::from_started(cx, started)?.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        cx.model[Sessions].opening.remove(&self.start.agent);
    }
}
/// Who waits to hear whether this program runs.
pub(super) fn asks_for(cx: &Cx<'_>, child: ChildKey) -> Option<Caller> {
    cx.waiting::<Began<AgentStarted>>()
        .find(|step| step.child == child)
        .map(|step| step.start.by.clone())
        .or_else(|| cx.waiting::<Began<SessionReply>>().find(|step| step.child == child).map(|step| step.start.by.clone()))
}
pub(super) fn is_there(cx: &Cx<'_>, agent: AgentId, runs: bool) -> AgentStarted {
    let (tab, session) = (tab_of(cx.model, agent), children::session_of(cx.model, agent));
    let conversation = harness::started(cx.model, agent).and_then(|its| its.conversation.clone());
    AgentStarted { agent, tab, session, conversation, already_running: Some(runs), warnings: None }
}

// ---- what happens to it

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Picker {
    child: ChildKey,
    until: Moment,
    state: Pick,
}
#[derive(Debug, Clone, Copy, PartialEq)]
enum Pick {
    WaitingForPi,
    Ready,
    WaitingForInput,
}
impl Picker {
    pub(super) fn next(self, now: Moment) -> Moment {
        if self.state == Pick::Ready { now } else { self.until }
    }
}

/// Input is an effect of its own turn, never of an owed report. A late report cannot type into another launch.
pub(super) fn pick_models(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let due: Vec<_> = cx.model[Sessions].pickers.iter().filter(|(_, it)| it.next(now) <= now).map(|(agent, it)| (*agent, *it)).collect();
    for (agent, it) in due {
        if now >= it.until || harness::started(cx.model, agent).is_none_or(|run| run.child != it.child) || terminal::types(cx, it.child, "\x0c") {
            cx.model[Sessions].pickers.remove(&agent);
        } else {
            cx.model[Sessions].pickers.insert(agent, Picker { state: Pick::WaitingForInput, ..it });
        }
    }
}

pub(super) fn hear(cx: &mut Cx<'_>, news: &model::News) {
    if let Some(launch::News::Over { child, .. } | launch::News::Failed { child, .. }) = news.of() {
        cx.model[Sessions].pickers.remove_each(|_, it| it.child == *child);
    }
    if let Some(activity::News::Saw { agent, seen }) = news.of()
        && let Some(it) = cx.model[Sessions].pickers.change(agent)
        && let Some(status) = seen.facts.iter().rev().find_map(|fact| if let Fact::Now(now) = fact { Some(now) } else { None })
    {
        it.state = if !status.turn && status.dialogs.is_empty() { Pick::Ready } else { Pick::WaitingForPi };
    }
    if let Some(event @ (terminal::News::Accepted(_) | terminal::News::HolderHasRoom)) = news.of() {
        cx.model[Sessions].pickers.change_each(|_, it| {
            if it.state == Pick::WaitingForInput && !matches!(event, terminal::News::Accepted(child) if *child != it.child) {
                it.state = Pick::Ready;
            }
        });
    }
    match news.of() {
        Some(launch::News::Runs { child, owner, .. }) => {
            cx.end(&Ok(()), |step: &Began<AgentStarted>| step.child == *child);
            cx.end(&Ok(()), |step: &Began<SessionReply>| step.child == *child);
            if let Owner::Tab(tab) = owner {
                runs(cx, *tab, *child);
            }
        }
        // (it may have run, or run still. Whoever started it hears that as an end: `children`)
        Some(launch::News::Over { child, owner: Owner::Agent(_), .. }) => {
            cx.end(&Ok(()), |step: &Began<AgentStarted>| step.child == *child);
            cx.end(&Ok(()), |step: &Began<SessionReply>| step.child == *child);
        }
        // (in this very unit: nobody else says it, so a core that ends now has to have said it)
        Some(launch::News::Failed { child, owner: Owner::Agent(_), why }) => {
            cx.answers(&Err(why.clone()), |step: &Began<AgentStarted>| step.child == *child);
            cx.answers(&Err(why.clone()), |step: &Began<SessionReply>| step.child == *child);
        }
        Some(launch::News::Failed { child, owner: Owner::Tab(tab), why }) => never_ran(cx, *tab, *child, why),
        Some(launch::News::Over { child, owner: Owner::Tab(tab), exit }) => {
            if its(cx.model, *tab).is_some_and(|its| !harness::has_run(cx.model, its.agent, *child)) {
                never_ran(cx, *tab, *child, &Refusal::new(ErrorCode::ProgramFailed, "It ended before it ran."));
            }
            // (with an end that somebody saw it has ended here, and stays so. Else the machine went, or the holder)
            if exit.is_some() {
                cx.model[Sessions].resting.remove(tab);
            }
        }
        _ => {}
    }
    match news.of() {
        Some(terminal::News::Typed { child, by, .. }) if by.is_user() => typed(cx, *child),
        Some(terminal::News::Panes(_)) => {
            let laid_out: Vec<_> = cx
                .waiting::<LaidOut<AgentStarted>>()
                .filter(|LaidOut(_, tab, link, _, _)| shows(cx.model, *link, *tab))
                .map(|step| step.1)
                .chain(cx.waiting::<LaidOut<SessionReply>>().filter(|LaidOut(_, tab, link, _, _)| shows(cx.model, *link, *tab)).map(|step| step.1))
                .collect();
            laid_out.into_iter().for_each(|tab| cx.end_of(&the_pane_of(tab), &Ok(())));
        }
        _ => {}
    }
    if let Some(activity::News::Changed { agent, to: ActivityState::Working(_), .. } | activity::News::Apart(agent)) = news.of() {
        if agents::its_of(cx.model, *agent).is_none_or(|its| its.talked) {
            return;
        }
        let (tab, sessions) = (tab_of(cx.model, *agent), &mut cx.model[Sessions]);
        let its = if let Some(tab) = tab { sessions.tabs.change(&tab).and_then(|tab| tab.agent.as_mut()) } else { sessions.children.change(agent).map(|child| &mut child.its) };
        its.expect("just seen").talked = true;
    }
}
/// The tab has it from now on, and lets go of the one before. Its session is there for good.
fn runs(cx: &mut Cx<'_>, tab: TabId, child: ChildKey) {
    let sessions = &mut cx.model[Sessions];
    sessions.resting.remove(&tab);
    sessions.typed.remove(&tab);
    let Some(row) = sessions.tabs.get(&tab).filter(|row| row.agent.is_some()) else { return };
    let (session, is_next) = (row.session, row.agent.as_ref().is_some_and(|its| its.next == Some(child)));
    sessions.sessions.change(&session).into_iter().for_each(|session| session.unkept = false);
    if !is_next {
        return;
    }
    let row = sessions.tabs.change(&tab).expect("just seen");
    row.agent.as_mut().expect("just seen").next = None;
    let before = row.child.replace(child.get()).and_then(ChildKey::new);
    sessions.exits.remove(&tab);
    before.into_iter().for_each(|before| launch::let_go(cx, before));
    terminal::shows(cx, tab, Some(child), false);
}
/// What was to be the tab's program isn't.
fn never_ran(cx: &mut Cx<'_>, tab: TabId, child: ChildKey, why: &Refusal) {
    let Some(row) = cx.model[Sessions].tabs.change(&tab) else { return };
    let Some(its) = &mut row.agent else { return };
    let agent = its.agent;
    if its.next == Some(child) {
        its.next = None;
    } else if row.child == Some(child.get()) {
        row.child = None;
    } else {
        return;
    }
    if cx.model[Launches].get(child).is_some() {
        launch::let_go(cx, child);
    }
    drops(cx, agent, why);
    fell(cx, agent, why);
}
/// The user has typed there.
fn typed(cx: &mut Cx<'_>, child: ChildKey) {
    let its = |tab: &super::Tab| tab.agent.as_ref().filter(|its| tab.child() == Some(child) || its.next == Some(child)).map(|its| its.agent);
    let Some((tab, agent)) = cx.model[Sessions].tabs.iter().find_map(|(id, tab)| Some((*id, its(tab)?))) else { return };
    if harness::started(cx.model, agent).is_none() {
        cx.model[Sessions].typed.insert(tab, ());
    }
    if policy::origin(cx.model, &agent).is_some_and(|origin| matches!(origin.by, StartedBy::Agent { .. })) {
        activity::taken_over(cx, agent);
    }
}
/// The tab goes, and all that is its agent's.
pub(super) fn let_go(cx: &mut Cx<'_>, tab: TabId) {
    let Some(row) = cx.model[Sessions].tabs.get(&tab).filter(|row| row.agent.is_some()).cloned() else { return };
    let its = row.agent.as_ref().expect("just seen");
    drops(cx, its.agent, &Refusal::new(ErrorCode::Cancelled, "Its tab was closed."));
    let sessions = &mut cx.model[Sessions];
    sessions.tries.remove(&its.agent);
    sessions.pickers.remove(&its.agent);
    sessions.first.remove(&its.agent);
    sessions.resting.remove(&tab);
    sessions.why.remove(&tab);
    sessions.typed.remove(&tab);
    harness::set_first_pending(cx, its.agent, false);
    [row.child(), its.next].into_iter().flatten().for_each(|child| launch::let_go(cx, child));
    terminal::shows(cx, tab, None, false);
    if activity::is_there(cx.model, its.agent) {
        activity::forgotten(cx, its.agent);
    }
}

// ---- a new core

/// What the one before had. A tab whose agent it never got to start goes: nobody else knows of it. One whose end somebody saw stays
/// ended.
pub(super) fn begins(cx: &mut Cx<'_>) {
    let folders: Vec<_> = cx.model[Sessions].sessions.iter().filter_map(|(id, row)| Some((*id, row.works_in.clone()?))).collect();
    folders.into_iter().for_each(|(session, folder)| workspace::works_in(cx, session, Some(folder)));
    let focused = shown::at(cx.model, Viewer::Window).session;
    workspace::window_focus(cx, focused);
    let all: Vec<_> = cx.model[Sessions].tabs.iter().filter_map(|(tab, row)| Some((*tab, row.agent.as_ref()?.agent))).collect();
    for (tab, agent) in all {
        let start = harness::started(cx.model, agent).and_then(|its| cx.model[Launches].get(its.child));
        if !activity::is_there(cx.model, agent) {
            fell(cx, agent, &Refusal::new(ErrorCode::Interrupted, "Deckhand ended before it was started."));
        } else if !is_starting(cx.model, agent) && !is_atlas(cx.model, tab) && !start.is_some_and(|start| matches!(start.how, How::Over(Some(_)))) {
            cx.model[Sessions].resting.insert(tab, false);
        }
    }
}
/// The user sees what they have before them as it is now. **Only their look has an agent go on, never an agent's,** and never Atlas's own.
pub(super) fn seen(cx: &mut Cx<'_>, viewer: Viewer) {
    for tab in shown::in_view(cx.model, viewer).map_or(vec![], |(_, tabs)| tabs) {
        cx.model[Sessions].resting.change(&tab).into_iter().for_each(|looked| *looked = true);
    }
}
/// What the user sees of its main side. Nobody else sees anything here.
fn in_view(cx: &Cx<'_>, session: SessionId) -> Vec<TabId> {
    let sessions = &cx.model[Sessions];
    let sight = sessions.sight(session, Viewer::of(&cx.see())).ok().filter(|_| cx.caller.is_user());
    sight.zip(sessions.layout(session).ok()).map_or(vec![], |(sight, layout)| sight.visible(&layout, Side::Main))
}
/// Whether a program can be looked for and started at all: in a new core the holder comes in one turn, and the user's `PATH` in another.
pub(super) fn can_start(model: &Model) -> bool {
    model[Terminals].holder().is_some() && launch::users_have(model, "PATH").is_some()
}
/// Those that the user has looked at, whose last program surely runs no more: they go on now.
pub(super) fn rested(model: &Model) -> impl Iterator<Item = TabId> {
    let looked = model[Sessions].resting.iter().filter(|(_, looked)| **looked && can_start(model)).map(|(tab, _)| *tab);
    looked.filter(|tab| its(model, *tab).is_some_and(|its| is_at_it(model, its.agent).is_ok()))
}
/// Those of these tabs whose agent has ended.
pub(super) fn has_go_on(cx: &mut Cx<'_>, tabs: Vec<TabId>) {
    for tab in tabs {
        if let Some(agent) = its(cx.model, tab).map(|its| its.agent).filter(|agent| is_at_it(cx.model, *agent).is_ok()) {
            cx.model[Sessions].resting.remove(&tab);
            _ = Start::on(cx, agent).by_itself(cx);
        }
    }
}
/// Wires a newly started program into an existing agent tab, keeping `child`/`next` and terminal visibility in sync.
pub fn atlas_tab_began(cx: &mut Cx<'_>, tab: TabId, child: ChildKey, with: Option<terminal::StartsWith>) {
    terminal::starts_with(cx, child, with);
    let sessions = &mut cx.model[Sessions];
    let row = sessions.tabs.change(&tab).expect("its wish has read it");
    let is_first = row.child().is_none();
    if is_first {
        row.child = Some(child.get());
    } else {
        row.agent.as_mut().expect("it is an agent's").next = Some(child);
    }
    sessions.resting.remove(&tab);
    sessions.why.remove(&tab);
    if is_first {
        terminal::shows(cx, tab, Some(child), false);
    }
}

/// **The user opens this session once more,** which isn't only a look: what has ended in its main tab, or in one that they see, goes on.
pub fn opens_again(cx: &mut Cx<'_>, session: SessionId) {
    let seen = in_view(cx, session);
    let main = cx.model[Sessions].tabs.iter().filter(|(_, tab)| tab.session == session && tab.stays && cx.caller.is_user()).map(|(tab, _)| *tab);
    // (one that is in both has gone on by the second time)
    let all = main.chain(seen).filter(|tab| !is_atlas(cx.model, *tab)).collect();
    has_go_on(cx, all);
}
