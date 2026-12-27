//! A place for a test, and the guard that ends everything that was started for it, whatever becomes of the test. All of that
//! has the place's name in its arguments. The guard is a program of its own ([`guard`]), and in a group of its own: so it is there
//! also if the test is killed with all that it had started.

use std::collections::BTreeMap;
#[cfg(target_os = "linux")]
use std::collections::BTreeSet;
use std::fmt::Write;
use std::fs;
use std::io::Write as _;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{MetadataExt, PermissionsExt, symlink};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
#[cfg(target_os = "linux")]
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant};

use deckhand_os::places::{self, Cores};
use deckhand_os::process::{self, Life};
use deckhand_os::{lock, sock};
use deckhand_serve::versions::trial::{Step, does};
use rustix::process::Pid;
use serde_json::{Value, json};

use crate::stand_in::orders;

/// What is still to come after this never comes. No test waits for less, or measures who is faster.
pub const SOON: Duration = Duration::from_secs(50);
/// Longer than the released program has: a machine can have so much to do that a launch takes that long. Tests of the limit set
/// one of their own.
const LIMIT: Duration = Duration::from_secs(45);

pub struct Rig {
    pub root: tempfile::TempDir,
    pub home: PathBuf,
    pub data: PathBuf,
    pub run: PathBuf,
    guard: Child,
}

/// How a core was started, in its own words.
pub type Start = Value;

impl Rig {
    /// With a data folder that isn't the account's own.
    pub fn new() -> Self {
        Self::with(|root| (root.join("data"), root.join("data/run")))
    }
    /// With the account's own folders, as nearly every user has them.
    pub fn at_home() -> Self {
        Self::with(|root| {
            let home = root.join("home");
            let own = places::folders(&home).unwrap();
            (own.data, own.run)
        })
    }
    pub fn with(place: impl FnOnce(&Path) -> (PathBuf, PathBuf)) -> Self {
        // In memory, if there is much of it: a disk has to write down each program that is installed, and nothing here is about a
        // power cut. (Not everywhere may a program be started from there)
        #[cfg(target_os = "linux")]
        if rustix::fs::statvfs("/dev/shm").is_ok_and(|about| is_good_for_programs(&about)) {
            return Self::within("/dev/shm".into(), place);
        }
        // a socket's path has to be short, and on macOS the usual folder's isn't
        Self::within(Some(std::env::temp_dir()).filter(|path| path.as_os_str().len() < 25).unwrap_or_else(|| "/tmp".into()), place)
    }
    pub fn within(short: PathBuf, place: impl FnOnce(&Path) -> (PathBuf, PathBuf)) -> Self {
        let root = tempfile::Builder::new().prefix("dh").tempdir_in(short.canonicalize().unwrap()).unwrap();
        let (data, run) = place(root.path());
        let home = root.path().join("home");
        for folder in [&home, &data] {
            fs::create_dir_all(folder).unwrap();
        }
        let mut guard = Command::new(std::env::current_exe().unwrap()).arg("guard").stdin(Stdio::piped()).stdout(Stdio::null()).stderr(Stdio::null()).process_group(0).spawn().unwrap();
        guard.stdin.as_mut().unwrap().write_all(root.path().as_os_str().as_bytes()).unwrap();
        let rig = Self { root, home, data, run, guard };
        rig.play(json!({ "home": rig.home, "family": rig.family(), "core": "runs", "manager": "none", "left_over": [], "limit": LIMIT.as_millis() as u64, "waits": { "link": 20, "in_the_way": 50, "written_down": 20, "other": 300, "asks": 50, "knocks": 300, "ends": 500 } }));
        rig.holder_waits(json!({}));
        rig
    }

    /// What names in the system's lists begin with: nobody else has it.
    pub fn family(&self) -> String {
        family(self.root.path())
    }

    // ---- what is played

    fn orders(&self) -> PathBuf {
        self.data.join("stand-in.json")
    }
    /// Changes some of what the played programs do from now on.
    pub fn play(&self, changes: Value) {
        let mut all = fs::read(self.orders()).map_or_else(|_| json!({}), |text| serde_json::from_slice(&text).unwrap());
        all.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        let new = self.data.join("stand-in.new");
        fs::write(&new, all.to_string()).unwrap();
        fs::rename(new, self.orders()).unwrap();
    }

    /// For how many milliseconds a holder that begins from now on waits for these (`deckhand_holder::Waits`). It starts a core again at
    /// once, waits a moment for another one that ends, and for all else as long as the released one.
    pub fn holder_waits(&self, mut waits: Value) {
        for (name, wait) in [("again", 20), ("other", 300)] {
            waits.as_object_mut().unwrap().entry(name).or_insert(wait.into());
        }
        fs::write(self.data.join("holder-waits.json"), waits.to_string()).unwrap();
    }
    /// All of them wait as long as the released ones.
    pub fn waits_as_released(&self) {
        fs::remove_file(self.data.join("holder-waits.json")).unwrap();
        self.play(json!({ "waits": null }));
    }
    /// Changes how many milliseconds a core and a launch wait for these (`launch::system::Waits`).
    pub fn waits(&self, changes: Value) {
        let mut all = orders(&self.data)["waits"].clone();
        all.as_object_mut().unwrap().extend(changes.as_object().unwrap().clone());
        self.play(json!({ "waits": all }));
    }

    /// What a release has: this program as the core's, and the real holder. `mark` makes it another version. Its command is the
    /// program that is returned.
    pub fn package(&self, mark: &str) -> PathBuf {
        let folder = self.root.path().join(format!("package {mark}"));
        let [core, holder] = [std::env::current_exe().unwrap(), holder()].map(|program| slim(&program));
        package(&folder, mark, &core, &holder)
    }

    /// The same with a session holder that is played, too: `holder` in the orders says how.
    pub fn package_with_no_holder(&self) -> PathBuf {
        let core = slim(&std::env::current_exe().unwrap());
        package(&self.root.path().join("package played"), "played", &core, &core)
    }

    pub fn install(&self, package: &Path) -> String {
        let done = self.ask(package, &["install"]);
        assert!(done.status.success(), "{done:?}");
        let core = PathBuf::from(String::from_utf8(done.stdout).unwrap().trim_end());
        let version = core.strip_prefix(self.cores().folder()).unwrap().iter().next().unwrap().to_str().unwrap().to_owned();
        assert_eq!(core, self.cores().program(&version, places::CORE));
        version
    }
    /// As if these had been installed here, one after the other: their versions. Nothing is read or checked for that, so whatever is
    /// about an install does it itself. What is there already stays, and so do its processes.
    pub fn has(&self, marks: &[&str]) -> Vec<String> {
        let made = installed_once(marks);
        let cores = self.cores();
        cores.make().unwrap();
        for entry in fs::read_dir(made.join("core")).unwrap() {
            let entry = entry.unwrap();
            let to = cores.folder().join(entry.file_name());
            if entry.file_type().unwrap().is_dir() && !to.exists() {
                copy_folder(&entry.path(), &to);
            }
        }
        let new = cores.folder().with_extension("new");
        symlink(fs::read_link(made.join("core").join(places::CHOSEN)).unwrap(), &new).unwrap();
        fs::rename(new, cores.folder().join(places::CHOSEN)).unwrap();
        fs::read_to_string(made.join("versions")).unwrap().lines().map(str::to_owned).collect()
    }
    /// Runs one of the commands for this place, to its end.
    pub fn ask(&self, program: &Path, words: &[&str]) -> Output {
        self.command(program, words).output().unwrap()
    }
    pub fn command(&self, program: &Path, words: &[&str]) -> Command {
        let mut command = Command::new(program);
        command.args(words).stdin(Stdio::null());
        if words == ["launch"] {
            command.arg("--run").arg(&self.run);
        }
        command.arg("--data").arg(&self.data);
        command
    }
    /// Launches with the program that is current. `Ok`: what it did. An error: what is wrong.
    pub fn launch(&self) -> Result<String, String> {
        let done = self.ask(&self.cores().program(places::CURRENT, places::CORE), &["launch"]);
        let text = |bytes| String::from_utf8(bytes).unwrap();
        if done.status.success() {
            return Ok(text(done.stdout));
        }
        let why = text(done.stderr);
        assert!(!why.is_empty(), "it says why it fails: {}, after {:?}", done.status, text(done.stdout));
        Err(why)
    }

    // ---- what is there

    pub fn cores(&self) -> Cores {
        Cores::of(&self.data)
    }
    /// The same, and it has worked here by now. (Before that it isn't the current one, unless there was none.)
    pub fn update(&self, package: &Path) -> String {
        let version = self.install(package);
        self.works();
        assert_eq!(self.links()[0].as_ref(), Some(&version));
        version
    }
    /// `current`, `previous` and `turned-away`.
    pub fn links(&self) -> [Option<String>; 3] {
        self.cores().choice().unwrap().map_or([None, None, None], |choice| [Some(choice.current), choice.previous, choice.turned_away])
    }
    /// The version that is on trial, or didn't work, and how often it was tried.
    pub fn trial(&self) -> Option<(String, u8)> {
        self.cores().choice().unwrap()?.trial.map(|trial| (trial.version, trial.tries))
    }
    /// As if the one on trial, if there is one, had answered for long enough.
    pub fn works(&self) {
        if let Some((version, _)) = self.trial() {
            assert!(does(&self.data, &version, Step::Works).unwrap());
        }
        assert_eq!(self.trial(), None);
    }
    /// Asks for the way back, and gets the version that is started then.
    pub fn use_previous(&self) -> Result<String, String> {
        self.use_previous_from(&[])
    }
    pub fn use_previous_from(&self, from: &[&str]) -> Result<String, String> {
        let mut command = self.command(&std::env::current_exe().unwrap(), &["use-previous"]);
        let path = PathBuf::from(crate::installs::said(command.args(from).output().unwrap())?);
        let choice = self.cores().choice().unwrap().unwrap();
        let version = choice.on_trial().unwrap_or(&choice.current);
        assert_eq!(path, self.cores().program(version, places::CORE));
        Ok(version.to_owned())
    }
    /// What is in the folder of the versions, but for what says which are chosen.
    pub fn versions(&self) -> Vec<String> {
        names(self.cores().folder()).into_iter().filter(|name| name != places::CHOSEN && !places::is_choice(name.as_ref())).collect()
    }
    /// [`Self::launch`] with this limit, which it may only pass by what a slow machine needs to end.
    pub fn launch_within(&self, limit: Duration) -> Result<String, String> {
        self.play(json!({ "limit": limit.as_millis() as u64 }));
        let begin = Instant::now();
        let done = self.launch();
        assert!(begin.elapsed() < limit + SOON / 2, "it has a limit: {:?}", begin.elapsed());
        self.play(json!({ "limit": LIMIT.as_millis() as u64 }));
        done
    }
    /// How cores were started here, from the first one on.
    pub fn starts(&self) -> Vec<Start> {
        let text = fs::read_to_string(self.data.join("started")).unwrap_or_default();
        text.lines().map(|line| serde_json::from_str(line).unwrap()).collect()
    }
    pub fn wait_for_starts(&self, count: usize) -> Vec<Start> {
        self.wait_until("a core is started", || self.starts().len() >= count);
        self.starts()
    }
    /// The one that serves, and that it is the only one.
    pub fn core(&self) -> Pid {
        let cores = self.running("serve");
        let [core] = cores[..] else { panic!("{} cores: {cores:?}", cores.len()) };
        core
    }
    pub fn holder(&self) -> Pid {
        let holders = self.running("hold");
        let [holder] = holders[..] else { panic!("{} holders: {holders:?}\n{}", holders.len(), self.log("holder.log")) };
        holder
    }
    pub fn running(&self, word: &str) -> Vec<Pid> {
        let is_it = |arguments: &str| arguments.contains(&format!(" {word} --run "));
        self.processes().into_iter().filter(|(_, arguments)| is_it(arguments)).map(|(pid, _)| pid).collect()
    }
    pub fn processes(&self) -> Vec<(Pid, String)> {
        processes(self.root.path())
    }
    pub fn log(&self, name: &str) -> String {
        fs::read_to_string(places::run_v2(&self.run).join(name)).unwrap_or_default()
    }
    /// Both run, one of each, and nothing of a launcher is left.
    pub fn check_one_of_each(&self) {
        self.wait_until("all but the two are gone", || self.processes().len() == 2);
        self.holder();
        self.core();
        let place = places::run_v2(&self.run);
        assert_eq!(names(&place).iter().filter(|name| name.starts_with("job-")).count(), 0);
        let answers = places::holder_sockets(&self.run).unwrap().iter().filter(|path| sock::connect(path).is_ok()).count();
        assert_eq!(answers, 1);
        sock::connect(&place.join(places::CORE_SOCKET)).unwrap();
    }

    /// Does it, and looks all the time whether more than one holder listens, or more than one core. The kernel is asked, so nobody
    /// notices.
    #[cfg(target_os = "linux")]
    pub fn never_two<T>(&self, what: impl FnOnce() -> T) -> T {
        let listeners = ["holder-", places::CORE_SOCKET].map(|name| places::run_v2(&self.run).join(name).into_os_string().into_string().unwrap());
        // (`00010000`: it listens. The kernel gives the list in pieces, and names a socket twice if others come and go meanwhile: so
        // they are told apart by their number, the seventh word)
        let count = |all: &str, name: &str| {
            let listens = all.lines().filter(|line| line.contains(" 00010000 ") && line.contains(name));
            listens.filter_map(|line| line.split_whitespace().nth(6)).collect::<BTreeSet<_>>().len()
        };
        let is_over = AtomicBool::new(false);
        // (also if `what` fails: a scope waits for all that it began)
        struct Over<'a>(&'a AtomicBool);
        impl Drop for Over<'_> {
            fn drop(&mut self) {
                self.0.store(true, Ordering::Relaxed);
            }
        }
        std::thread::scope(|scope| {
            let over = Over(&is_over);
            let looks = scope.spawn(|| {
                let (mut most, mut looks) = ([0; 2], 0);
                loop {
                    // (one more look when it is over, at what is there then)
                    let is_last = is_over.load(Ordering::Relaxed);
                    let all = fs::read_to_string("/proc/net/unix").unwrap();
                    most = std::array::from_fn(|n| count(&all, &listeners[n]).max(most[n]));
                    looks += 1;
                    if is_last {
                        return (most, looks);
                    }
                    std::thread::sleep(Duration::from_millis(2));
                }
            });
            let done = what();
            drop(over);
            let (most, looks) = looks.join().unwrap();
            assert!(most == [1, 1] && looks > 10, "{most:?} holders and cores at once, in {looks} looks");
            done
        })
    }

    pub fn wait_until(&self, what: &str, mut is_so: impl FnMut() -> bool) {
        let start = Instant::now();
        loop {
            let look = Instant::now();
            if is_so() {
                break;
            }
            assert!(start.elapsed() < SOON, "never: {what}\n{:?}\n{}\n{}", self.processes(), self.log("holder.log"), self.log("core.log"));
            // (some looks go through all that runs on this machine, and those that are waited for need its time too)
            std::thread::sleep(Duration::from_millis(5).max(look.elapsed() * 2));
        }
    }
    pub fn kill(&self, pid: Pid) {
        assert!(self.processes().iter().any(|(ours, _)| *ours == pid));
        let born = process::born(pid).unwrap();
        process::signal(pid, libc::SIGKILL).unwrap();
        self.wait_until("it is gone", || process::life(pid, born) == Life::Ended);
    }

    pub fn end_all(&self) {
        end_all(self.root.path());
    }
}

impl Drop for Rig {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("---- the holder's log\n{}\n---- the core's log\n{}", self.log("holder.log"), self.log("core.log"));
        }
        self.end_all();
        // (versions have files that can't be written to, in folders that can)
        let _ = fs::set_permissions(self.root.path(), fs::Permissions::from_mode(0o700));
        let _ = self.guard.kill();
        let _ = self.guard.wait();
    }
}

/// Whether so many programs fit in there, and can be started from there.
#[cfg(target_os = "linux")]
pub fn is_good_for_programs(about: &rustix::fs::StatVfs) -> bool {
    about.f_bavail * about.f_frsize > 4 << 30 && !about.f_flag.contains(rustix::fs::StatVfsMountFlags::NOEXEC)
}

/// For a program that is played, until the test has written this. (It doesn't outlive a test that failed.)
pub fn wait_for(path: &Path) {
    let begin = Instant::now();
    while !path.exists() && begin.elapsed() < SOON {
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn family(place: &Path) -> String {
    format!("dev.deckhand.test.{}", place.file_name().unwrap().to_str().unwrap().strip_prefix("dh").unwrap())
}

/// `guard`: what is said to it is a place, and the end of that is the test's.
pub fn guard() {
    let place = std::io::read_to_string(std::io::stdin()).unwrap();
    let place = Path::new(&place);
    if place.exists() {
        end_all(place);
        let _ = fs::remove_dir_all(place);
    }
}
/// Ends all of it. What one of them starts in the meantime is seen in the next round.
fn end_all(place: &Path) {
    let start = Instant::now();
    loop {
        #[cfg(target_os = "macos")]
        crate::jobs::take_out_all(&family(place));
        let left = processes(place);
        if left.is_empty() {
            return;
        }
        assert!(start.elapsed() < SOON, "it doesn't end: {left:?}");
        for (pid, _) in left {
            let _ = process::signal(pid, libc::SIGKILL);
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
/// Everything that was started for this place and runs, with its arguments.
pub fn processes(place: &Path) -> Vec<(Pid, String)> {
    let name = place.file_name().and_then(|name| name.to_str()).unwrap_or_default();
    assert!(place.is_absolute() && name.starts_with("dh") && name.len() > 7, "never anybody else's: {place:?}");
    let mut all = listed();
    // (a list that failed says that nothing runs, and whoever waits for that would believe it)
    let (me, seen) = (rustix::process::getpid(), all.len());
    all.retain(|(pid, _)| *pid != me);
    assert!(all.len() < seen, "no list of what runs: {seen} lines");
    all.into_iter().filter(|(_, arguments)| arguments.contains(place.to_str().unwrap())).collect()
}
/// Whatever runs on this machine. (Not by `ps`: that takes a tenth of a second there, and a test asks hundreds of times. One that only
/// waits to be reaped has no arguments.)
#[cfg(target_os = "linux")]
fn listed() -> Vec<(Pid, String)> {
    let of_one = |entry: std::io::Result<fs::DirEntry>| {
        let pid = Pid::from_raw(entry.ok()?.file_name().to_str()?.parse().ok()?)?;
        let arguments = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
        let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
        let ppid = stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse::<i32>().ok().and_then(Pid::from_raw);
        Some((pid, ppid, String::from_utf8_lossy(&arguments).replace('\0', " ").trim().to_owned()))
    };
    let all: Vec<_> = fs::read_dir("/proc").unwrap().filter_map(of_one).collect();
    // A child between `fork` and `execve` (e.g. a startup probe spawned by `serve`) still carries its parent's
    // `/proc/<pid>/cmdline`. Exclude such transient pre-exec clones while still catching two real cores.
    all.iter()
        .filter(|(_, ppid, args)| !ppid.is_some_and(|parent| !args.is_empty() && all.iter().any(|(other, _, other_args)| *other == parent && other_args == args)))
        .map(|(pid, _, args)| (*pid, args.clone()))
        .collect()
}
#[cfg(target_os = "macos")]
fn listed() -> Vec<(Pid, String)> {
    // SAFETY: `getuid` has no preconditions.
    let my_uid = unsafe { libc::getuid() };
    let mut raw = vec![0 as libc::c_int; 256];
    let count = loop {
        // SAFETY: `raw` is writable up to its byte length.
        let n = unsafe { libc::proc_listallpids(raw.as_mut_ptr().cast(), std::mem::size_of_val(&raw[..]) as libc::c_int) };
        assert!(n > 0, "proc_listallpids failed: {}", std::io::Error::last_os_error());
        let n = n as usize;
        if n < raw.len() {
            break n;
        }
        raw.resize(2 * n, 0);
    };
    static ARGMAX: std::sync::OnceLock<usize> = std::sync::OnceLock::new();
    let argmax = *ARGMAX.get_or_init(|| {
        let mut mib = [libc::CTL_KERN, libc::KERN_ARGMAX];
        let mut max: libc::c_int = 0;
        let mut len = std::mem::size_of::<libc::c_int>();
        // SAFETY: `mib` has 2 elements and `max` is a writable `c_int`.
        let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 2, (&raw mut max).cast(), &mut len, std::ptr::null_mut(), 0) };
        if rc == 0 && max > 0 { max as usize } else { 1024 * 1024 }
    });
    let mut buf = vec![0_u8; argmax];
    let mut out = Vec::new();
    for &pid in &raw[..count] {
        let Some(typed) = Pid::from_raw(pid) else { continue };
        // SAFETY: `proc_bsdshortinfo` is plain integer fields; kernel fills at most `size_of` bytes.
        let mut info: libc::proc_bsdshortinfo = unsafe { std::mem::zeroed() };
        let info_len = std::mem::size_of::<libc::proc_bsdshortinfo>() as libc::c_int;
        // SAFETY: `info` is writable up to `info_len` bytes, matching `PROC_PIDT_SHORTBSDINFO`.
        let got = unsafe { libc::proc_pidinfo(pid, libc::PROC_PIDT_SHORTBSDINFO, 0, (&raw mut info).cast(), info_len) };
        if got != info_len || info.pbsi_uid != my_uid || info.pbsi_status == libc::SZOMB {
            continue;
        }
        let mut mib = [libc::CTL_KERN, libc::KERN_PROCARGS2, pid];
        let mut len = buf.len();
        // SAFETY: `mib` has 3 elements and `buf` has `len` writable bytes.
        let rc = unsafe { libc::sysctl(mib.as_mut_ptr(), 3, buf.as_mut_ptr().cast(), &mut len, std::ptr::null_mut(), 0) };
        if rc != 0 || len < 4 {
            continue;
        }
        let argc = i32::from_ne_bytes(buf[..4].try_into().unwrap()).max(0) as usize;
        let slice = &buf[4..len];
        let Some(after_exec) = slice.iter().position(|&b| b == 0) else { continue };
        let mut pos = after_exec;
        while pos < slice.len() && slice[pos] == 0 {
            pos += 1;
        }
        let mut args = Vec::with_capacity(argc.min(64));
        for _ in 0..argc {
            if pos >= slice.len() {
                break;
            }
            let end = slice[pos..].iter().position(|&b| b == 0).map_or(slice.len(), |off| pos + off);
            args.push(String::from_utf8_lossy(&slice[pos..end]));
            pos = end + 1;
        }
        if !args.is_empty() {
            out.push((typed, args.join(" ")));
        }
    }
    out
}
#[cfg(not(any(target_os = "linux", target_os = "macos")))]
fn listed() -> Vec<(Pid, String)> {
    let listed = Command::new("/bin/ps").args(["-A", "-ww", "-o", "pid=,stat=,args="]).output().unwrap();
    assert!(listed.status.success(), "{}, {}", listed.status, String::from_utf8_lossy(&listed.stderr));
    let of_a_line = |line: &str| {
        let (pid, rest) = line.trim_start().split_once(char::is_whitespace)?;
        let (state, arguments) = rest.trim_start().split_once(char::is_whitespace)?;
        (!state.starts_with('Z')).then_some((Pid::from_raw(pid.parse().ok()?)?, arguments.trim().to_owned()))
    };
    String::from_utf8_lossy(&listed.stdout).lines().filter_map(of_a_line).collect()
}

/// The real session holder, built beside this program.
pub fn holder() -> PathBuf {
    let holder = Path::new(env!("CARGO_BIN_EXE_deckhand-core-serve")).with_file_name("deckhand-core");
    // (cargo writes down beside it what it was built from. Nothing builds it anew for these tests alone)
    let sources = fs::read_to_string(holder.with_extension("d")).unwrap_or_default();
    let changed = |path: &Path| fs::metadata(path).and_then(|about| about.modified()).ok();
    let is_old = sources.split_whitespace().skip(1).any(|source| changed(Path::new(source)) > changed(&holder));
    assert!(!sources.is_empty() && !is_old, "the session holder is missing or older than its sources: cargo build -p deckhand-holder");
    holder
}

/// A program without what only a debugger reads: each launch reads all of it. It is made once for all tests, beside the program that it
/// is of.
fn slim(program: &Path) -> PathBuf {
    let made = |path: &Path| fs::metadata(path).and_then(|about| about.modified());
    let slim = program.with_extension("slim");
    let one = fs::File::create(program.with_extension("slim-lock")).unwrap();
    assert!(lock::wait_for(&one, Instant::now() + SOON).unwrap());
    if !made(&slim).is_ok_and(|its| its > made(program).unwrap()) {
        let new = program.with_extension("slim-new");
        let mut command = Command::new("strip");
        if !cfg!(target_os = "macos") {
            command.arg("-s");
        }
        let done = command.arg("-o").args([&new, program]).output().expect("whoever can link has this");
        assert!(done.status.success(), "{done:?}");
        fs::rename(new, &slim).unwrap();
    }
    slim
}

/// What is there after these were installed one after the other, and the versions. It is made once for all tests, by real installs,
/// beside the program that it is of: each reads all of a program several times.
fn installed_once(marks: &[&str]) -> PathBuf {
    let program = std::env::current_exe().unwrap();
    let newest = [program.clone(), holder()].map(|program| fs::metadata(slim(&program)).unwrap().modified().unwrap()).into_iter().max();
    let made = program.with_extension(format!("has-{}", marks.join("-")));
    let one = fs::File::create(program.with_extension("has-lock")).unwrap();
    assert!(lock::wait_for(&one, Instant::now() + SOON).unwrap());
    if fs::metadata(made.join("versions")).and_then(|about| about.modified()).ok() <= newest {
        let _ = fs::remove_dir_all(&made);
        fs::create_dir(&made).unwrap();
        let rig = Rig::new();
        let versions = marks.iter().map(|mark| rig.install(&rig.package(mark))).collect::<Vec<_>>();
        copy_folder(rig.cores().folder(), &made.join("core"));
        fs::write(made.join("versions"), versions.join("\n")).unwrap(); // (the last: whoever is killed before has made nothing)
    }
    made
}
/// On APFS, cloning a stripped test binary avoids writing ~90 MB per install while still giving each copy its own inode.
fn copy_file(from: &Path, to: &Path) {
    #[cfg(target_os = "macos")]
    if let (Ok(src), Ok(dst)) = (std::ffi::CString::new(from.as_os_str().as_bytes()), std::ffi::CString::new(to.as_os_str().as_bytes())) {
        // SAFETY: both pointers are valid NUL-terminated C strings.
        if unsafe { libc::clonefile(src.as_ptr(), dst.as_ptr(), 0) } == 0 {
            return;
        }
    }
    fs::copy(from, to).unwrap();
}
/// With its links and permissions.
fn copy_folder(from: &Path, to: &Path) {
    fs::create_dir(to).unwrap();
    for entry in fs::read_dir(from).unwrap() {
        let entry = entry.unwrap();
        let (kind, from, to) = (entry.file_type().unwrap(), entry.path(), to.join(entry.file_name()));
        if kind.is_symlink() {
            symlink(fs::read_link(from).unwrap(), to).unwrap();
        } else if kind.is_dir() {
            copy_folder(&from, &to);
        } else {
            copy_file(&from, &to);
        }
    }
    fs::set_permissions(to, fs::metadata(from).unwrap().permissions()).unwrap();
}

/// A folder as a release has it. Returns the core's program in it.
pub fn package(folder: &Path, mark: &str, core: &Path, holder: &Path) -> PathBuf {
    let programs = if cfg!(target_os = "macos") { folder.join("Deckhand Core.app/Contents/MacOS") } else { folder.into() };
    let others = if cfg!(target_os = "macos") { folder.join("Deckhand Core.app/Contents/Resources/integrations") } else { folder.into() };
    fs::create_dir_all(&programs).unwrap();
    // never over a file that is there: macOS would forget whose a program is that runs from it
    let put = |from: &Path, name: &str| {
        copy_file(from, &programs.join(name));
        fs::set_permissions(programs.join(name), PermissionsExt::from_mode(0o755)).unwrap();
    };
    put(core, places::CORE);
    put(holder, places::HOLDER);
    for name in ["deckhand", "deckhand-plugin-host"] {
        put(Path::new("/usr/bin/true"), name);
    }
    for name in ["pi/lib", "claude-code", "copilot"] {
        fs::create_dir_all(others.join(name)).unwrap();
        fs::write(others.join(name).join("mark"), mark).unwrap();
    }
    if cfg!(target_os = "macos") {
        let list = r#"<?xml version="1.0" encoding="UTF-8"?><plist version="1.0"><dict><key>CFBundleExecutable</key><string>deckhand-core</string><key>CFBundleIdentifier</key><string>dev.deckhand.core</string><key>CFBundlePackageType</key><string>APPL</string><key>LSUIElement</key><true/></dict></plist>"#;
        fs::write(folder.join("Deckhand Core.app/Contents/Info.plist"), list).unwrap();
        // signed by nobody, with these names. No keychain is asked
        for (name, path) in [("dev.deckhand.cli", "deckhand"), ("dev.deckhand.plugin-host", "deckhand-plugin-host"), ("dev.deckhand.core", places::CORE), ("dev.deckhand.core", "../..")] {
            let signed = Command::new("/usr/bin/codesign").args(["-f", "-s", "-", "-i", name]).arg(programs.join(path)).output().unwrap();
            assert!(signed.status.success(), "{signed:?}");
        }
    }
    programs.join(places::CORE)
}

pub fn names(folder: &Path) -> Vec<String> {
    let mut names: Vec<_> = fs::read_dir(folder).into_iter().flatten().map(|entry| entry.unwrap().file_name().into_string().unwrap()).collect();
    names.sort();
    names
}

/// All that is in a folder, with what can be seen of each: contents, permissions, times, links, and which file it is.
pub fn picture(folder: &Path) -> BTreeMap<PathBuf, String> {
    let mut all = BTreeMap::new();
    let mut folders = vec![folder.to_owned()];
    while let Some(folder) = folders.pop() {
        for entry in fs::read_dir(&folder).unwrap() {
            let path = entry.unwrap().path();
            let about = path.symlink_metadata().unwrap();
            let mut said = format!("{:o} {} {} {}.{}", about.mode(), about.ino(), about.uid(), about.mtime(), about.mtime_nsec());
            if about.is_symlink() {
                write!(said, " -> {}", fs::read_link(&path).unwrap().display()).unwrap();
            } else if about.is_file() {
                write!(said, " {}", about.len()).unwrap();
                // (a program isn't read: whoever writes to it changes its time)
                if about.len() < 1 << 20 {
                    write!(said, " {}", deckhand_release::Digest::of(&fs::read(&path).unwrap()[..]).unwrap().sha256()).unwrap();
                }
            } else if about.is_dir() {
                folders.push(path.clone());
            }
            all.insert(path, said);
        }
    }
    all
}
