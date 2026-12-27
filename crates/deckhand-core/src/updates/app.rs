//! Which app the window runs from, and whether that can be replaced. **It is never this core's own:** that is a copy that the launcher
//! has put elsewhere.

use std::time::Duration;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    caller::Caller,
    command::desk::Done,
    error::{ErrorCode, Refusal},
    version::Release,
};

use super::{Stage, Updates, exchange, refuse, release};
use crate::{
    engine::{
        Cx, LinkId, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Peer, Pool, ProcessId, Run, Work,
            files::{Item, Kind, Last},
            git::{AFTER, End, Ran},
        },
        on,
    },
    launch::{self, Env, For, Program, ToRun},
    model::place::Place,
};

/// When it couldn't be told, for example since nobody knows the user's environment yet.
const AGAIN: Duration = Duration::from_secs(30);
const LOOKS: Duration = Duration::from_secs(10);

pub(super) const A_DEVELOPMENT_BUILD: &str = "This is a development build: it isn't updated.";

/// The window that came last.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Window {
    pub program: ProcessId,
    /// Its file, once the system has said it.
    exe: Option<Place>,
    pub app: Option<App>,
    /// When somebody looks (again), as long as `app` isn't known.
    pub again: Moment,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct App {
    /// `None`: a development build.
    pub version: Option<Release>,
    pub is: Result<Item, Cannot>,
}
/// Why it can't be replaced.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Cannot {
    Translocated,
    NoApp,
    Checkout,
    DiskImage,
    Folder,
    App,
}
impl Cannot {
    pub fn says(self) -> &'static str {
        match self {
            Self::Translocated => {
                "macOS runs this copy from a temporary place that can only be read (App Translocation). Move Deckhand to Applications with Finder, open it from there, and then update."
            }
            Self::NoApp => "Deckhand's window doesn't run from an app.",
            Self::Checkout => "This is a development build in a checkout: build it again instead.",
            Self::DiskImage => "Deckhand runs from a disk image that can only be read. Copy it to Applications, open it from there, and then update.",
            Self::Folder => "You can't write to the folder that Deckhand's app is in.",
            Self::App => "You can't write to Deckhand's app.",
        }
    }
}

/// The app that a program is the main one of, or of which it would be.
fn app_of(exe: &Place) -> Option<Place> {
    let macos = exe.folder().filter(|it| it.name() == "MacOS")?;
    let contents = macos.folder().filter(|it| it.name() == "Contents")?;
    contents.folder().filter(|it| it.name().len() > ".app".len() && it.name().ends_with(".app"))
}

/// A program of the system's, for a worker. It has little of the user's environment, and how they reach the network.
pub(super) fn program(cx: &Cx<'_>, program: &str, args: &[&str], folder: &Place, within: Duration) -> Result<Run, Refusal> {
    let proxies = ["http_proxy", "https_proxy", "HTTPS_PROXY", "all_proxy", "ALL_PROXY", "no_proxy", "NO_PROXY"];
    let is_for = For::Nobody { path: None, passes: proxies.map(String::from).into() };
    let program = Program::At(Place::new(program).expect("a whole path"));
    let args = args.iter().map(|it| it.to_string()).collect();
    launch::run(cx, ToRun { program, args, folder: folder.clone(), env: Env { is_for, sets: Default::default() }, within })
}
/// What it said, if it did all that it was to do. `what`: that didn't work.
pub(super) fn ran(outside: &mut dyn Outside, run: &Run, what: &str) -> Result<Ran, Refusal> {
    let ran = outside.run(run)?;
    match ran.end {
        End::Code(0) => Ok(ran),
        End::TimeUp => refuse(ErrorCode::Timeout, format!("{what}: it took too long.")),
        End::Stopped => refuse(ErrorCode::Cancelled, format!("{what}: it was stopped.")),
        End::Code(_) | End::Signal(_) => refuse(ErrorCode::ProgramFailed, format!("{what}.")),
    }
}
pub(super) fn text_of(place: &Place) -> &str {
    place.path().to_str().expect("a place is text")
}

/// A window has connected.
pub(super) fn came(cx: &mut Cx<'_>, link: LinkId) {
    let Some((_, it)) = cx.model.engine.links().find(|(id, it)| **id == link && it.caller == Some(Caller::UserHere {})) else { return };
    let Peer::Program { line, .. } = &it.peer else { return };
    let Some(program) = line.first().copied() else { return };
    let (now, updates) = (cx.now().mono, &mut cx.model[Updates]);
    if updates.window.get(&()).is_some_and(|it| it.program == program) {
        return;
    }
    updates.window.insert((), Window { program, exe: None, app: None, again: now });
    updates.ticks.insert((), now.after(release::FIRST));
    exchange::has_started(cx, program);
}
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let Some(window) = cx.model[Updates].window.get(&()).filter(|it| it.app.is_none() && it.again <= now).cloned() else { return };
    if cx.model.engine.window().is_none() {
        return;
    }
    cx.model[Updates].window.change(&()).expect("just seen").again = now.after(AGAIN);
    // (an error is one that a later try doesn't have, like an environment that isn't known yet)
    let _ = match &window.exe {
        None => asks_which(cx, window.program),
        Some(exe) => asks_how(cx, window.program, exe),
    };
}

fn asks_which(cx: &mut Cx<'_>, window: ProcessId) -> Result<(), Refusal> {
    let root = Place::new("/").expect("a place");
    let run = program(cx, "/bin/ps", &["-o", "comm=", "-p", &window.pid.to_string()], &root, LOOKS)?;
    cx.begin(on::work(Names { run }), Named(window))
}
/// The file of a program.
#[derive(Debug, PartialEq)]
struct Names {
    run: Run,
}
impl Work for Names {
    type Made = Place;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(LOOKS.as_secs() + AFTER.as_secs() + 1);
    fn work(self, outside: &mut dyn Outside) -> Result<Place, Refusal> {
        let said = ran(outside, &self.run, "Nobody can tell which program the window is")?.said;
        let name = str::from_utf8(&said).ok().map(|name| name.trim_end_matches('\n'));
        name.and_then(|name| Place::new(name).ok()).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "The window's program has no whole path."))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Named(ProcessId);
impl Step for Named {
    type Came = Place;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Place, Refusal>) -> Outcome<Done> {
        // (that number can be another program's by now)
        let is_there = cx.runs(self.0);
        let now = cx.now().mono;
        if let (Ok(exe), Some(window)) = (came, of(cx, self.0).filter(|_| is_there)) {
            (window.exe, window.again) = (Some(exe), now);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Named {
    fn still(&self, cx: &Cx<'_>) -> bool {
        cx.runs(self.0)
    }
}
/// The window, if it is still this one: what comes late of an earlier one says nothing of this.
fn of<'a>(cx: &'a mut Cx<'_>, program: ProcessId) -> Option<&'a mut Window> {
    let is_it = cx.model[Updates].window.get(&()).is_some_and(|it| it.program == program);
    is_it.then(|| cx.model[Updates].window.change(&()).expect("just seen"))
}

pub(super) fn asks_version(cx: &Cx<'_>, app: &Place) -> Result<Run, Refusal> {
    let plist = format!("{}/Contents/Info.plist", text_of(app));
    program(cx, "/usr/libexec/PlistBuddy", &["-c", "Print :CFBundleShortVersionString", &plist], &Place::new("/").expect("a place"), LOOKS)
}
pub(super) fn version_of(outside: &mut dyn Outside, run: &Run) -> Result<Option<Release>, Refusal> {
    let version = outside.run(run)?;
    Ok(str::from_utf8(&version.said).ok().filter(|_| version.end == End::Code(0)).and_then(|it| Release::parse(it.trim())))
}
fn asks_how(cx: &mut Cx<'_>, window: ProcessId, exe: &Place) -> Result<(), Refusal> {
    let root = Place::new("/").expect("a place");
    // (its version is of use also if it can't be replaced: the user hears of a newer one)
    let its = app_of(exe).map(|app| -> Result<Its, Refusal> {
        let parent = app.folder().expect("an app is in a folder");
        let test = |place: &Place| program(cx, "/bin/test", &["-w", text_of(place)], &root, LOOKS);
        let version = asks_version(cx, &app)?;
        Ok(Its { version, writes: [test(&parent)?, test(&app)?], parent, app })
    });
    let looks = Looks { is_translocated: text_of(exe).contains("/AppTranslocation/"), its: its.transpose()? };
    cx.begin(on::work(looks), Known(window))
}
/// What there is to know of an app.
#[derive(Debug, PartialEq)]
struct Looks {
    is_translocated: bool,
    its: Option<Its>,
}
#[derive(Debug, PartialEq)]
struct Its {
    app: Place,
    parent: Place,
    version: Run,
    /// To the folder, and to the app.
    writes: [Run; 2],
}
impl Work for Looks {
    type Made = App;
    const POOL: Pool = Pool::Programs;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(3 * LOOKS.as_secs() + 10);
    fn work(self, outside: &mut dyn Outside) -> Result<App, Refusal> {
        let Some(Its { app, parent, version, writes }) = self.its else { return Ok(App { version: None, is: Err(Cannot::NoApp) }) };
        let version = version_of(outside, &version)?;
        let found = outside.files().at(&app, Last::Followed)?;
        let Some(is) = found.is.filter(|is| is.kind == Kind::Folder) else { return refuse(ErrorCode::NotFound, "The window's app isn't there any more.") };
        let is_checkout =
            parent.name() == "build" && parent.folder().and_then(|it| it.inside("build.sh")).is_some_and(|script| outside.files().at(&script, Last::Followed).is_ok_and(|it| it.is.is_some()));
        let mut can_write = |run: &Run| outside.run(run).map(|ran| ran.end == End::Code(0));
        let [to_folder, to_app] = [can_write(&writes[0])?, can_write(&writes[1])?];
        let is = match (to_folder, to_app) {
            _ if self.is_translocated => Err(Cannot::Translocated),
            _ if is_checkout => Err(Cannot::Checkout),
            (false, _) if found.real.path().starts_with("/Volumes") => Err(Cannot::DiskImage),
            (false, _) => Err(Cannot::Folder),
            (_, false) => Err(Cannot::App),
            (true, true) => Ok(Item { at: found.real, is }),
        };
        Ok(App { version, is })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Known(ProcessId);
impl Step for Known {
    type Came = App;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<App, Refusal>) -> Outcome<Done> {
        if let (Ok(app), Some(window)) = (came, of(cx, self.0)) {
            window.app = Some(app.clone());
            is_another(cx, &app);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Known {}

/// What was got ready for another app, or for this one as it was, is for nobody.
fn is_another(cx: &mut Cx<'_>, app: &App) {
    let (its, version) = match cx.model[Updates].stage() {
        Stage::Downloading(it) => (&it.app, it.version),
        Stage::Ready(it) => (&it.app, it.version),
        Stage::Nothing | Stage::Exchanging(_) | Stage::Installed(_) => return,
    };
    let is_it = app.is.as_ref().is_ok_and(|is| is.at == its.at && its.is.is_still(&is.is));
    if !is_it || app.version.is_none_or(|is| is >= version) {
        exchange::drops(cx, None);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_app_is_known_by_where_its_program_is() {
        let of = |exe: &str| app_of(&Place::new(exe).unwrap()).map(|app| text_of(&app).to_owned());
        assert_eq!(of("/Applications/Deckhand.app/Contents/MacOS/deckhand").as_deref(), Some("/Applications/Deckhand.app"));
        assert_eq!(of("/Users/ada/Apps/My desk.app/Contents/MacOS/deckhand").as_deref(), Some("/Users/ada/Apps/My desk.app"), "another name, elsewhere");
        for no in ["/usr/local/bin/deckhand", "/x/Deckhand.app/Contents/Resources/deckhand", "/x/Deckhand/Contents/MacOS/deckhand", "/x/.app/Contents/MacOS/deckhand", "/Contents/MacOS/x"] {
            assert_eq!(of(no), None, "{no}");
        }
    }
}
