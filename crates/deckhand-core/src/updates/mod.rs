//! Deckhand's own updates, and how it is quit.
//!
//! **One row says how far an update is: [`Attempt`].** It is on the drive before a worker begins what can't be done twice, so the next core
//! finds out from it what became of that, before it throws anything away.
//!
//! | | Where | What it writes |
//! |---|---|---|
//! | the app that the window runs from | `app` | nothing |
//! | whether there is a newer release | `release`, `look` | an answer, in a folder of its own |
//! | getting it, and all that is checked | `fetch`, `bundle` | the new app, beside the one that runs |
//! | the exchange, and what follows it | `exchange` | both apps' names, in one step |
//! | leaving: `quit`, and before an exchange | `quit` | the texts that the user wants saved |
//!
//! Whatever is thrown away stands in the row, or in a folder that nobody else writes to. Nothing is ever looked for by its name.

mod app;
mod bundle;
mod exchange;
mod fetch;
mod look;
#[cfg(test)]
mod proofs;
mod quit;
mod release;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::{Done, UpdateLater, UpdateSetCheck, UpdateSkip},
    error::{ErrorCode, Refusal},
    id::{RequestId, TabId},
    text::{Line, Text},
    view::{StatusView, UpdateState, UpdateView},
};
use serde::{Deserialize, Serialize};

use self::{
    app::{App, Window},
    exchange::{Backup, Closing, Exchanging, Installed, Relaunch, Rubbish},
    fetch::{Downloading, Progress, Ready},
    release::{Checks, Offer, dotted},
};
use crate::{
    docs,
    engine::{Cx, Handle, LinkId, Now, Outcome, command::stubs, io::files::Thing, links},
    model::{
        self, Domain, Model,
        place::{Place, Words},
        rows::state,
    },
    services,
    views::See,
};

state! {
    pub struct Updates {
        checks: Kept<(), Checks> = "update_checks",
        attempt: Kept<(), Attempt> = "update",
        /// The window that came last, and its app.
        window: Live<(), Window>,
        /// When it is asked next whether it is time to look for a release.
        ticks: Live<(), Moment>,
        /// The look that is under way, by its folder's name.
        looks: Live<(), String>,
        /// How far the download is.
        progress: Live<(), Progress>,
        /// The old window is to go, so that the new app can be opened.
        closing: Live<(), Closing>,
        /// When what an earlier core has left, or this one, is looked after.
        chores: Live<(), Moment>,
        /// The name of the folder that this core's downloads are in.
        run: Live<(), String>,
        /// Tabs whose text the window hasn't sent yet, for this request.
        typed: Live<(RequestId, TabId), ()>,
        /// A window that didn't say what was typed in it.
        silent: Live<LinkId, ()>,
    }
}
#[derive(Debug)]
pub enum News {}

/// What Deckhand has found, and how far it is with that.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Attempt {
    /// The newest release that somebody saw, also if the user doesn't want it, or has it already: `offered`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    offer: Option<Offer>,
    /// The user put it off.
    #[serde(default)]
    later: bool,
    /// Why the last try didn't work.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    problem: Option<Words>,
    #[serde(default)]
    stage: Stage,
    /// The app that was exchanged last.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    backup: Option<Backup>,
    /// What is Deckhand's own and nobody needs any more.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    rubbish: Vec<Rubbish>,
}
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Stage {
    #[default]
    Nothing,
    Downloading(Downloading),
    /// It is beside the app, and was checked.
    Ready(Ready),
    /// Nobody knows which app has which name, until somebody has looked.
    Exchanging(Exchanging),
    Installed(Installed),
}

impl Updates {
    fn attempt(&self) -> Attempt {
        self.attempt.get(&()).cloned().unwrap_or_default()
    }
    fn stage(&self) -> &Stage {
        self.attempt.get(&()).map_or(&Stage::Nothing, |it| &it.stage)
    }
    fn change(&mut self, change: impl FnOnce(&mut Attempt)) {
        let (before, mut now) = (self.attempt(), self.attempt());
        change(&mut now);
        if now != before {
            self.attempt.insert((), now);
        }
    }
    /// What only a newer Deckhand can read. Then this one keeps its hands off.
    fn is_a_newer_ones(&self) -> bool {
        self.attempt.has_unread() || self.checks.has_unread()
    }
    fn app(&self) -> Option<&App> {
        self.window.get(&())?.app.as_ref()
    }
    /// A release that the window's app isn't yet, and that the user hasn't said no to.
    fn offered(&self) -> Option<&Offer> {
        let offer = self.attempt.get(&())?.offer.as_ref()?;
        let skips = self.checks.get(&()).and_then(|checks| checks.skips);
        (self.app()?.version.is_some_and(|it| offer.version > it) && skips != Some(offer.version)).then_some(offer)
    }
}
fn refuse<T>(code: ErrorCode, why: impl Into<String>) -> Result<T, Refusal> {
    Err(Refusal::new(code, why))
}
/// On all others a core is updated by the Mac that installed it.
fn is_a_mac(model: &Model) -> bool {
    model.engine.setup().os.as_str() == "macos"
}
const ELSEWHERE: &str = "Deckhand on this machine is updated from the Mac that installed it.";
/// Whether somebody may change anything here.
fn is_ours(cx: &Cx<'_>) -> Result<(), Refusal> {
    if !is_a_mac(cx.model) {
        return refuse(ErrorCode::NotNow, ELSEWHERE);
    }
    if cx.model[Updates].is_a_newer_ones() { refuse(ErrorCode::CoreOutdated, "A newer Deckhand has begun an update here, and this one can't read how far it is.") } else { Ok(()) }
}

impl Domain for Updates {
    fn start(cx: &mut Cx<'_>) {
        // A newer checks row prevents new requests, not recovery of a readable attempt.
        if !is_a_mac(cx.model) || cx.model[Updates].attempt.has_unread() {
            return;
        }
        let run = cx.nonce();
        cx.model[Updates].run.insert((), run);
        exchange::start(cx);
        cx.model[Updates].chores.insert((), Moment(0));
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(docs::News::Saved { doc, rev, .. }) = news.of() {
            quit::text_saved(cx, *doc, rev.clone().map(drop));
        }
        if matches!(news.of(), Some(services::News::AllStopped)) {
            quit::services_stopped(cx);
        }
        match news.of() {
            Some(links::News::Came(link)) if is_ours(cx).is_ok() => app::came(cx, *link),
            Some(links::News::Went(link)) if cx.model[Updates].silent.get(link).is_some() => drop(cx.model[Updates].silent.remove(link)),
            _ => {}
        }
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        let updates = &model[Updates];
        let is_there = model.engine.window().is_some();
        let window = updates.window.get(&()).filter(|window| is_there && window.app.is_none()).map(|window| window.again);
        let ticks = updates.ticks.get(&()).filter(|_| is_there).copied();
        let progress = updates.progress.get(&()).map(|it| it.again);
        let closing = updates.closing.get(&()).map(|it| it.again);
        [window, ticks, progress, closing, updates.chores.get(&()).copied()].into_iter().flatten().min()
    }
    fn due(cx: &mut Cx<'_>) {
        app::due(cx);
        look::due(cx);
        fetch::due(cx);
        exchange::due(cx);
    }
    /// Until it is known which app has which name, and the new one is opened.
    fn keeps_awake(model: &Model, _: Now) -> bool {
        matches!(model[Updates].stage(), Stage::Exchanging(_)) || !model[Updates].closing.is_empty()
    }
    fn check(model: &Model) {
        let updates = &model[Updates];
        let Attempt { stage, backup, rubbish, .. } = updates.attempt();
        let (app, others) = match &stage {
            Stage::Nothing => (None, vec![]),
            Stage::Downloading(it) => (Some(&it.app), vec![&it.staged]),
            Stage::Ready(it) => (Some(&it.app), vec![&it.staged.at]),
            Stage::Exchanging(it) => (Some(&it.ready.app), vec![&it.ready.staged.at, &it.backup]),
            Stage::Installed(it) => (Some(&it.app), vec![]),
        };
        for at in others {
            assert_eq!(app.and_then(|app| app.at.folder()), at.folder(), "both are in one folder, or they can't be exchanged");
            assert!(Some(at) != app.map(|app| &app.at), "the new app has the name of the old one");
        }
        let staged = match &stage {
            Stage::Downloading(it) => Some((&it.staged, it.ours.as_ref())),
            Stage::Ready(it) | Stage::Exchanging(Exchanging { ready: it, .. }) => Some((&it.staged.at, Some(&it.staged.is))),
            Stage::Nothing | Stage::Installed(_) => None,
        };
        // (another thing can have the name of one that goes, and only that one goes)
        let goes = |(at, is): (&Place, Option<&Thing>)| rubbish.iter().any(|it| it.at == *at && it.is.as_ref().is_some_and(|goes| is.is_none_or(|is| goes.is_still(is))));
        assert!(!staged.is_some_and(goes), "what is still needed is thrown away");
        assert!(!app.into_iter().chain(backup.as_ref().map(|it| &it.is)).any(|it| goes((&it.at, Some(&it.is)))), "an app of the user's is thrown away");
        assert!(backup.is_none_or(|it| it.starts < exchange::STARTS), "an old app is kept for nothing");
        assert_eq!(!updates.progress.is_empty(), matches!(stage, Stage::Downloading(_)), "how far the download is, and there is none, or nobody says it");
        let closes = matches!(&stage, Stage::Installed(it) if matches!(it.relaunch, Relaunch::Closes | Relaunch::Opened));
        assert_eq!(!updates.closing.is_empty(), closes, "a window is waited for, and nothing is to be opened");
    }
}

pub fn status(see: &See<'_>) -> Option<StatusView> {
    let (holder, holder_sessions) = crate::terminal::holder_status(see.model);
    let version = see.model.engine.setup().version.clone().unwrap_or_else(|| Line::cleaned("development"));
    Some(StatusView {
        version,
        holder,
        update: update(see),
        offers: vec![],
        holder_sessions: holder_sessions.and_then(|n| deckhand_protocol::number::Count::new(u64::from(n))),
        not_saved: None,
        failed_version: None,
        shell_env_problem: None,
        watch: None,
    })
}
fn update(see: &See<'_>) -> UpdateView {
    let updates = &see.model[Updates];
    let Attempt { offer, later, problem, stage, .. } = updates.attempt();
    let checks = updates.checks.get(&()).cloned().unwrap_or_default();
    let offered = updates.offered();
    let (state, version) = match &stage {
        Stage::Downloading(it) => (UpdateState::Downloading, Some(it.version)),
        Stage::Ready(it) => (UpdateState::Ready, Some(it.version)),
        Stage::Exchanging(it) => (UpdateState::Installing, Some(it.ready.version)),
        Stage::Installed(it) if it.relaunch == Relaunch::ByHand => (UpdateState::Failed, Some(it.version)),
        Stage::Installed(it) => (UpdateState::Installing, Some(it.version)),
        Stage::Nothing if !updates.looks.is_empty() => (UpdateState::Checking, offered.map(|it| it.version)),
        Stage::Nothing if problem.is_some() => (UpdateState::Failed, offered.map(|it| it.version)),
        Stage::Nothing => (if offered.is_some() { UpdateState::Available } else { UpdateState::UpToDate }, offered.map(|it| it.version)),
    };
    let per_cent = updates.progress.get(&()).map(Progress::per_cent);
    UpdateView {
        state,
        checks: !checks.are_off,
        later,
        signed: offer.is_some_and(|offer| Some(offer.version) == version && offer.is_signed),
        version: version.map(|version| Line::cleaned(&dotted(version))),
        notes: version.map(|version| Text::new(release::notes(version)).expect("an address")),
        per_cent,
        problem: problem.map(|why| see.line(&why)),
        cannot: cannot(see.model).map(Line::cleaned),
        effects: matches!(stage, Stage::Ready(_)).then(|| Text::new(quit::effects(see.model)).expect("a sentence or two")),
        checked: checks.worked,
    }
}
/// Why this copy can't be replaced at all.
fn cannot(model: &Model) -> Option<&'static str> {
    if !is_a_mac(model) {
        return Some(ELSEWHERE);
    }
    let app = model[Updates].app()?;
    if app.version.is_none() { Some(app::A_DEVELOPMENT_BUILD) } else { app.is.as_ref().err().map(|why| why.says()) }
}

impl Handle<Updates> for UpdateSkip {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        is_ours(cx)?;
        let Some(version) = cx.model[Updates].offered().map(|offer| offer.version) else { return refuse(ErrorCode::NotNow, "No update is offered.") };
        match cx.model[Updates].stage() {
            Stage::Nothing => {}
            Stage::Ready(_) => exchange::drops(cx, None),
            Stage::Downloading(_) => return refuse(ErrorCode::Busy, "The update is being downloaded."),
            Stage::Exchanging(_) | Stage::Installed(_) => return refuse(ErrorCode::Busy, "The update is being installed."),
        }
        change_checks(cx, |checks| checks.skips = Some(version));
        cx.model[Updates].change(|it| it.problem = None);
        Ok(Done {}.into())
    }
}
impl Handle<Updates> for UpdateLater {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        is_ours(cx)?;
        cx.model[Updates].change(|it| it.later = true);
        Ok(Done {}.into())
    }
}
impl Handle<Updates> for UpdateSetCheck {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        is_ours(cx)?;
        change_checks(cx, |checks| checks.are_off = !self.on);
        Ok(Done {}.into())
    }
}
/// Stages the automatic update-check preference offline without host OS restrictions.
pub fn brings_checks(cx: &mut Cx<'_>, enabled: bool) -> Result<(), Refusal> {
    if cx.model[Updates].is_a_newer_ones() {
        return refuse(ErrorCode::CoreOutdated, "A newer Deckhand has written update preferences that this one can't read.");
    }
    change_checks(cx, |checks| checks.are_off = !enabled);
    Ok(())
}

/// Whether automatic update checks are currently enabled.
pub fn checks_enabled(model: &Model) -> bool {
    !model[Updates].checks.get(&()).is_some_and(|checks| checks.are_off)
}

fn change_checks(cx: &mut Cx<'_>, change: impl FnOnce(&mut Checks)) {
    let checks = &mut cx.model[Updates].checks;
    let (before, mut now) = (checks.get(&()).cloned().unwrap_or_default(), checks.get(&()).cloned().unwrap_or_default());
    change(&mut now);
    if now != before {
        checks.insert((), now);
    }
}

// (services, jobs and apps are still to say what of theirs ends with a quit)
stubs! {}

#[cfg(test)]
mod status_tests {
    use deckhand_protocol::{number::Count, view::HolderState};

    use crate::{engine::testing::Desk, terminal::holder_from_another_build};

    #[test]
    fn regression_status_view_reflects_lost_and_foreign_holder_states() {
        let mut desk = Desk::new();
        let mut view = None;
        desk.does(|cx| view = super::status(&cx.see()));
        assert_eq!(view.take().unwrap().holder, HolderState::Connecting);

        desk.attaches();
        desk.does(|cx| view = super::status(&cx.see()));
        assert_eq!(view.take().unwrap().holder, HolderState::Connected);

        desk.holder_dies();
        desk.does(|cx| view = super::status(&cx.see()));
        let lost = view.take().unwrap();
        assert_eq!(lost.holder, HolderState::Lost, "StatusView must reflect Lost holder");
        assert_eq!(lost.holder_sessions, Count::new(0));

        let mut desk2 = Desk::new();
        desk2.does(|cx| {
            holder_from_another_build(cx, 4242, 3);
            view = super::status(&cx.see());
        });
        let foreign = view.take().unwrap();
        assert_eq!(foreign.holder, HolderState::FromAnotherBuild, "StatusView must reflect FromAnotherBuild");
        assert_eq!(foreign.holder_sessions, Count::new(3));
    }
}
