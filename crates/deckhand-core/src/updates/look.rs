//! Looking for a newer release: by itself now and then, and when the user asks.

use std::time::Duration;

use deckhand_protocol::{
    command::desk::{Done, UpdateCheck},
    error::{ErrorCode, Refusal},
    version::Release,
};

use super::{
    Stage, Updates, app, change_checks,
    fetch::{self, Folder},
    is_ours, refuse,
    release::{self, JSON_MAX, Offer},
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Run, Work, files::Over},
        on,
    },
    model::{Model, place::Words},
};

const ANSWER: &str = "release.json";
/// For all of it, a try to connect among it.
const GETS: Duration = Duration::from_secs(60);
/// The user's own waits longer than the look can take.
const WAITS: Duration = Duration::from_secs(3 * 60);

pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now();
    if cx.model.engine.window().is_none() || cx.model[Updates].ticks.get(&()).is_none_or(|at| *at > now.mono) {
        return;
    }
    cx.model[Updates].ticks.insert((), now.mono.after(release::TICK));
    let is_time = cx.model[Updates].checks.get(&()).cloned().unwrap_or_default().are_due(now.wall);
    if is_time && is_ours(cx).is_ok() && cx.model[Updates].looks.is_empty() {
        // (what keeps it from beginning now doesn't at the next tick, and nobody asked)
        let _ = version(cx.model).and_then(|version| begin(cx, version));
    }
}
/// That of the window's app: what is newer than this is new.
fn version(model: &Model) -> Result<Release, Refusal> {
    match model[Updates].app() {
        None => refuse(ErrorCode::NotNow, "Deckhand is still finding out which app its window runs from. Try again in a moment."),
        Some(app) => app.version.ok_or_else(|| Refusal::new(ErrorCode::NotNow, app::A_DEVELOPMENT_BUILD)),
    }
}
fn begin(cx: &mut Cx<'_>, version: Release) -> Result<(), Refusal> {
    let folder = Folder::new(cx);
    let gets = fetch::gets(cx, version, release::LATEST, (ANSWER, JSON_MAX, GETS), &folder)?;
    let work = folder.name().to_owned();
    cx.begin(on::work(Looks { folder, gets }), Looked(work.clone()))?;
    cx.model[Updates].looks.insert((), work);
    let now = cx.now().wall;
    change_checks(cx, |checks| checks.tried = Some(now));
    Ok(())
}

/// Asks GitHub which release is the newest.
#[derive(Debug, PartialEq)]
pub(super) struct Looks {
    folder: Folder,
    pub gets: Run,
}
impl Work for Looks {
    type Made = Offer;
    const POOL: Pool = Pool::Network;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(GETS.as_secs() + 30);
    fn work(self, outside: &mut dyn Outside) -> Result<Offer, Refusal> {
        self.folder.with(outside, |outside, folder| {
            app::ran(outside, &self.gets, "GitHub didn't answer, or this machine is offline")?;
            let answer = outside.files().read(&folder.inside(ANSWER).expect("a name"), JSON_MAX as usize + 1, Over::Head)?;
            release::read(&answer.bytes).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("There is no update: {why}.")))
        })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Looked(String);
impl Step for Looked {
    type Came = Offer;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Offer, Refusal>) -> Outcome<Done> {
        if cx.model[Updates].looks.get(&()) != Some(&self.0) {
            return Ok(Done {}.into());
        }
        cx.model[Updates].looks.remove(&());
        let by_hand = cx.waiting::<ByHand>().next().is_some();
        let says = came.map(|offer| found(cx, offer, by_hand));
        if let (Err(why), true) = (&says, by_hand) {
            let why = Words::new(why.message());
            cx.model[Updates].change(|it| {
                if !matches!(it.stage, Stage::Installed(_)) {
                    it.problem = Some(why)
                }
            });
        }
        cx.end(&says, |_: &ByHand| true);
        Ok(Done {}.into())
    }
}
impl Unasked for Looked {}

/// The newest release. One that is on its way, or ready, stays: a newer one is offered once that one runs.
fn found(cx: &mut Cx<'_>, offer: Offer, by_hand: bool) {
    let (now, version) = (cx.now().wall, offer.version);
    change_checks(cx, |checks| {
        checks.worked = Some(now);
        // (asked by hand, they want to know of it after all)
        checks.skips = checks.skips.filter(|skips| !by_hand || *skips != version);
    });
    cx.model[Updates].change(|it| {
        let is_another = it.offer.as_ref().is_none_or(|before| before.version != version);
        it.later &= !by_hand;
        // (what is said of one that is installed is still so)
        if !matches!(it.stage, Stage::Installed(_)) {
            it.problem = None;
        }
        if it.stage == Stage::Nothing {
            it.later &= !is_another;
            it.offer = Some(offer);
        }
    });
}

impl Handle<Updates> for UpdateCheck {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        is_ours(cx)?;
        let version = version(cx.model)?;
        if cx.model[Updates].looks.is_empty() {
            begin(cx, version)?;
        }
        cx.wait(on::word(WAITS), ByHand)
    }
}
/// The user has asked, so they hear what came of it.
#[derive(Debug, Clone, PartialEq)]
struct ByHand;
impl Step for ByHand {
    type Came = Result<(), Refusal>;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Done> {
        came??;
        Ok(Done {}.into())
    }
}
