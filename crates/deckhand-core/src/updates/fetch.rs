//! Getting a release: first reserve its place beside the app and record that directory's identity. Only then can a worker put anything in it.

use std::{
    io::{self, Read},
    time::Duration,
};

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::desk::{Done, UpdateDownload},
    error::{ErrorCode, Refusal},
    version::Release,
};
use deckhand_release::{Digest, PublicKey};
use serde::{Deserialize, Serialize};

use super::{
    Stage, Updates,
    app::{program, ran, text_of},
    bundle::{self, APP, Checks},
    exchange, is_ours, refuse,
    release::{Offer, SMALL_MAX, dotted, of_release, sum_of, zip_name},
};
use crate::{
    engine::{
        Cx, GivenUp, Handle, Outcome, Step, Unasked,
        io::{
            Effect, Outside, Pool, Run, Work,
            files::{Chat, Files, Hitch, Item, Kind, Last, Listed, New, NewFolder, NotDone, Over, Reach, Thing, folders_above, not_made},
        },
        on,
    },
    model::place::{Place, Words},
};

/// How often somebody looks how far the download is.
const EVERY: Duration = Duration::from_secs(1);
const GETS: Duration = Duration::from_secs(60);
const GETS_ZIP: Duration = Duration::from_secs(30 * 60);
/// For what goes over all of an app: unpacking it, copying it, looking at its signature.
pub(super) const GOES_OVER: Duration = Duration::from_secs(10 * 60);
/// What the new app is called before the exchange, and the old one after it, until it has another name.
pub(super) const STAGED: &str = ".deckhand-update-";

/// It is being got.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Downloading {
    pub version: Release,
    /// That it is to be exchanged with.
    pub app: Item,
    pub staged: Place,
    /// Only after exclusive creation. A name alone never says that something is ours.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ours: Option<Thing>,
}
/// It has been got.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Ready {
    pub version: Release,
    pub app: Item,
    pub staged: Item,
    /// What its signature names. It is looked at once more before the exchange.
    pub cdhash: String,
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Progress {
    zip: Place,
    size: u64,
    got: u64,
    pub again: Moment,
}
impl Progress {
    pub fn per_cent(&self) -> u8 {
        u8::try_from(self.got.min(self.size) * 100 / self.size.max(1)).expect("at most 100")
    }
}

/// A folder for one job: `<data>/updates/<this core's>/<its own>`. Each is this user's alone. Whatever an earlier core has left there is
/// thrown away, and that is all that ever is.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Folder {
    data: Place,
    names: [String; 3],
}
pub(super) const UPDATES: &str = "updates";
impl Folder {
    pub fn new(cx: &mut Cx<'_>) -> Self {
        let run = cx.model[Updates].run.get(&()).cloned().expect("`start` has given it a name");
        Self { data: cx.model.engine.data().clone(), names: [UPDATES.into(), run, cx.nonce()] }
    }
    pub fn name(&self) -> &str {
        &self.names[2]
    }
    /// As it is named, for whoever starts a program in it.
    pub fn place(&self) -> Place {
        self.data.inside(&self.names.join("/")).expect("three names")
    }
    /// Makes it, does this in it, by its real place, and throws it away.
    pub fn with<T>(&self, outside: &mut dyn Outside, does: impl FnOnce(&mut dyn Outside, &Place) -> Result<T, Refusal>) -> Result<T, Refusal> {
        let folder = self.make(outside.files())?;
        let did = does(outside, &folder);
        // (what can't be thrown away now, the next core throws away)
        let _ = goes(outside.files(), &folder, None);
        did
    }
    fn make(&self, files: &mut dyn Files) -> Result<Place, Refusal> {
        let private = |why: &str| Refusal::new(ErrorCode::NoAccess, format!("There is no private folder for the download: {why}."));
        folders_above(files, &self.data.inside(UPDATES).expect("a name")).1.map_err(|not| not_made(UPDATES, &not))?;
        let mut at = files.at(&self.data, Last::Followed)?.real;
        for name in &self.names {
            at = at.inside(name).expect("a name");
            match files.make(&at, &New::Folder(NewFolder { mode: 0o700, files: vec![] })) {
                Ok(_) => {}
                Err(NotDone { why: Hitch::Taken, left: None }) if name != self.name() => {
                    let is = files.at(&at, Last::Itself)?.is.ok_or_else(|| private("it went right away"))?;
                    if is.kind != Kind::Folder || is.mode & 0o077 != 0 {
                        return Err(private("something else has its name, or others can get at it"));
                    }
                }
                Err(not) => return Err(not_made(name, &not)),
            }
        }
        Ok(at)
    }
}
/// It and all that is in it goes for good. Nothing is no error.
pub(super) fn goes(files: &mut dyn Files, at: &Place, only: Option<&Thing>) -> Result<(), Refusal> {
    let found = files.at(at, Last::Itself)?;
    let Some(is) = found.is else { return Ok(()) };
    if only.is_some_and(|ours| !ours.is_still(&is)) {
        return Ok(());
    }
    let item = Item { at: found.real, is };
    let what = if item.is.kind == Kind::Folder {
        let listed = files.list(&item.at, &Reach { entries: 4 * bundle::ENTRIES_MAX, depth: bundle::DEEP, enters: &|_| true })?;
        if !item.is.is_still(&listed.item.is) {
            return refuse(ErrorCode::Conflict, format!("{} changed before it could be thrown away.", at.name()));
        }
        listed
    } else {
        Listed::only(item)
    };
    files.remove(&what).map_err(|not| Refusal::new(ErrorCode::NoAccess, format!("{} can't be thrown away ({:?}).", at.name(), not.why)))
}

/// A download, by this machine's curl. It reads none of the user's settings for it, sends nothing about them, and goes nowhere but over https.
/// `to`: the file's name, its size at most, and the time that it may take.
pub(super) fn gets(cx: &Cx<'_>, version: Release, address: &str, (to, size, within): (&str, u64, Duration), folder: &Folder) -> Result<Run, Refusal> {
    let (size, time, who) = (size.to_string(), within.as_secs().to_string(), format!("Deckhand/{}", dotted(version)));
    let mut args = vec!["-q", "--silent", "--show-error", "--fail", "--location", "--max-redirs", "5", "--proto", "=https", "--proto-redir", "=https"];
    args.extend(["--max-filesize", &size, "--connect-timeout", "20", "--max-time", &time, "--user-agent", &who, "--output", to, "--", address]);
    program(cx, "/usr/bin/curl", &args, &folder.place(), within + Duration::from_secs(10))
}

impl Handle<Updates> for UpdateDownload {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        is_ours(cx)?;
        match cx.model[Updates].stage() {
            Stage::Nothing => {}
            Stage::Downloading(_) | Stage::Ready(_) => return Ok(Done {}.into()),
            Stage::Exchanging(_) | Stage::Installed(_) => return refuse(ErrorCode::Busy, "An update is being installed."),
        }
        let Some(offer) = cx.model[Updates].offered().cloned() else { return refuse(ErrorCode::NotNow, "No update is offered.") };
        if !offer.is_signed {
            return refuse(ErrorCode::NotNow, "This release has no signature, so it isn't installed. Get it from its page.");
        }
        let app = cx.model[Updates].app().expect("an offer is newer than its version").is.clone();
        begin(cx, offer, app.map_err(|why| Refusal::new(ErrorCode::NotNow, why.says()))?)?;
        Ok(Done {}.into())
    }
}
fn begin(cx: &mut Cx<'_>, offer: Offer, app: Item) -> Result<(), Refusal> {
    let folder = Folder::new(cx);
    let (at, name, version) = (folder.place(), zip_name(offer.version), offer.version);
    let parent = app.at.folder().expect("an app is in a folder");
    let staged = parent.inside(&format!("{STAGED}{}-{}.app", dotted(version), cx.nonce())).ok_or_else(|| Refusal::new(ErrorCode::NoAccess, "The folder of Deckhand's app has too long a name."))?;
    let get = |to: &str, ending: &str, size, within| gets(cx, version, &offer.address(ending), (to, size, within), &folder);
    let small = |to: &str, ending: &str| get(to, ending, SMALL_MAX, GETS);
    let goes_over = |what: &str, args: &[&str]| program(cx, what, args, &at, GOES_OVER);
    let (unpacked, staged_text) = (format!("{UNPACKED}/{APP}"), text_of(&staged));
    let work = Gets {
        sig: small(SIG, ".sig")?,
        sum: offer.has_sum.then(|| small(SUM, ".sha256")).transpose()?,
        zip: get(&name, "", offer.size, GETS_ZIP)?,
        unpacks: goes_over("/usr/bin/ditto", &["-x", "-k", &name, UNPACKED])?,
        // (what others may write is nobody's to have written: their `umask` can have left that)
        narrows: [goes_over("/bin/chmod", &["-R", "go-w", UNPACKED])?, goes_over("/bin/chmod", &["-R", "go-w", staged_text])?],
        unpacked: Checks::of(cx, &at.inside(&unpacked).expect("two names"), version)?,
        copies: goes_over("/usr/bin/ditto", &[&unpacked, staged_text])?,
        // (macOS asks nobody anew about an app that was checked here)
        clears: goes_over("/usr/bin/xattr", &["-d", "-r", "com.apple.quarantine", staged_text])?,
        copied: Checks::of(cx, &staged, version)?,
        to: Downloading { version, app, staged, ours: None },
        key: key(),
        size: offer.size,
        folder,
    };
    let (to, zip) = (work.to.clone(), at.inside(&name).expect("a name"));
    cx.begin(on::work(Reserves(work)), Reserved(to.clone()))?;
    let again = cx.now().mono.after(EVERY);
    let updates = &mut cx.model[Updates];
    updates.progress.insert((), Progress { zip, size: offer.size, got: 0, again });
    updates.change(|it| (it.stage, it.problem, it.later) = (Stage::Downloading(to), None, false));
    Ok(())
}
/// What releases are signed with.
fn key() -> PublicKey {
    #[cfg(test)]
    return super::proofs::key().public();
    #[cfg(not(test))]
    PublicKey::of_releases()
}

const SIG: &str = "app.sig";
const SUM: &str = "app.sha256";
const UNPACKED: &str = "unpacked";
#[derive(Debug, PartialEq)]
pub(super) struct Gets {
    folder: Folder,
    pub to: Downloading,
    size: u64,
    key: PublicKey,
    pub sig: Run,
    pub sum: Option<Run>,
    pub zip: Run,
    pub unpacks: Run,
    /// What was unpacked, and what was copied.
    pub narrows: [Run; 2],
    pub unpacked: Checks,
    pub copies: Run,
    pub clears: Run,
    pub copied: Checks,
}
/// If interrupted before the reply, at most an empty folder is left, never an unrecorded app.
#[derive(Debug, PartialEq)]
struct Reserves(Gets);
impl Work for Reserves {
    type Made = Gets;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Writes;
    const AT_MOST: Duration = Duration::from_secs(10);
    fn work(self, outside: &mut dyn Outside) -> Result<Gets, Refusal> {
        let mut work = self.0;
        let at = &work.to.staged;
        let made = outside.files().make(at, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(|not| not_made(at.name(), &not))?;
        work.to.ours = Some(made.is);
        Ok(work)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Reserved(Downloading);
impl Step for Reserved {
    type Came = Gets;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Gets, Refusal>) -> Outcome<Done> {
        let work = came?;
        let to = work.to.clone();
        if !self.still(cx) {
            exchange::throws_away(cx, to);
        } else {
            cx.model[Updates].change(|it| it.stage = Stage::Downloading(to.clone()));
            // The engine puts the identity on the drive before the worker can act.
            if let Err(why) = cx.begin(on::work(work), Got(to)) {
                exchange::drops(cx, Some(Words::new(why.message())));
            }
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        Got(self.0).given_up(cx, why, said);
    }
}
impl Unasked for Reserved {
    fn still(&self, cx: &Cx<'_>) -> bool {
        *cx.model[Updates].stage() == Stage::Downloading(self.0.clone())
    }
}
impl Work for Gets {
    type Made = Ready;
    const POOL: Pool = Pool::Network;
    const EFFECT: Effect = Effect::Acts;
    const AT_MOST: Duration = Duration::from_secs(2 * 60 * 60);
    fn work(self, outside: &mut dyn Outside) -> Result<Ready, Refusal> {
        self.folder.clone().with(outside, |outside, folder| self.all(outside, folder))
    }
}
impl Gets {
    fn all(self, outside: &mut dyn Outside, folder: &Place) -> Result<Ready, Refusal> {
        let Downloading { version, app, staged, ours } = self.to;
        let (name, at) = (zip_name(version), |name: &str| folder.inside(name).expect("a name"));
        ran(outside, &self.sig, "The signature can't be downloaded")?;
        if let Some(sum) = &self.sum {
            ran(outside, sum, "The checksum can't be downloaded")?;
        }
        ran(outside, &self.zip, "The update can't be downloaded")?;

        let digest = Digest::of(Parts { file: outside.files().chat(&at(&name), folder)?, at: 0 }).map_err(|_| Refusal::new(ErrorCode::NotReadable, "The download can't be read."))?;
        if digest.size() != self.size {
            return wrong(format!("The download has {} bytes, and the release says {}", digest.size(), self.size));
        }
        if self.sum.is_some() {
            match sum_of(&small(outside, &at(SUM))?, &name) {
                None => return wrong("The checksum is of another file"),
                Some(sum) if sum != digest.sha256() => return wrong("The download isn't what its checksum says"),
                Some(_) => {}
            }
        }
        let cdhash = self.key.check_app(of_release(version), &digest, &small(outside, &at(SIG))?).or_else(|why| wrong(format!("The download can't be trusted: {why}")))?;

        // It is what was signed. All that is looked at from here on keeps it from being unpacked as something else.
        bundle::check_names(&mut Parts { file: outside.files().chat(&at(&name), folder)?, at: 0 }, digest.size()).or_else(wrong)?;
        let into = at(UNPACKED);
        outside.files().make(&into, &New::Folder(NewFolder { mode: 0o700, files: vec![] })).map_err(|not| not_made(UNPACKED, &not))?;
        ran(outside, &self.unpacks, "The update can't be unpacked")?;
        ran(outside, &self.narrows[0], "The update can't be unpacked")?;
        let all = outside.files().page(&into, None, 2)?;
        if all.more.is_some() || !matches!(&all.entries[..], [(only, _)] if only.text() == Some(APP)) {
            return wrong(format!("The update holds something else than {APP}"));
        }
        self.unpacked.check(outside, &into.inside(APP).expect("a name"), &cdhash)?;

        let ours = ours.expect("reserved before copying");
        let changed = || Refusal::new(ErrorCode::Stale, "Something else has taken the new Deckhand's place.");
        if !outside.files().at(&staged, Last::Itself)?.is.is_some_and(|is| ours.is_still(&is)) {
            return Err(changed());
        }
        ran(outside, &self.copies, "The new Deckhand can't be put beside the one that runs")?;
        // (nothing to clear is an error, too)
        outside.run(&self.clears)?;
        ran(outside, &self.narrows[1], "The new Deckhand can't be put beside the one that runs")?;
        let copy = self.copied.check(outside, &staged, &cdhash)?;
        if !ours.is_still(&copy.item.is) {
            return Err(changed());
        }
        // The checked tree and its name must last before the row can say Ready.
        outside.files().keep(&copy).map_err(|not| Refusal::new(ErrorCode::NoAccess, format!("The disk couldn't keep the new Deckhand ({:?}).", not.why)))?;
        Ok(Ready { version, app, staged: copy.item, cdhash: cdhash.to_string() })
    }
}
fn wrong<T>(why: impl Into<String>) -> Result<T, Refusal> {
    refuse(ErrorCode::NotReadable, why.into() + ".")
}
fn small(outside: &mut dyn Outside, at: &Place) -> Result<String, Refusal> {
    let read = outside.files().read(at, SMALL_MAX as usize, Over::Refuse)?;
    String::from_utf8(read.bytes).or_else(|_| wrong(format!("{} isn't text", at.name())))
}
/// A file, piece by piece: it can be a gigabyte.
pub(super) struct Parts<'a> {
    file: Box<dyn Chat + 'a>,
    at: u64,
}
impl Read for Parts<'_> {
    fn read(&mut self, into: &mut [u8]) -> io::Result<usize> {
        let part = self.file.part(self.at, into.len()).map_err(|why| io::Error::other(why.message().to_owned()))?;
        into[..part.len()].copy_from_slice(&part);
        self.at += part.len() as u64;
        Ok(part.len())
    }
}
impl bundle::Seeks for Parts<'_> {
    fn to(&mut self, at: u64) {
        self.at = at;
    }
}

/// It is there, or isn't.
#[derive(Debug, Clone, PartialEq)]
struct Got(Downloading);
impl Step for Got {
    type Came = Ready;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Ready, Refusal>) -> Outcome<Done> {
        let is_wanted = *cx.model[Updates].stage() == Stage::Downloading(self.0.clone());
        match came {
            Ok(ready) if is_wanted => {
                cx.model[Updates].progress.remove(&());
                cx.model[Updates].change(|it| it.stage = Stage::Ready(ready));
                // (else a power cut would have it got once more)
                cx.lasts();
            }
            Err(why) if is_wanted => exchange::drops(cx, Some(Words::new(why.message()))),
            // (it was for another app, or another offer)
            _ => exchange::throws_away(cx, self.0),
        }
        Ok(Done {}.into())
    }
    fn given_up(self, cx: &mut Cx<'_>, _: GivenUp, said: &Refusal) {
        // Both attempts to store the result failed. This unit is owed, not undone.
        if self.still(cx) {
            exchange::drops(cx, Some(Words::new(said.message())));
        }
    }
}
impl Unasked for Got {
    fn still(&self, cx: &Cx<'_>) -> bool {
        *cx.model[Updates].stage() == Stage::Downloading(self.0.clone())
    }
}

/// How far it is.
pub(super) fn due(cx: &mut Cx<'_>) {
    let now = cx.now().mono;
    let Some(it) = cx.model[Updates].progress.change(&()).filter(|it| it.again <= now) else { return };
    it.again = now.after(EVERY);
    let zip = it.zip.clone();
    // (without room for it nobody hears how far it is, and that is all)
    let _ = cx.begin(on::work(Sizes { zip: zip.clone() }), Sized(zip));
}
#[derive(Debug, PartialEq)]
struct Sizes {
    zip: Place,
}
impl Work for Sizes {
    type Made = u64;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(5);
    fn work(self, outside: &mut dyn Outside) -> Result<u64, Refusal> {
        Ok(outside.files().at(&self.zip, Last::Itself)?.is.map_or(0, |is| is.size))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Sized(Place);
impl Step for Sized {
    type Came = u64;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<u64, Refusal>) -> Outcome<Done> {
        if let (Ok(got), Some(it)) = (came, cx.model[Updates].progress.change(&()).filter(|it| it.zip == self.0)) {
            // (it is gone once it is unpacked)
            it.got = it.got.max(got);
        }
        Ok(Done {}.into())
    }
}
impl Unasked for Sized {}
