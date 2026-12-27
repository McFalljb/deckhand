//! The new app gets the name of the old one, and the other way round, in one step; and what follows it.
//!
//! **Whatever ends this in the middle, the user has an app under its name.** Which one that is, nobody guesses: both stand in the row, by what
//! they are and not by their names, before anybody touches them. As long as the row says [`Exchanging`], somebody has to look, and until
//! then nothing is thrown away.
//!
//! | The app's name is that of | and so |
//! |---|---|
//! | the new one | it is installed. The old one is where the new one was, or has its own name already |
//! | the old one | it isn't. The new one is thrown away if something was wrong, and else it can be tried again |
//! | something else | somebody else was at work. All is left as it is |

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::Done,
    error::{ErrorCode, Refusal},
    id::{DocId, RequestId},
    message::{CallWhat, CloseWindow},
    number::Count,
    text::Line,
    version::Release,
};
use deckhand_release::CdHash;
use serde::{Deserialize, Serialize};

use super::{
    Stage, Updates,
    app::{asks_version, program, ran, text_of, version_of},
    bundle::Checks,
    fetch::{Downloading, GOES_OVER, Ready, UPDATES, goes},
    refuse, release,
    release::dotted,
};
use crate::{
    docs::{self, Docs},
    engine::{
        Cx, GivenUp, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, ProcessId, Run, Work,
            files::{Item, Kind, Last, Thing},
        },
        on,
    },
    model::place::{Place, Words},
};

/// The old app is kept until Deckhand has been started so often since: an update that doesn't work can be taken back by hand.
pub(super) const STARTS: u8 = 2;
/// For the old window to end.
const CLOSES: Duration = Duration::from_secs(30);
const EVERY: Duration = Duration::from_millis(500);
/// What couldn't be looked at, or thrown away.
const AGAIN: Duration = Duration::from_secs(30);

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Exchanging {
    pub ready: Ready,
    /// The name that the old app is to have.
    pub backup: Place,
    /// The window that is to go.
    pub window: ProcessId,
    /// Why whoever was at it broke off.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Words>,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Installed {
    pub version: Release,
    /// The new one, in its place.
    pub app: Item,
    pub window: ProcessId,
    pub relaunch: Relaunch,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(super) enum Relaunch {
    /// The old window is to end first.
    Closes,
    /// The new app is being opened, and never twice.
    Opens,
    /// It is, and its window hasn't come yet.
    Opened,
    ByHand,
}
/// The app that ran before.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Backup {
    pub is: Item,
    /// How many windows have come since, and the last of them.
    pub starts: u8,
    pub window: ProcessId,
}
/// Older rows can lack the identity. Such entries are forgotten without deleting anything.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Rubbish {
    pub at: Place,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub is: Option<Thing>,
}
impl From<Item> for Rubbish {
    fn from(it: Item) -> Self {
        Self { at: it.at, is: Some(it.is) }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Closing {
    /// It was told to.
    is_told: bool,
    until: Moment,
    pub again: Moment,
}

// ---- before it

/// What is on its way, or ready, isn't wanted any more. `why`: it didn't work.
pub(super) fn drops(cx: &mut Cx<'_>, why: Option<Words>) {
    cx.model[Updates].progress.remove(&());
    cx.model[Updates].change(|it| {
        match std::mem::take(&mut it.stage) {
            Stage::Ready(ready) => it.rubbish.push(ready.staged.into()),
            Stage::Downloading(to) => it.rubbish.extend(to.ours.map(|is| Item { at: to.staged, is }.into())),
            stage => unreachable!("{stage:?} isn't dropped"),
        }
        it.problem = why;
    });
    soon(cx);
}
/// Something that came too late.
pub(super) fn throws_away(cx: &mut Cx<'_>, to: Downloading) {
    let Some(is) = to.ours else { return };
    let item = Rubbish::from(Item { at: to.staged, is });
    cx.model[Updates].change(|it| {
        if !it.rubbish.contains(&item) {
            it.rubbish.push(item);
        }
    });
    soon(cx);
}
fn soon(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    cx.model[Updates].chores.insert((), now);
}

/// What an earlier core has left. Nothing is thrown away in here, and nothing opened.
pub(super) fn start(cx: &mut Cx<'_>) {
    match cx.model[Updates].stage() {
        // (that core's worker is gone with it)
        Stage::Downloading(_) => drops(cx, None),
        Stage::Installed(Installed { relaunch: Relaunch::Closes | Relaunch::Opens | Relaunch::Opened, .. }) => by_hand(cx),
        Stage::Nothing | Stage::Ready(_) | Stage::Exchanging(_) | Stage::Installed(_) => {}
    }
}

/// What there would be to exchange, if all is as it was when that was got ready. An error says what isn't.
pub(super) fn could(cx: &Cx<'_>) -> Result<Exchanging, Refusal> {
    let updates = &cx.model[Updates];
    let ready = match updates.stage() {
        Stage::Ready(ready) => ready.clone(),
        Stage::Exchanging(_) => return refuse(ErrorCode::Busy, "The update is being installed."),
        Stage::Installed(_) => return refuse(ErrorCode::AlreadyDone, "The update is installed. Quit Deckhand and open it again."),
        Stage::Nothing | Stage::Downloading(_) => return refuse(ErrorCode::NotNow, "No update is ready to be installed."),
    };
    if cx.model.engine.window().is_none() {
        return refuse(ErrorCode::NoWindow, "The update takes the place of the app that Deckhand's window runs from, and no window is open.");
    }
    let window = updates.window.get(&()).filter(|it| it.app.is_some());
    let Some((window, app)) = window.and_then(|it| Some((it.program, it.app.as_ref()?))) else {
        return refuse(ErrorCode::NotNow, "Deckhand is still finding out which app its window runs from. Try again in a moment.");
    };
    let is = app.is.as_ref().map_err(|why| Refusal::new(ErrorCode::NotNow, why.says()))?;
    if is.at != ready.app.at || !ready.app.is.is_still(&is.is) {
        return refuse(ErrorCode::Stale, "The update was got for another copy of Deckhand than the one that runs now.");
    }
    let before = app.version.map_or("before".into(), dotted);
    let folder = is.at.folder().expect("an app is in a folder");
    let backup = folder.inside(&format!("{}.old-{before}", is.at.name())).ok_or_else(|| Refusal::new(ErrorCode::NoAccess, "Deckhand's app has too long a name."))?;
    Ok(Exchanging { ready, backup, window, why: None })
}
/// Begins it, for the request that waits with [`Installs`].
pub(super) fn begin(cx: &mut Cx<'_>) -> Outcome<Done> {
    let it = could(cx)?;
    let cdhash = it.ready.cdhash.parse().map_err(|_| Refusal::new(ErrorCode::NotReadable, "Nobody can tell which app was signed."))?;
    let checks = Checks::of(cx, &it.ready.staged.at, it.ready.version)?;
    let request = cx.request().expect("the install request");
    let current = asks_version(cx, &it.ready.app.at)?;
    // Saving has finished. Every remaining unsaved revision has an explicit Discard.
    let discard = cx.model[Docs].unsaved_revisions().collect();
    cx.begin(on::work(Exchanges { it: it.clone(), checks, cdhash, current }), Exchanged { it: it.clone(), request, discard })?;
    cx.model[Updates].change(|row| (row.stage, row.problem) = (Stage::Exchanging(it), None));
    cx.wait(on::end_of(&request, Exchanges::AT_MOST + Duration::from_secs(60)), Installs)
}
/// Whoever asked for it hears that the apps are exchanged, or why not.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Installs;
impl Step for Installs {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(came?.into())
    }
}

// ---- the exchange

#[derive(Debug, PartialEq)]
pub(super) struct Exchanges {
    it: Exchanging,
    pub checks: Checks,
    cdhash: CdHash,
    current: Run,
}
/// Both apps, where they are now.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Both {
    new: Item,
    old: Option<Item>,
}
impl Work for Exchanges {
    type Made = Both;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(GOES_OVER.as_secs() + 5 * 60);
    fn work(self, outside: &mut dyn Outside) -> Result<Both, Refusal> {
        let Exchanging { ready, backup, .. } = &self.it;
        let staged = self.checks.check(outside, &ready.staged.at, &self.cdhash)?.item;
        if !ready.staged.is.is_still(&staged.is) {
            return refuse(ErrorCode::Stale, "Another app is where the new Deckhand was.");
        }
        // The app directory can be the same while its contents have been upgraded in place.
        if version_of(outside, &self.current)?.is_none_or(|current| current >= ready.version) {
            return refuse(ErrorCode::Stale, "The installed Deckhand is no longer known to be older than this update.");
        }
        let files = outside.files();
        let (new, old) =
            files.exchange(&staged, &ready.app).map_err(|not| Refusal::new(ErrorCode::NoAccess, format!("The new Deckhand can't take the place of the one that runs ({:?}).", not.why)))?;
        // (without that name it stays where it is, and is known there)
        let old = files.move_to(&old, backup).unwrap_or(old);
        Ok(Both { new, old: Some(old) })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Exchanged {
    it: Exchanging,
    request: RequestId,
    discard: Vec<(DocId, Count)>,
}
impl Step for Exchanged {
    type Came = Both;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Both, Refusal>) -> Outcome<Done> {
        if *cx.model[Updates].stage() != Stage::Exchanging(self.it.clone()) {
            return Ok(Done {}.into());
        }
        let never_left = cx.never_left();
        match &came {
            Ok(both) => {
                for (id, rev) in self.discard {
                    docs::discard_for_update(cx, id, rev);
                }
                // Something typed while the worker ran was not agreed to. Never close over it.
                let how = if cx.model[Docs].unsaved().next().is_none() { Relaunch::Closes } else { Relaunch::ByHand };
                installed(cx, &self.it, both.clone(), how);
            }
            // It never began, so all is as it was.
            Err(_) if never_left => cx.model[Updates].change(|it| it.stage = Stage::Ready(self.it.ready.clone())),
            Err(why) => {
                let why = Words::new(why.message());
                cx.model[Updates].change(|it| it.stage = Stage::Exchanging(Exchanging { why: Some(why), ..self.it.clone() }));
                soon(cx);
            }
        }
        cx.end_of(&self.request, &came.map(|_| Done {}));
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        // The exchange may have happened even though neither completion could be stored.
        soon(cx);
        cx.end_of::<Done>(&self.request, &Err(said.clone()));
    }
}
impl Unasked for Exchanged {
    fn is_for(&self) -> Option<on::EndOf> {
        Some(on::EndOf::of::<Done>(&self.request))
    }
    /// The user agreed to it for this window.
    fn still(&self, cx: &Cx<'_>) -> bool {
        let is_that = |it: &super::Window| it.program == self.it.window;
        cx.is_awaited::<Done>(&self.request)
            && *cx.model[Updates].stage() == Stage::Exchanging(self.it.clone())
            && cx.model.engine.window().is_some()
            && cx.model[Updates].window.get(&()).is_some_and(is_that)
            && cx.model[Docs].unsaved_revisions().eq(self.discard.iter().copied())
    }
}
fn installed(cx: &mut Cx<'_>, it: &Exchanging, both: Both, relaunch: Relaunch) {
    let (now, window, version) = (cx.now().mono, it.window, it.ready.version);
    cx.model[Updates].change(|row| {
        // (the one from before that has had its time)
        row.rubbish.extend(row.backup.take().map(|before| before.is.into()));
        row.backup = both.old.map(|is| Backup { is, starts: 0, window });
        row.stage = Stage::Installed(Installed { version, app: both.new, window, relaunch });
        row.later = false;
    });
    match relaunch {
        Relaunch::Closes => drop(cx.model[Updates].closing.insert((), Closing { is_told: false, until: now.after(CLOSES), again: now })),
        _ => by_hand(cx),
    }
    soon(cx);
    let latest = cx.model[Updates].window.get(&()).map(|it| it.program);
    latest.into_iter().for_each(|program| has_started(cx, program));
}

// ---- after one that nobody knows the end of

/// What has each of the three names.
#[derive(Debug, PartialEq)]
struct Finds([Place; 3]);
impl Work for Finds {
    type Made = [Option<Thing>; 3];
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let mut at = |place: &Place| outside.files().at(place, Last::Itself).map(|found| found.is);
        let [app, staged, backup] = &self.0;
        Ok([at(app)?, at(staged)?, at(backup)?])
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Found(Exchanging);
impl Step for Found {
    type Came = [Option<Thing>; 3];
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        if *cx.model[Updates].stage() != Stage::Exchanging(self.0.clone()) {
            return Ok(Done {}.into());
        }
        let Ok(found) = came else { return Ok(Done {}.into()) };
        match became(&self.0, &found) {
            Became::Installed(both) => installed(cx, &self.0, both, Relaunch::ByHand),
            Became::AsItWas => {
                cx.model[Updates].change(|it| it.stage = Stage::Ready(self.0.ready.clone()));
                if let Some(why) = self.0.why {
                    drops(cx, Some(why));
                }
            }
            Became::Unknown => cx.model[Updates].change(|it| {
                it.stage = Stage::Nothing;
                it.problem = Some(Words::new("While the update was being installed, something else has changed Deckhand's app. All was left as it is."));
            }),
        }
        soon(cx);
        Ok(Done {}.into())
    }
}
impl Unasked for Found {}
#[derive(Debug, Clone, PartialEq)]
enum Became {
    Installed(Both),
    AsItWas,
    Unknown,
}
fn became(it: &Exchanging, [app, staged, backup]: &[Option<Thing>; 3]) -> Became {
    let (new, old) = (&it.ready.staged, &it.ready.app);
    let is = |found: &Option<Thing>, item: &Item| found.as_ref().filter(|found| item.is.is_still(found)).cloned();
    if let Some(is_new) = is(app, new) {
        let its = [(staged, &new.at), (backup, &it.backup)].into_iter().find_map(|(found, at)| Some(Item { at: at.clone(), is: is(found, old)? }));
        return Became::Installed(Both { new: Item { at: old.at.clone(), is: is_new }, old: its });
    }
    if is(app, old).is_some() && is(staged, new).is_some() { Became::AsItWas } else { Became::Unknown }
}

// ---- opening the new one

fn by_hand(cx: &mut Cx<'_>) {
    cx.model[Updates].closing.remove(&());
    cx.model[Updates].change(|it| {
        if let Stage::Installed(is) = &mut it.stage {
            is.relaunch = Relaunch::ByHand;
            it.problem = Some(Words::new(&format!("Deckhand {} is installed. Quit Deckhand and open it again.", dotted(is.version))));
        }
    });
}
/// A window has come. The new app's is the first that isn't the one from before the exchange.
pub(super) fn has_started(cx: &mut Cx<'_>, program: ProcessId) {
    let mut goes = false;
    cx.model[Updates].change(|it| {
        if matches!(&it.stage, Stage::Installed(is) if is.window != program) {
            (it.stage, it.problem) = (Stage::Nothing, None);
        }
        if let Some(backup) = it.backup.as_mut().filter(|backup| backup.window != program) {
            (backup.window, backup.starts) = (program, backup.starts + 1);
            goes = backup.starts >= STARTS;
        }
        if goes {
            it.rubbish.extend(it.backup.take().map(|backup| backup.is.into()));
        }
    });
    if *cx.model[Updates].stage() == Stage::Nothing {
        cx.model[Updates].closing.remove(&());
    }
    if goes {
        soon(cx);
    }
}
fn closes(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let Some(closing) = cx.model[Updates].closing.get(&()).filter(|it| it.again <= now).cloned() else { return };
    let Stage::Installed(it) = cx.model[Updates].stage().clone() else { unreachable!("`check`") };
    // A successful `open` is not a window. Only `has_started` can end that wait successfully.
    if it.relaunch == Relaunch::Opened || cx.model[Docs].unsaved().next().is_some() {
        return by_hand(cx);
    }
    if !closing.is_told {
        let why = Line::new("Deckhand opens again as the new version.").expect("a line");
        // (without a window there is nobody to tell)
        let _ = cx.begin(on::call(None, CallWhat::CloseWindow(CloseWindow { why })), Told);
    }
    // (that its link is gone isn't enough: macOS would show the old one instead of opening the new one)
    if cx.runs(it.window) {
        if now >= closing.until {
            return by_hand(cx);
        }
        cx.model[Updates].closing.insert((), Closing { is_told: true, again: now.after(EVERY), ..closing });
        return;
    }
    let opens = program(cx, "/usr/bin/open", &[text_of(&it.app.at)], &Place::new("/").expect("a place"), OPENS);
    let begun = opens.and_then(|run| cx.begin(on::work(Opens { run }), HasOpened(it.window)));
    if begun.is_err() {
        return by_hand(cx);
    }
    cx.model[Updates].closing.remove(&());
    relaunches(cx, Relaunch::Opens);
}
fn relaunches(cx: &mut Cx<'_>, how: Relaunch) {
    cx.model[Updates].change(|row| {
        if let Stage::Installed(is) = &mut row.stage {
            is.relaunch = how;
        }
    });
}
#[derive(Debug, Clone, PartialEq)]
struct Told;
impl Step for Told {
    type Came = Done;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, _: Result<Done, Refusal>) -> Outcome<Done> {
        Ok(Done {}.into())
    }
}
impl Unasked for Told {}

const OPENS: Duration = Duration::from_secs(30);
#[derive(Debug, PartialEq)]
struct Opens {
    run: Run,
}
impl Work for Opens {
    type Made = ();
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(OPENS.as_secs() + 5);
    fn work(self, outside: &mut dyn Outside) -> Result<(), Refusal> {
        ran(outside, &self.run, "The new Deckhand can't be opened").map(drop)
    }
}
/// Of the update from this window.
#[derive(Debug, Clone, PartialEq)]
struct HasOpened(ProcessId);
impl HasOpened {
    fn is_it(&self, cx: &Cx<'_>) -> bool {
        matches!(cx.model[Updates].stage(), Stage::Installed(it) if it.window == self.0 && it.relaunch == Relaunch::Opens)
    }
}
impl Step for HasOpened {
    type Came = ();
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<Done> {
        // (its window can have come before this)
        if self.is_it(cx) {
            match came {
                Ok(()) => {
                    let until = cx.now().mono.after(OPENS);
                    cx.model[Updates].closing.insert((), Closing { is_told: true, until, again: until });
                    relaunches(cx, Relaunch::Opened);
                }
                Err(_) => by_hand(cx),
            }
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, _: &Refusal) {
        if self.is_it(cx) {
            by_hand(cx);
        }
    }
}
impl Unasked for HasOpened {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.is_it(cx)
    }
}

// ---- what is thrown away

pub(super) fn due(cx: &mut Cx<'_>) {
    closes(cx);
    let now = cx.now().mono;
    if cx.model[Updates].chores.get(&()).is_none_or(|at| *at > now) {
        return;
    }
    // (until it has ended: its step says when there is more to do)
    cx.model[Updates].chores.insert((), now.after(AGAIN));
    if let Stage::Exchanging(it) = cx.model[Updates].stage().clone() {
        // (whoever is at it says itself how it ended)
        if !cx.is_at_work(|step: &Exchanged| step.it == it) && !cx.is_queued(|step: &Exchanged| step.it == it) {
            let places = [&it.ready.app.at, &it.ready.staged.at, &it.backup].map(Place::clone);
            let _ = cx.begin(on::work(Finds(places)), Found(it));
        }
        return;
    }
    let updates = &cx.model[Updates];
    let run = updates.run.get(&()).cloned().expect("`start` has given it a name");
    let sweeps = Sweeps { data: cx.model.engine.data().clone(), but: run, rubbish: updates.attempt().rubbish };
    let _ = cx.begin(on::work(sweeps), Swept);
}
/// What nobody needs goes, and what earlier cores have left in the folder for downloads.
#[derive(Debug, PartialEq)]
struct Sweeps {
    /// The core's data.
    data: Place,
    /// This core's own.
    but: String,
    rubbish: Vec<Rubbish>,
}
impl Work for Sweeps {
    /// What is gone.
    type Made = Vec<Rubbish>;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(5 * 60);
    fn work(self, outside: &mut dyn Outside) -> Result<Vec<Rubbish>, Refusal> {
        let files = outside.files();
        let mut gone = vec![];
        for it in self.rubbish {
            if it.is.as_ref().is_none_or(|is| goes(files, &it.at, Some(is)).is_ok()) {
                gone.push(it);
            }
        }
        // (only if it is the folder itself, and this user's alone: else what is in it can be anybody's)
        let updates = files.at(&self.data, Last::Followed)?.real.inside(UPDATES).expect("a name");
        let folder = files.at(&updates, Last::Itself)?;
        if folder.is.is_some_and(|is| is.kind == Kind::Folder && is.mode & 0o077 == 0) {
            let mut after = None;
            loop {
                let page = files.page(&folder.real, after.as_ref(), 64)?;
                for (way, _) in page.entries.iter().filter(|(way, _)| way.text() != Some(&self.but)) {
                    if let Some(at) = way.from(&folder.real) {
                        // (what stays is tried again by the next core)
                        let _ = goes(files, &at, None);
                    }
                }
                after = page.more;
                if after.is_none() {
                    break;
                }
            }
        }
        Ok(gone)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Swept;
impl Step for Swept {
    type Came = Vec<Rubbish>;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Vec<Rubbish>, Refusal>) -> Outcome<Done> {
        let gone = came.unwrap_or_default();
        cx.model[Updates].change(|it| it.rubbish.retain(|it| !gone.contains(it)));
        let now = cx.now().mono;
        if cx.model[Updates].attempt().rubbish.is_empty() && !matches!(cx.model[Updates].stage(), Stage::Exchanging(_)) {
            cx.model[Updates].chores.remove(&());
        } else {
            cx.model[Updates].chores.insert((), now.after(release::TICK));
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Swept {}
