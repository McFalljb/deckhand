//! The window starts a program only on an explicit call. Its row, with the resolved launch, reaches it first.
//! A restart always uses that row, including whether it came from a list. No app comes back from the store.

use super::{
    TabHost,
    bridge::{self, Start},
    pages, route,
};
use crate::{
    activity,
    engine::{Cx, GivenUp, Handle, LinkId, Outcome, Step, on, tokens},
    model::place::{Place, Words},
    sessions::{self, Change, Closes, Front, Kind, Sessions, Side, Tab, To},
    views::See,
};
use deckhand_protocol::{
    activity::Exit,
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::{
        CommandArgs,
        desk::{CountReply, Done, TabReply},
        pages::{AppCall, AppChoice, AppInput, AppInspect, AppOpen, AppRestart, AppScreenshot, OneOffApp},
    },
    error::{ErrorCode, Refusal},
    id::{SessionId, TabId},
    limits::IMAGE_BYTES_MAX,
    number::{Count, Positive},
    table::Table,
    text::Line,
    view::{AppState, AppTab, TabRow, TabShows},
};

#[derive(Debug, Clone, PartialEq)]
pub struct Launch {
    pub name: Option<Line>,
    pub folder: Option<Place>,
    pub argv: Vec<String>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct App {
    pub session: SessionId,
    pub by: Caller,
    launch: Launch,
    pub window: LinkId,
    pub attempt: Count,
    /// Explicit starts sent to the window but not yet seen. An interrupted call can still arrive before a retry.
    pub expected: usize,
    pub start: Option<Start>,
    pub state: AppState,
    pub message: Option<Line>,
    pub exit: Option<Exit>,
    inspected: bool,
    pub seq: Count,
    pub topics: usize,
}
impl TabHost {
    pub(super) fn app(&self, tab: TabId) -> Result<&App, Refusal> {
        self.apps.get(&tab).ok_or_else(gone)
    }
}
pub fn gone() -> Refusal {
    Refusal::new(ErrorCode::Gone, "This app or the program running in it is gone.")
}
pub fn window(cx: &Cx<'_>) -> Result<LinkId, Refusal> {
    cx.model.engine.window().ok_or_else(|| Refusal::new(ErrorCode::NoWindow, "An app needs Deckhand's window here."))
}
pub fn session(cx: &Cx<'_>, named: Option<SessionId>) -> Result<SessionId, Refusal> {
    let id = route::session(cx, named)?;
    let layout = cx.model[Sessions].layout(id)?;
    if layout.panes_of(Side::Main).all(|pane| layout.strip(pane).next().is_none()) && layout.panes_of(Side::Files).any(|pane| layout.strip(pane).next().is_some()) {
        return Err(Refusal::new(ErrorCode::NotNow, "Start a session in this folder for an app tab."));
    }
    Ok(id)
}
pub fn about(cx: &Cx<'_>, session: SessionId, listed: Option<bool>) -> Result<Target, Refusal> {
    if matches!(cx.caller, Caller::Agent { role: AgentRole::TabAgent | AgentRole::Job, .. } | Caller::Sandboxed { .. }) && cx.at().1 != Some(session) {
        return Err(Refusal::new(ErrorCode::UserOnly, "An agent uses app tabs only in its own session."));
    }
    let target = route::about(cx, session)?;
    Ok(if let Some(listed) = listed { Target::new(target.at, Is::App { listed }) } else { target })
}
pub fn target(cx: &Cx<'_>, tab: TabId, restart: bool) -> Result<Target, Refusal> {
    let row = cx.model[Sessions].tab(tab)?;
    if row.kind != Kind::App {
        return Err(Refusal::new(ErrorCode::WrongKind, format!("{tab} isn't an app tab.")));
    }
    let app = cx.model[TabHost].app(tab)?;
    about(cx, row.session, restart.then_some(app.launch.name.is_some()))
}

pub fn in_tabs(see: &See<'_>, rows: &mut Table<TabId, TabRow>) {
    for (tab, app) in see.model[TabHost].apps.iter() {
        let Some(row) = rows.0.get_mut(tab) else { continue };
        match &app.by {
            Caller::Agent { agent, .. } if activity::is_shown(see, *agent) => row.opened_by = Some(*agent),
            Caller::Plugin { plugin } => row.opened_by_plugin = Some(plugin.clone()),
            _ => {}
        }
        row.shows = TabShows::App(AppTab {
            state: app.state,
            argv: see.all(app.launch.argv.clone()),
            folder: app.launch.folder.as_ref().map(|it| see.file(it)),
            message: see.all(app.message.clone()),
            inspected: Some(app.inspected),
            exit: app.exit,
        });
    }
}
/// The layout remembers membership even after a crash. Drop those rows and all app credentials before accepting clients.
pub fn forget(cx: &mut Cx<'_>) {
    tokens::revoke(cx, |who| matches!(who, Caller::App { .. }));
    let rows = sessions::tabs(&See { model: cx.model, who: &Caller::UserHere {}, client: None });
    for (tab, row) in rows.0 {
        if cx.model[Sessions].tab(tab).is_ok_and(|it| it.kind == Kind::App) {
            close(cx, tab, row.session);
        }
    }
}
pub fn close(cx: &mut Cx<'_>, tab: TabId, session: SessionId) {
    let closes = Closes { tabs: vec![tab], session: None, comments: None, after: cx.came_after() };
    sessions::change(cx, session, Change::Close(closes)).expect("an existing app tab can be removed");
}

pub fn open(cx: &mut Cx<'_>, session: SessionId, launch: Launch, title: Option<Line>) -> Outcome<TabReply> {
    let window = window(cx)?;
    let title = title.filter(|t| !t.as_str().trim().is_empty()).or_else(|| launch.name.clone()).unwrap_or_else(|| Line::cleaned(launch.argv[0].rsplit('/').next().unwrap_or_default()));
    let front = match cx.caller {
        by if by.is_user() => Front::Keys,
        Caller::Script {} => Front::Shown,
        _ => Front::Behind,
    };
    let title = if front == Front::Behind { Line::cleaned(&title.as_str().trim().chars().take(80).collect::<String>()) } else { title };
    let title = if title.as_str().is_empty() { Line::cleaned("app") } else { title };
    let tab = cx.new_id();
    let app = AppChoice::OneOff(OneOffApp { argv: launch.argv.clone(), folder: launch.folder.as_ref().map(|it| it.told().into()) });
    cx.model[TabHost].apps.insert(
        tab,
        App {
            session,
            by: cx.caller.clone(),
            launch,
            window,
            attempt: Count::default(),
            expected: 1,
            start: None,
            state: AppState::Starting,
            message: None,
            exit: None,
            inspected: false,
            seq: Count::default(),
            topics: 0,
        },
    );
    let row = Tab { session, title: Words::new(title.as_str()), child: None, kind: Kind::App, stays: false, agent: None };
    sessions::change(cx, session, Change::New { tab, row, to: To::Side(Side::Main), front, preview: false })?;
    cx.wait(on::window(tab, AppOpen { app, session: Some(session), title: Some(title) }), Opened { tab, session })
}
#[derive(Debug, Clone, PartialEq)]
struct Opened {
    tab: TabId,
    session: SessionId,
}
impl Step for Opened {
    type Came = TabReply;
    type Reply = TabReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<TabReply, Refusal>) -> Outcome<TabReply> {
        let reply = came?;
        if reply.tab != self.tab || reply.session != self.session || cx.model[TabHost].app(self.tab)?.attempt.get() != 1 {
            return Err(gone());
        }
        Ok(reply.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        if cx.model[TabHost].app(self.tab).is_ok() {
            close(cx, self.tab, self.session)
        }
    }
}
impl Handle<TabHost> for AppRestart {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        target(cx, self.tab, true)
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let tab = self.tab;
        let app = cx.model[TabHost].app(tab)?;
        if cx.waiting::<Opened>().any(|it| it.tab == tab) || cx.waiting::<Restarted>().any(|it| it.tab == tab) {
            return Err(Refusal::new(ErrorCode::Busy, "This app is already starting."));
        }
        let attempt = app.attempt.plus(1);
        bridge::stop(cx, tab);
        end_frame(cx, tab);
        let app = cx.model[TabHost].apps.change(&tab).expect("exists");
        app.expected += 1;
        app.state = AppState::Starting;
        app.message = None;
        // Keep an exit 75 until AppStarts: the window may already have sent its automatic start.
        if app.exit != Some(Exit::Code(75)) {
            app.exit = None;
        }
        cx.wait(on::window(tab, self), Restarted { tab, attempt })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Restarted {
    tab: TabId,
    attempt: Count,
}
impl Step for Restarted {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        came?;
        let app = cx.model[TabHost].apps.change(&self.tab).ok_or_else(gone)?;
        if app.attempt != self.attempt || app.start.is_none() {
            return Err(gone());
        }
        // The window answers after sending its starts, including any earlier interrupted request.
        app.expected = 0;
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        let Some(app) = cx.model[TabHost].apps.change(&self.tab) else { return };
        // Losing the caller doesn't recall the window's call, nor revoke a start it already made.
        if said.code() != ErrorCode::Interrupted {
            app.expected = 0;
        }
        if app.attempt < self.attempt {
            app.state = AppState::FailedToStart;
        }
    }
}

/// The engine's wait is the only call record. The window already owns the wire ids it allocates to its program.
#[derive(Debug, Clone, PartialEq)]
struct Asked<C: Action> {
    tab: TabId,
    attempt: Count,
    note: C::Note,
}
trait Action: CommandArgs + 'static {
    type Note: std::fmt::Debug + Clone + PartialEq;
    fn prepare(&mut self) -> Result<Self::Note, Refusal>;
    fn complete(_: Self::Note, _: TabId, _: &mut Cx<'_>, _: &mut Self::Reply) -> Result<(), Refusal> {
        Ok(())
    }
}
impl<C: Action<Reply: 'static>> Step for Asked<C> {
    type Came = C::Reply;
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Reply, Refusal>) -> Outcome<Self::Reply> {
        let mut reply = came?;
        if cx.model[TabHost].app(self.tab)?.attempt != self.attempt {
            return Err(gone());
        }
        C::complete(self.note, self.tab, cx, &mut reply)?;
        Ok(reply.into())
    }
}
macro_rules! action {
    ($command:ident,$connected:expr) => {
        impl Handle<TabHost> for $command {
            fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
                target(cx, self.tab, false)
            }
            fn run(mut self, cx: &mut Cx<'_>) -> Outcome<Self::Reply> {
                let tab = self.tab;
                let note = self.prepare()?;
                let app = cx.model[TabHost].app(tab)?;
                if $connected && app.start.as_ref().and_then(|s| s.link).is_none() {
                    return Err(Refusal::new(ErrorCode::AppNotResponding, "The app isn't connected."));
                }
                let attempt = app.attempt;
                cx.wait(on::window(tab, self), Asked::<Self> { tab, attempt, note })
            }
        }
    };
}
action!(AppCall, true);
action!(AppInput, true);
action!(AppInspect, false);
action!(AppScreenshot, false);
pub fn end_calls(cx: &mut Cx<'_>, tab: TabId) {
    cx.end_with::<Asked<AppCall>>(&gone(), |it| it.tab == tab);
    cx.end_with::<Asked<AppInput>>(&gone(), |it| it.tab == tab);
}
pub fn end_frame(cx: &mut Cx<'_>, tab: TabId) {
    cx.end_with::<Asked<AppScreenshot>>(&gone(), |it| it.tab == tab);
    cx.end_with::<Asked<AppInspect>>(&gone(), |it| it.tab == tab);
}
fn bad(why: &str) -> Refusal {
    Refusal::new(ErrorCode::BadArguments, why)
}
impl Action for AppCall {
    type Note = ();
    fn prepare(&mut self) -> Result<(), Refusal> {
        self.check().map_err(bad)?;
        self.timeout_ms = self.timeout_ms.map(|ms| Positive::new(ms.get().min(600_000)).expect("positive"));
        Ok(())
    }
}
impl Action for AppInput {
    type Note = usize;
    fn prepare(&mut self) -> Result<usize, Refusal> {
        self.check().map_err(bad)?;
        Ok(self.events.as_slice().len())
    }
    fn complete(count: usize, _: TabId, _: &mut Cx<'_>, reply: &mut CountReply) -> Result<(), Refusal> {
        if reply.count.get() != count as u64 {
            return Err(Refusal::new(ErrorCode::BadMessage, "The window didn't send the whole input batch."));
        }
        Ok(())
    }
}
impl Action for AppInspect {
    type Note = bool;
    fn prepare(&mut self) -> Result<bool, Refusal> {
        Ok(self.on)
    }
    fn complete(on: bool, tab: TabId, cx: &mut Cx<'_>, _: &mut Done) -> Result<(), Refusal> {
        cx.model[TabHost].apps.change(&tab).ok_or_else(gone)?.inspected = on;
        Ok(())
    }
}
impl Action for AppScreenshot {
    type Note = ();
    fn prepare(&mut self) -> Result<(), Refusal> {
        if let Some(rect) = &mut self.rect {
            rect.check().map_err(bad)?;
            // Clip at the logical origin. The actual frame and scale (hence the far edges) are the window's.
            rect.w += rect.x.min(0.0);
            rect.h += rect.y.min(0.0);
            rect.x = rect.x.max(0.0);
            rect.y = rect.y.max(0.0);
            if rect.w <= 0.0 || rect.h <= 0.0 {
                return Err(Refusal::new(ErrorCode::NoFrame, "This part is outside the frame."));
            }
        }
        Ok(())
    }
    fn complete((): (), _: TabId, cx: &mut Cx<'_>, reply: &mut Self::Reply) -> Result<(), Refusal> {
        let picture = &mut reply.picture;
        if picture.bytes.get() > IMAGE_BYTES_MAX {
            return Err(Refusal::new(ErrorCode::TooLarge, "The screenshot is too large."));
        }
        if picture.width == 0 || picture.height == 0 || picture.scale <= 0.0 || picture.bytes.get() == 0 {
            return Err(Refusal::new(ErrorCode::NoFrame, "The window has no picture of the app."));
        }
        if cx.see().is_elsewhere()
            && let Ok(place) = Place::new(picture.path.as_str())
        {
            place.folder().iter().for_each(|folder| cx.show_folder(folder));
            picture.path = pages::file_for(&cx.see(), &picture.path);
        }
        Ok(())
    }
}
