//! `deckhand-core relaunch`: who gets the successor's secret, and who doesn't. The new app is this program, signed as one.
//! The bundle that it opens isn't there, so nothing is ever opened on the machine that tests this.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::fs::{DirBuilderExt, MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use crate::rig::{Ends, SOON, copy_signed, folder};

pub const TESTS: &[(&str, fn())] = &[
    ("the_new_app_gets_the_secret_and_nobody_else", the_new_app_gets_the_secret_and_nobody_else),
    ("without_a_secret_the_new_app_is_still_opened", without_a_secret_the_new_app_is_still_opened),
    ("who_cant_listen_opens_the_new_app_and_touches_nothing", who_cant_listen_opens_the_new_app_and_touches_nothing),
    ("only_its_own_socket_is_taken_away", only_its_own_socket_is_taken_away),
];

const SECRET: &str = "00112233445566778899aabbccddeeff00112233445566778899aabbccddeeff";

/// `real successor SOCKET CLAIMS`: what the window does when it starts after an update. CLAIMS: `self`, or another's pid.
/// Prints what it is given.
pub fn successor(socket: &str, claims: &str) -> ! {
    let mut link = std::os::unix::net::UnixStream::connect(socket).unwrap();
    let pid = if claims == "self" { std::process::id().to_string() } else { claims.into() };
    link.write_all(format!("{pid}\n").as_bytes()).unwrap();
    link.set_read_timeout(Some(SOON)).unwrap();
    let mut line = String::new();
    if BufReader::new(&link).read_line(&mut line).is_ok() && line.ends_with('\n') {
        print!("{line}");
        link.write_all(b"ok\n").unwrap();
    }
    std::process::exit(0)
}

struct Update {
    folder: tempfile::TempDir,
    old: Ends,
    helper: Ends,
}

impl Update {
    /// The old app still runs, and has said `words` to the helper.
    fn new(exe: impl Fn(&Path) -> PathBuf, words: &str) -> Self {
        let mut it = Self::over(|_| {}, exe);
        // (looked at before it hears a word: without a secret it takes the socket away again)
        assert!(it.socket().exists(), "it listens before it says so");
        it.say(words);
        it
    }
    /// `before`: what is in the run folder already. The helper is ready, and waits for its secret.
    fn over(before: impl Fn(&Path), exe: impl Fn(&Path) -> PathBuf) -> Self {
        let folder = folder();
        std::fs::DirBuilder::new().mode(0o700).create(folder.path().join("run/v2")).unwrap();
        before(&folder.path().join("run"));
        let core = copy_signed(Path::new(env!("CARGO_BIN_EXE_deckhand-core")), &folder.path().join("deckhand-core"), "dev.deckhand.core");
        let old = Ends(Command::new("/bin/sleep").arg("60").spawn().unwrap());
        let helper = Command::new(core)
            .args(["relaunch", "--pid", &old.0.id().to_string(), "--app"])
            .arg(folder.path().join("New.app"))
            .arg("--exe")
            .arg(exe(folder.path()))
            .arg("--run")
            .arg(folder.path().join("run"))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn();
        let mut it = Self { folder, old, helper: Ends(helper.unwrap()) };
        let mut ready = [0; 6];
        it.helper.0.stdout.take().unwrap().read_exact(&mut ready).unwrap();
        assert_eq!(&ready, b"ready\n");
        it
    }
    fn say(&mut self, words: &str) {
        self.helper.0.stdin.take().unwrap().write_all(words.as_bytes()).unwrap();
    }
    fn socket(&self) -> PathBuf {
        self.folder.path().join("run/v2/successor.sock")
    }
    fn log(&self) -> String {
        std::fs::read_to_string(self.folder.path().join("run/v2/holder.log")).unwrap_or_default()
    }
    fn is_opened(&self) -> bool {
        self.log().contains("New.app") // `open` says that it isn't there
    }
    fn quit(&mut self) {
        self.old.0.kill().unwrap();
        self.old.0.wait().unwrap();
    }
    fn ask(&self, program: &Path, claims: &str) -> String {
        self.ask_at(&self.socket(), program, claims)
    }
    fn ask_at(&self, socket: &Path, program: &Path, claims: &str) -> String {
        let output = Command::new(program).args(["successor", socket.to_str().unwrap(), claims]).output().unwrap();
        String::from_utf8(output.stdout).unwrap()
    }
    fn until(&mut self, what: &str, is_so: impl Fn(&mut Self) -> bool) {
        let start = std::time::Instant::now();
        while !is_so(self) {
            assert!(start.elapsed() < SOON, "never: {what}\n{}", self.log());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

/// Something is there that isn't a socket of this user's, or others can change the folder: then it listens nowhere.
fn who_cant_listen_opens_the_new_app_and_touches_nothing() {
    let refused = |before: &dyn Fn(&Path)| {
        let mut it = Update::over(before, |_| "/bin/ls".into());
        it.say(&format!("{SECRET}\n"));
        let there = it.socket().symlink_metadata().ok().map(|there| (there.ino(), there.file_type()));
        std::thread::sleep(Duration::from_millis(100));
        assert!(!it.is_opened(), "the old app still runs");
        it.quit();
        it.until("it ends", |it| it.helper.0.try_wait().unwrap().is_some());
        assert!(it.is_opened(), "{}", it.log());
        assert!(it.log().contains("gets no secret") && !it.helper.0.wait().unwrap().success(), "{}", it.log());
        assert_eq!(it.socket().symlink_metadata().ok().map(|there| (there.ino(), there.file_type())), there);
        it
    };
    let socket = |run: &Path| run.join("v2/successor.sock");
    let it = refused(&|run| std::fs::write(socket(run), "somebody's").unwrap());
    assert_eq!(std::fs::read(it.socket()).unwrap(), b"somebody's");
    refused(&|run| {
        drop(std::os::unix::net::UnixListener::bind(run.join("v2/other.sock")).unwrap());
        std::os::unix::fs::symlink("other.sock", socket(run)).unwrap();
    });
    refused(&|run| std::fs::set_permissions(run, PermissionsExt::from_mode(0o777)).unwrap());
    refused(&|run| std::fs::set_permissions(run.join("v2"), PermissionsExt::from_mode(0o755)).unwrap());
}

/// It takes the place of a helper that was killed, and leaves alone who took its own place.
fn only_its_own_socket_is_taken_away() {
    let left = |run: &Path| drop(std::os::unix::net::UnixListener::bind(run.join("v2/successor.sock")).unwrap());
    let mut it = Update::over(left, |folder| copy_signed(&this(), &folder.join("window"), "dev.deckhand.app"));
    it.say(&format!("{SECRET}\n"));
    it.quit();
    let its = it.folder.path().join("run/v2/its.sock");
    std::fs::rename(it.socket(), &its).unwrap();
    std::fs::write(it.socket(), "the next one's").unwrap();
    assert_eq!(it.ask_at(&its, &it.folder.path().join("window"), "self"), format!("{SECRET}\n"));
    it.until("it ends", |it| it.helper.0.try_wait().unwrap().is_some());
    assert_eq!(std::fs::read(it.socket()).unwrap(), b"the next one's");
}

fn this() -> PathBuf {
    std::env::current_exe().unwrap()
}

fn the_new_app_gets_the_secret_and_nobody_else() {
    let mut it = Update::new(|folder| copy_signed(&this(), &folder.join("window"), "dev.deckhand.app"), &format!("{SECRET}\n"));
    let (window, other) = (it.folder.path().join("window"), copy_signed(&this(), &it.folder.path().join("other"), "dev.deckhand.app"));
    std::thread::sleep(Duration::from_millis(300));
    assert!(!it.is_opened(), "the old app still runs");
    let listed = Command::new("/bin/ps").args(["-E", "-ww", "-o", "command=", "-p", &it.helper.0.id().to_string()]).output().unwrap().stdout;
    let listed = String::from_utf8(listed).unwrap();
    assert!(listed.contains("relaunch --pid") && !listed.contains(SECRET), "{listed}");
    it.quit();
    it.until("it opens the new app", |it| it.is_opened());

    // the same program runs twice, and one says it is the other
    let twin = Ends(Command::new(&window).args(["agent", "echo"]).stdin(Stdio::piped()).stdout(Stdio::null()).spawn().unwrap());
    assert_eq!(it.ask(&window, &twin.0.id().to_string()), "", "the right program, but it says it is another process");
    assert_eq!(it.ask(&other, "self"), "", "signed as the app is, but not the file that was installed");
    assert_eq!(it.ask(&window, "nobody"), "");
    let silent = std::os::unix::net::UnixStream::connect(it.socket()).unwrap();
    assert_eq!(it.ask(&window, "self"), format!("{SECRET}\n"), "the new app, though somebody says nothing before it");
    drop(silent);
    it.until("it ends", |it| it.helper.0.try_wait().unwrap().is_some());
    assert!(it.helper.0.wait().unwrap().success());
    assert!(!it.socket().exists());
    assert!(!it.log().contains(&SECRET[..16]), "{}", it.log());

    // the right file, but nobody signed it as the app
    let mut it = Update::new(|folder| copy_signed(&this(), &folder.join("window"), "dev.deckhand.other"), &format!("{SECRET}\n"));
    it.quit();
    assert_eq!(it.ask(&it.folder.path().join("window"), "self"), "");
    assert!(it.log().contains("isn't signed as the app is"), "{}", it.log());
}

fn without_a_secret_the_new_app_is_still_opened() {
    for words in ["\n", "", "00112233\n"] {
        let mut it = Update::new(|_| "/bin/ls".into(), words);
        it.quit();
        it.until("it ends", |it| it.helper.0.try_wait().unwrap().is_some());
        assert!(it.is_opened(), "{}", it.log());
        assert!(!it.socket().exists());
    }
}
