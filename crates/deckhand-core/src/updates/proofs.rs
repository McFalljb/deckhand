//! A Mac with Deckhand on it, and GitHub, both made up. Each program that Deckhand runs there does what the real one would, unless a
//! test has it do something else: [`Mac::gets`], [`Mac::exchanges`].

mod gets;
mod leaves;
mod looks;
mod swaps;

use std::time::Duration;

use deckhand_files::git::typed;
use deckhand_protocol::{
    command::Command,
    error::ErrorCode,
    message::{CallWhat, CoreMessage},
    text::Line,
    view::{UpdateState, UpdateView, ViewName},
};
use deckhand_release::{Asset, Digest, Manifest, PrivateKey};
use serde_json::json;

use super::{Attempt, Updates, bundle, exchange, fetch, look};
use crate::{
    engine::{
        Setup,
        io::{Run, git::End},
        testing::{
            ALL, Desk,
            Heard::{self, *},
            Someone,
            answers::ran,
            disk::Disk,
            program, setup,
        },
    },
    launch,
};

/// What releases are signed with in these tests.
pub(super) fn key() -> PrivateKey {
    PrivateKey::from_seed([7; 32])
}

const APP: &str = "/Applications/Deckhand.app";
const WINDOW: u32 = 100;
const OLD: &str = "2.5.0";
const NEW: &str = "2.5.1";
const CDHASH: &str = "0123456789abcdef0123456789abcdef01234567";

/// A question as `Answers` has it.
fn asks(run: &Run) -> String {
    run.by(|run| Ok(format!("{}: {}", typed([run.folder.as_os_str()]), typed([&run.program].into_iter().chain(&run.args).map(|it| it.as_ref()))))).unwrap()
}
fn at_root(words: &[&str]) -> String {
    format!("/: {}", typed(words.iter().map(|it| it.as_ref())))
}

/// An app, as Xcode would lay it out: with a framework, which has links in it.
fn app(disk: &Disk, at: &str, version: &str) {
    let framework = format!("{at}/Contents/Frameworks/Web.framework");
    disk.put(format!("{at}/Contents/Info.plist"), version);
    disk.put(format!("{at}/Contents/MacOS/deckhand"), format!("program {version}"));
    disk.mode(format!("{at}/Contents/MacOS/deckhand"), 0o755);
    disk.put(format!("{framework}/Versions/A/Web"), "web");
    disk.link(format!("{framework}/Versions/Current"), "A");
    disk.link(format!("{framework}/Web"), "Versions/Current/Web");
}
/// Which version has this name.
fn version_at(disk: &Disk, at: &str) -> Option<String> {
    disk.get(format!("{at}/Contents/Info.plist")).map(|text| String::from_utf8(text).unwrap())
}

/// A zip with these names, as far as anybody reads it before it is unpacked.
fn zip(names: &[&str]) -> Vec<u8> {
    let (mut all, mut list) = (b"PK\x03\x04 what is in it".to_vec(), vec![]);
    for name in names {
        list.extend(b"PK\x01\x02");
        list.extend([0; 24]);
        list.extend((name.len() as u16).to_le_bytes());
        list.extend([0; 16]);
        list.extend(name.as_bytes());
    }
    let (count, begins) = ((names.len() as u16).to_le_bytes(), all.len() as u32);
    all.extend(&list);
    all.extend(b"PK\x05\x06\0\0\0\0");
    all.extend(count);
    all.extend(count);
    all.extend((list.len() as u32).to_le_bytes());
    all.extend(begins.to_le_bytes());
    all.extend([0; 2]);
    all
}

/// What GitHub has.
#[derive(Clone)]
struct Published {
    version: String,
    zip: Vec<u8>,
    sig: Option<String>,
    sum: Option<String>,
}
impl Published {
    fn new(version: &str) -> Self {
        Self::of(version, zip(&["Deckhand.app/", "Deckhand.app/Contents/Info.plist"]))
    }
    fn of(version: &str, zip: Vec<u8>) -> Self {
        let digest = Digest::of(&*zip).unwrap();
        let manifest = Manifest { version: version.parse().unwrap(), asset: Asset::App(CDHASH.parse().unwrap()), digest };
        let sum = format!("{}  deckhand-{version}-macos-arm64.zip\n", manifest.digest.sha256());
        Self { version: version.into(), zip, sig: Some(key().sign(&manifest)), sum: Some(sum) }
    }
    /// What it says of its newest release.
    fn says(&self) -> Vec<u8> {
        let name = format!("deckhand-{}-macos-arm64.zip", self.version);
        let mut assets = vec![json!({ "name": name, "size": self.zip.len() })];
        for (ending, text) in [(".sig", &self.sig), (".sha256", &self.sum)] {
            assets.extend(text.as_ref().map(|text| json!({ "name": format!("{name}{ending}"), "size": text.len() })));
        }
        json!({ "tag_name": format!("v{}", self.version), "draft": false, "prerelease": false, "assets": assets }).to_string().into()
    }
}

/// The programs that a download needs, in their order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Runs {
    Sig,
    Sum,
    Zip,
    Unpack,
    Narrow,
    Plist,
    Verify,
    Says,
    Copy,
    Clear,
    NarrowCopy,
    CopyPlist,
    CopyVerify,
    CopySays,
}
/// What happens when one of them runs: it does this on the disk after all that it should do, and ends like that. The text is the folder of the
/// download, or the app's.
type Twist = (Runs, fn(&Disk, &str), End);

struct Mac {
    desk: Desk,
    window: Someone,
}
impl Mac {
    /// Its window runs from the app in Applications, and that is known.
    fn new() -> Self {
        let mut mac = Self::with_app_at(APP);
        mac.is_known(APP, Some(OLD), [true, true]);
        mac
    }
    /// The window is there, and nobody knows yet what it runs from.
    fn with_app_at(at: &str) -> Self {
        let mut desk = Desk::of(Setup { os: Line::new("macos").unwrap(), version: Some(Line::new(OLD).unwrap()), ..setup() }, &ALL);
        app(&desk.there.0.borrow().files, at, OLD);
        let window = Self::opens(&mut desk, WINDOW);
        Self { desk, window }
    }
    fn opens(desk: &mut Desk, pid: u32) -> Someone {
        desk.there.0.borrow_mut().runs.insert(program(pid));
        desk.does(|cx| launch::users_environment(cx, [("HOME".to_string(), "/home/ada".to_string()), ("https_proxy".into(), "http://proxy:1".into())].into()));
        let mut window = desk.window_of(program(pid)).unwrap();
        desk.watch(&mut window, &[ViewName::Status, ViewName::Confirmations, ViewName::Tabs]);
        window
    }
    /// Another one takes the place of the one that is there.
    fn another_window(&mut self, pid: u32) {
        self.desk.hangs_up(&self.window.clone());
        self.window = Self::opens(&mut self.desk, pid);
    }
    /// macOS says that the window's program is in this app. `writes`: whether the folder and the app can be written to.
    fn is_known(&mut self, at: &str, version: Option<&str>, writes: [bool; 2]) {
        self.names(&format!("{at}/Contents/MacOS/deckhand"));
        self.says_of_app(at, version, writes);
        self.desk.works("Looks { is_translocated");
    }
    fn names(&mut self, exe: &str) {
        let pid = self.desk.model()[Updates].window.get(&()).unwrap().program.pid;
        self.to(&at_root(&["/bin/ps", "-o", "comm=", "-p", &pid.to_string()]), End::Code(0), &format!("{exe}\n"));
        self.desk.later(Duration::ZERO);
        self.desk.works("Names");
        self.desk.later(Duration::ZERO);
    }
    fn says_of_app(&mut self, at: &str, version: Option<&str>, writes: [bool; 2]) {
        let plist = at_root(&["/usr/libexec/PlistBuddy", "-c", "Print :CFBundleShortVersionString", &format!("{at}/Contents/Info.plist")]);
        self.to(&plist, End::Code(i32::from(version.is_none())), &version.map_or("Print: Entry, Does Not Exist\n".into(), |version| format!("{version}\n")));
        let folder = at.rsplit_once('/').unwrap().0;
        for (place, can) in [folder, at].into_iter().zip(writes) {
            self.to(&at_root(&["/bin/test", "-w", place]), End::Code(i32::from(!can)), "");
        }
    }
    fn disk(&self) -> Disk {
        self.desk.there.0.borrow().files.clone()
    }
    fn to(&self, question: &str, end: End, says: &str) {
        let says = says.to_owned();
        self.desk.there.0.borrow().answers.to(question, move || Ok(ran(end, says)));
    }
    fn updates(&self) -> &Updates {
        &self.desk.model()[Updates]
    }
    fn attempt(&self) -> Attempt {
        self.updates().attempt()
    }
    /// As the window is shown it.
    fn view(&mut self) -> UpdateView {
        self.desk.hears(&mut self.window);
        self.window.views.views().status.as_ref().unwrap().update.clone()
    }
    fn state(&mut self) -> UpdateState {
        self.view().state
    }
    fn says(&mut self, command: impl Into<Command>) -> Vec<Heard> {
        self.desk.asks(&mut self.window, command);
        self.desk.heard(&mut self.window)
    }
    /// So much time goes by, and what is due then happens. The jobs that it begins are to be done by the test.
    fn later(&mut self, seconds: u64) {
        self.desk.later(Duration::from_secs(seconds));
    }
    /// What is to be thrown away is, and what nobody knows is looked at.
    fn tidies(&mut self) {
        for _ in 0..4 {
            self.later(0);
            for job in ["Finds", "Sweeps"] {
                if self.desk.is_at_work(job) {
                    self.desk.works(job);
                }
            }
        }
    }

    // The job has room on its disk, but neither attempt to store its result does.
    fn full_during(&mut self, job: &str) {
        let world = self.desk.there.0.clone();
        self.disk().steps().meanwhile_in_all(0, move || world.borrow_mut().trouble = Some(crate::engine::testing::inside::full()));
        self.desk.works(job);
        assert!(self.desk.there.0.borrow().trouble.is_some());
    }
    fn space_returns(&mut self) {
        self.later(6);
        self.desk.there.0.borrow_mut().trouble = None;
        self.later(35);
        self.tidies();
    }

    // ---- GitHub
    /// It answers the look that is under way.
    fn finds(&mut self, says: &[u8], end: End) {
        assert!(!self.updates().looks.is_empty(), "no look is under way");
        let ((question, folder), says) = (self.job(|it: &look::Looks| run_of(&it.gets)), says.to_vec());
        self.does(&question, move |disk| disk.put(format!("{folder}/release.json"), says), end);
        self.desk.works("Looks { folder");
    }
    /// The user looks, and this is there.
    fn offers(&mut self, it: &Published) {
        assert_eq!(self.says(deckhand_protocol::command::desk::UpdateCheck {}), [Pending]);
        self.finds(&it.says(), End::Code(0));
        assert_eq!(self.desk.answer(&mut self.window), Finished(Box::new(Done)));
        assert_eq!(self.view().version.map(|it| it.to_string()).as_deref(), Some(&*it.version));
    }
    fn job<J: 'static, T>(&self, what: impl Fn(&J) -> T) -> T {
        self.desk.there.0.borrow().jobs.values().find_map(|job| job.as_any().downcast_ref().map(&what)).expect("it is at work")
    }
    /// This program does that, when it is run.
    fn does(&self, question: &str, does: impl FnOnce(&Disk) + 'static, end: End) {
        let disk = self.disk();
        self.desk.there.0.borrow().answers.to(question, move || {
            does(&disk);
            Ok(ran(end, ""))
        });
    }
    /// The download that is under way has all that it needs, but for this.
    fn prepares(&mut self, it: &Published, twist: Option<Twist>) {
        let checks = |it: &bundle::Checks| [run_of(&it.plist), run_of(&it.verifies), run_of(&it.says)];
        let (all, staged) = self.job(|it: &fetch::Gets| {
            let [plist, verify, says] = checks(&it.unpacked);
            let [copy_plist, copy_verify, copy_says] = checks(&it.copied);
            let all = [
                (Runs::Sig, Some(run_of(&it.sig))),
                (Runs::Sum, it.sum.as_ref().map(run_of)),
                (Runs::Zip, Some(run_of(&it.zip))),
                (Runs::Unpack, Some(run_of(&it.unpacks))),
                (Runs::Narrow, Some(run_of(&it.narrows[0]))),
                (Runs::Plist, Some(plist)),
                (Runs::Verify, Some(verify)),
                (Runs::Says, Some(says)),
                (Runs::Copy, Some(run_of(&it.copies))),
                (Runs::Clear, Some(run_of(&it.clears))),
                (Runs::NarrowCopy, Some(run_of(&it.narrows[1]))),
                (Runs::CopyPlist, Some(copy_plist)),
                (Runs::CopyVerify, Some(copy_verify)),
                (Runs::CopySays, Some(copy_says)),
            ];
            (all, it.to.staged.path().to_str().unwrap().to_owned())
        });
        for (which, run) in all {
            let Some((question, folder)) = run else { continue };
            let twist = twist.filter(|(it, ..)| *it == which);
            let (disk, it, staged) = (self.disk(), it.clone(), staged.clone());
            self.desk.there.0.borrow().answers.to(&question, move || {
                let unpacked = format!("{folder}/unpacked/Deckhand.app");
                let mut said = String::new();
                match which {
                    Runs::Sig => disk.put(format!("{folder}/app.sig"), it.sig.unwrap()),
                    Runs::Sum => disk.put(format!("{folder}/app.sha256"), it.sum.unwrap()),
                    Runs::Zip => disk.put(format!("{folder}/deckhand-{}-macos-arm64.zip", it.version), it.zip),
                    Runs::Unpack => app(&disk, &unpacked, &it.version),
                    Runs::Copy => app(&disk, &staged, &it.version),
                    Runs::Plist | Runs::CopyPlist => said = plist(&it.version),
                    Runs::Says | Runs::CopySays => said = codesign(CDHASH),
                    Runs::Narrow | Runs::Verify | Runs::Clear | Runs::NarrowCopy | Runs::CopyVerify => {}
                }
                let is_copy = matches!(which, Runs::Copy | Runs::NarrowCopy | Runs::CopyPlist | Runs::CopyVerify | Runs::CopySays);
                let Some((_, does, end)) = twist else { return Ok(ran(End::Code(0), said)) };
                does(&disk, if is_copy { &staged } else { &folder });
                Ok(ran(end, said))
            });
        }
    }
    fn downloads(&mut self) {
        assert_eq!(self.says(deckhand_protocol::command::desk::UpdateDownload {}), [Done]);
        self.desk.works("Reserves");
    }
    /// The user wants it, and it comes.
    fn gets(&mut self, it: &Published, twist: Option<Twist>) {
        self.downloads();
        self.prepares(it, twist);
        self.desk.works("Gets");
    }
    /// 2.5.1 is beside the app.
    fn with_update() -> Self {
        let (mut mac, it) = (Self::new(), Published::new(NEW));
        mac.offers(&it);
        mac.gets(&it, None);
        assert_eq!(mac.state(), UpdateState::Ready, "{:?}", mac.attempt());
        mac.tidies();
        mac
    }
    fn staged(&self) -> String {
        let super::Stage::Ready(ready) = self.attempt().stage else { panic!("{:?}", self.attempt()) };
        ready.staged.at.path().to_str().unwrap().into()
    }

    // ---- the exchange
    /// Whoever looks at the new app once more before the exchange sees this.
    fn checks_again(&mut self, twist: Option<(usize, End, &str)>) {
        let disk = self.disk();
        let plist_at = at_root(&["/usr/libexec/PlistBuddy", "-c", "Print :CFBundleShortVersionString", &format!("{APP}/Contents/Info.plist")]);
        self.desk.there.0.borrow().answers.to(&plist_at, move || Ok(ran(End::Code(0), version_at(&disk, APP).unwrap_or_default())));
        let runs = self.job(|it: &exchange::Exchanges| [asks(&it.checks.plist), asks(&it.checks.verifies), asks(&it.checks.says)]);
        for (at, (question, says)) in runs.iter().zip([plist(NEW), String::new(), codesign(CDHASH)]).enumerate() {
            match twist {
                Some((it, end, says)) if it == at => self.to(question, end, says),
                _ => self.to(question, End::Code(0), &says),
            }
        }
    }
    fn exchanges(&mut self) {
        assert_eq!(self.says(deckhand_protocol::command::desk::UpdateInstall { unsaved: None }), [Pending]);
        self.checks_again(None);
        self.desk.works("Exchanges");
    }
    /// All that is in Applications.
    fn applications(&self) -> Vec<(String, String)> {
        let disk = self.disk();
        let all = disk.all().into_iter().filter_map(|(at, ..)| at.strip_prefix("/Applications").ok()?.to_str().filter(|name| !name.is_empty() && !name.contains('/')).map(String::from));
        all.map(|name| (name.clone(), version_at(&disk, &format!("/Applications/{name}")).unwrap_or_default())).collect()
    }
    fn is_told_to_close(&mut self) -> bool {
        self.desk.hears(&mut self.window).iter().any(|it| matches!(it, CoreMessage::Call(call) if matches!(call.what, CallWhat::CloseWindow(_))))
    }
}
/// The question, and the folder that it runs in.
fn run_of(run: &Run) -> (String, String) {
    (asks(run), run.by(|run| Ok(run.folder.to_str().unwrap().to_owned())).unwrap())
}
fn plist(version: &str) -> String {
    format!("dev.deckhand.app\n{version}\ndeckhand\n")
}
fn codesign(cdhash: &str) -> String {
    format!("Executable=/x\nIdentifier=dev.deckhand.app\nCDHash={cdhash}\nSignature=adhoc\n")
}
fn refused(why: ErrorCode) -> Vec<Heard> {
    vec![Refused(why)]
}
