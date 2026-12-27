//! The public switch steps against a throwaway pair of data folders.

use std::collections::BTreeMap;
use std::fs::{self, File};
use std::io;
use std::os::unix::fs::{DirBuilderExt, MetadataExt, symlink};
use std::path::{Path, PathBuf};

use super::look::{self, Identity, Process, Processes, Role};
use super::*;
use crate::link;

struct Home {
    _temp: tempfile::TempDir,
    places: [Places; 2],
    data: PathBuf,
    old: PathBuf,
}

impl Home {
    fn new() -> Self {
        let temp = tempfile::Builder::new().prefix("dh").tempdir_in(fs::canonicalize("/tmp").unwrap()).unwrap();
        let root = temp.path().canonicalize().unwrap();
        let [home, scratch] = ["home", "scratch"].map(|name| root.join(name));
        let [data, old] = deckhand_os::places::data_folders(&home);
        for path in [&home, &scratch, &data, &root.join("run")] {
            fs::DirBuilder::new().recursive(true).mode(0o700).create(path).unwrap();
        }
        let places = [(&data, "run"), (&old, "old-run")].map(|(folder, run)| Places::new(&home, Folders { data: folder.clone(), run: root.join(run) }, vec![], &scratch));
        fs::write(
            data.join("workspace.json"),
            r#"{"v":1,"open_sessions":[{"pi_session_id":"chat","cwd":"/a","tabs":[{"kind":"shell","cwd":"/a"},{"kind":"browser","url":"https://example.invalid/path?hidden#also-hidden"}]}]}"#,
        )
        .unwrap();
        Self { _temp: temp, places, data, old }
    }
}

type OnSignal = Box<dyn FnMut(i32, &mut Vec<Process>)>;

#[derive(Default)]
struct World {
    live: Vec<Process>,
    signals: Vec<(i32, stop::Request)>,
    on_signal: Option<OnSignal>,
    replacement: Option<Process>,
    uncertain: bool,
    refuses: bool,
    full: bool,
    arrives_during_backup: bool,
}

impl Processes for World {
    fn user(&self) -> u32 {
        42
    }
    fn list(&mut self, folders: &Folders) -> io::Result<Vec<Process>> {
        if self.arrives_during_backup && folders.data.join("backups").exists() {
            self.arrives_during_backup = false;
            self.live.push(process(31, Role::Service("late".into())));
        }
        Ok(if folders.data.join("workspace.json").exists() { self.live.clone() } else { vec![] })
    }
    fn answers(&mut self, socket: &Path) -> io::Result<bool> {
        deckhand_os::sock::is_answered(socket)
    }
}

fn process(pid: i32, role: Role) -> Process {
    Process { who: Identity { pid, birth: 1, user: 42, program: format!("program-{pid}") }, group: pid, conversation: None, role }
}

type Image = BTreeMap<PathBuf, (u32, u64, i64, i64, Vec<u8>)>;
fn image(root: &Path) -> Image {
    let mut all = Image::new();
    let mut todo = vec![root.to_owned()];
    while let Some(path) = todo.pop() {
        let m = path.symlink_metadata().unwrap();
        if m.is_dir() {
            todo.extend(look::names(&path).unwrap());
        }
        let contents = if m.is_file() { fs::read(&path).unwrap() } else { vec![] };
        all.insert(path, (m.mode(), m.ino(), m.mtime(), m.mtime_nsec(), contents));
    }
    all
}

#[test]
fn checking_is_read_only_and_finds_a_lone_holder() {
    let h = Home::new();
    let mut world = World::default();
    let lock = File::create(h.data.join("instance.lock")).unwrap();
    lock.lock_shared().unwrap();
    fs::write(h.data.join("workspace.json.tmp"), "leave it").unwrap();
    let before = (image(&h.data), image(&h.places[0].folders.run));
    for _ in 0..3 {
        let report = look::check(&h.places, &mut world).unwrap();
        assert!(report.running);
        assert_eq!(report.list.sessions.len(), 1);
        let text = serde_json::to_string(&report).unwrap();
        assert!(text.contains("example.invalid/path") && !text.contains("hidden"));
        assert_eq!((image(&h.data), image(&h.places[0].folders.run)), before);
    }
    drop(lock);
    assert!(!look::check(&h.places, &mut world).unwrap().running);
    let socket = h.places[0].folders.run.join("holder-12345678.sock");
    let _listener = deckhand_os::sock::listen(&socket).unwrap();
    let before = (image(&h.data), image(&h.places[0].folders.run));
    assert!(look::check(&h.places, &mut world).unwrap().running);
    assert_eq!((image(&h.data), image(&h.places[0].folders.run)), before);
}

#[test]
fn two_data_folders_require_one_unambiguous_source() {
    let h = Home::new();
    let check = || look::check(&h.places, &mut World::default());
    symlink(&h.data, &h.old).unwrap();
    assert_eq!(check().unwrap().data, h.data);
    fs::remove_file(&h.old).unwrap();
    fs::create_dir(&h.old).unwrap();
    fs::write(h.old.join("workspace.json"), r#"{"v":1}"#).unwrap();
    let why = check().unwrap_err().to_string();
    assert!(why.contains(&*h.data.to_string_lossy()) && why.contains(&*h.old.to_string_lossy()));
    fs::remove_file(h.data.join("workspace.json")).unwrap();
    assert_eq!(check().unwrap().data, h.old);
    for root in [&h.data, &h.old] {
        fs::write(root.join("unrelated"), root.as_os_str().as_encoded_bytes()).unwrap();
    }
    let before = [image(&h.data), image(&h.old)];
    publish::publish(start(&h, &mut World::default()).unwrap()).unwrap();
    assert!(h.old.join("v2").is_dir() && !h.data.join("v2").exists());
    for (root, original) in [&h.data, &h.old].into_iter().zip(before) {
        let after = image(root);
        assert_eq!(after[root].1, original[root].1); // same directory; new locks change its mtime
        for (path, was) in original {
            if &path != root {
                assert_eq!(after.get(&path), Some(&was));
            }
        }
    }
}

#[test]
fn a_shared_run_folder_does_not_make_two_sources() {
    let mut h = Home::new();
    fs::create_dir(&h.old).unwrap();
    h.places[1].folders.run = h.places[0].folders.run.clone();
    let socket = h.places[0].folders.run.join("holder-12345678.sock");
    let _listener = deckhand_os::sock::listen(&socket).unwrap();
    let mut world = World::default();
    for data in [&h.data, &h.old] {
        if data == &h.old {
            fs::rename(h.data.join("workspace.json"), h.old.join("workspace.json")).unwrap();
        }
        let report = look::check(&h.places, &mut world).unwrap();
        assert_eq!(&report.data, data);
        assert!(report.running && report.list.holders.contains(&socket));
    }
}

use stop::{Control, Request, stop};

impl Control for World {
    fn available(&self, _: &Path) -> io::Result<u64> {
        Ok(if self.full { 0 } else { u64::MAX })
    }
    fn current(&mut self, pid: i32) -> io::Result<Option<(Identity, i32)>> {
        if self.uncertain {
            return Err(io::Error::other("unknown"));
        }
        Ok(self.replacement.iter().chain(&self.live).find(|p| p.who.pid == pid).map(|p| (p.who.clone(), p.group)))
    }
    fn signal(&mut self, p: &Identity, request: Request) -> io::Result<()> {
        self.signals.push((p.pid, request));
        if self.refuses {
            return Err(io::Error::other("unsaved work"));
        }
        self.live.retain(|x| &x.who != p);
        if let Some(action) = &mut self.on_signal {
            action(p.pid, &mut self.live);
        }
        Ok(())
    }
    fn wait(&mut self, _: &Identity, _: std::time::Duration) -> io::Result<()> {
        Ok(())
    }
}

fn start<'a>(h: &'a Home, world: &mut World) -> io::Result<switch::Switch<'a>> {
    stop(&h.places, &look::check(&h.places, world)?, 4096, world)
}

#[test]
fn consent_and_space_are_checked_before_signalling() {
    let h = Home::new();
    let mut world = World { live: vec![process(20, Role::Window)], ..World::default() };
    let report = look::check(&h.places, &mut world).unwrap();
    world.live.push(process(30, Role::Job("late".into())));
    assert!(stop(&h.places, &report, 4096, &mut world).is_err());
    world.full = true;
    assert!(start(&h, &mut world).is_err());
    world.full = false;
    fs::set_permissions(&h.data, std::os::unix::fs::PermissionsExt::from_mode(0o500)).unwrap();
    assert!(start(&h, &mut world).is_err());
    fs::set_permissions(&h.data, std::os::unix::fs::PermissionsExt::from_mode(0o700)).unwrap();
    world.arrives_during_backup = true;
    assert!(start(&h, &mut world).is_err());
    assert!(!world.arrives_during_backup);
    assert!(!h.data.join("v2-switch.json").exists() && world.signals.is_empty());
}

#[test]
fn identity_is_checked_again_for_each_signal() {
    for change in 0..4 {
        let h = Home::new();
        let p = process(12, Role::Service("worker".into()));
        let mut other = p.clone();
        match change {
            0 => other.who.birth += 1,
            1 => other.who.program.push('x'),
            2 => other.who.user += 1,
            _ => other.group += 1,
        }
        let mut world = World { live: vec![p], replacement: Some(other), ..World::default() };
        assert!(start(&h, &mut world).is_err());
        assert!(world.signals.is_empty());
    }
}

#[test]
fn window_then_core_saves_the_shell_before_holder_and_survivors() {
    let h = Home::new();
    let data = h.data.clone();
    fs::create_dir(&h.old).unwrap();
    fs::write(data.join("services.json"), r#"{"v":1,"services":[{"id":"u/server","previous":{"pid":15,"pgid":15,"start_time":1}}]}"#).unwrap();
    fs::write(data.join("mod-execs"), "16 1\n").unwrap();
    let mut world = World {
        live: vec![
            process(10, Role::Holder),
            process(11, Role::Window),
            process(12, Role::Core { unit: true }),
            process(13, Role::Job("agent".into())),
            process(15, Role::Other),
            process(16, Role::Other),
        ],
        ..World::default()
    };
    world.on_signal = Some(Box::new(move |pid, live| {
        if pid == 12 {
            assert!(live.iter().any(|p| p.role == Role::Holder));
            let file = data.join("workspace.json");
            fs::write(&file, fs::read_to_string(&file).unwrap().replace("/a", "/changed")).unwrap();
        }
    }));
    let switch = start(&h, &mut world).unwrap();
    assert_eq!(world.signals, [(11, Request::QuitWindow), (12, Request::StopUnit), (10, Request::Terminate), (13, Request::Terminate), (16, Request::TerminateGroup), (15, Request::TerminateGroup)]);
    assert_eq!(switch.source().workspace.as_ref().unwrap().it.sessions[0].cwd, "/changed");
    for dir in [&h.data, &h.old] {
        for name in locks::LOCKS {
            assert!(File::open(dir.join(name)).unwrap().try_lock_shared().is_err());
        }
    }
    drop(switch);
    assert_eq!(look::check(&h.places, &mut world).unwrap().data, h.data);
}

#[test]
fn a_refusal_restart_or_missing_save_keeps_the_holder_and_old_copy() {
    for cause in 0..5 {
        let h = Home::new();
        let data = h.data.clone();
        fs::create_dir(data.join("recovery")).unwrap();
        fs::write(data.join("recovery/a.djr"), "earlier").unwrap();
        let mut world = World { live: vec![process(11, Role::Window), process(12, Role::Core { unit: false }), process(13, Role::Holder)], refuses: cause == 0, ..World::default() };
        world.on_signal = Some(Box::new(move |pid, live| {
            if pid == 12 {
                match cause {
                    1 => live.push(process(14, Role::Core { unit: false })),
                    2 => live.push(process(15, Role::Holder)),
                    3 => fs::remove_file(data.join("recovery/a.djr")).unwrap(),
                    _ => fs::write(data.join("workspace.json"), r#"{"v":1}"#).unwrap(),
                }
            }
        }));
        assert!(start(&h, &mut world).is_err());
        assert!(world.live.iter().any(|p| p.role == Role::Holder));
        assert_eq!(fs::read(h.data.join("backups/before-1/data/recovery/a.djr")).unwrap(), b"earlier");
        assert!(may_start_core(&h.places, &mut world).is_err());
    }
}

const JOURNAL: &str = "{\"v\":1,\"path\":\"/x\"}\n{\"rev\":1,\"snap\":\"earlier\",\"crc\":1377232453}\n";

#[test]
fn fresh_consent_after_unsaved_work_uses_the_new_list() {
    let h = Home::new();
    fs::create_dir(h.data.join("recovery")).unwrap();
    fs::write(h.data.join("recovery/a.djr"), JOURNAL).unwrap();
    let mut world = World { live: vec![process(11, Role::Window), process(12, Role::Core { unit: false })], refuses: true, ..World::default() };
    assert!(start(&h, &mut world).is_err());
    assert_eq!(world.signals, [(11, Request::QuitWindow)]);
    fs::remove_file(h.data.join("recovery/a.djr")).unwrap();
    fs::write(h.data.join("workspace.json"), r#"{"v":1}"#).unwrap();
    world.refuses = false;
    publish::publish(start(&h, &mut world).unwrap()).unwrap();
    assert_eq!(world.signals.last(), Some(&(12, Request::Terminate)));
    assert_eq!(fs::read_to_string(h.data.join("backups/before-1/data/recovery/a.djr")).unwrap(), JOURNAL);

    // Also when the user saves work and then quits or restarts v1 before retrying.
    for next_live in [vec![], vec![process(99, Role::Window), process(100, Role::Core { unit: false })]] {
        let h = Home::new();
        fs::create_dir(h.data.join("recovery")).unwrap();
        fs::write(h.data.join("recovery/a.djr"), JOURNAL).unwrap();
        let mut world = World { live: vec![process(11, Role::Window), process(12, Role::Core { unit: false })], refuses: true, ..World::default() };
        assert!(start(&h, &mut world).is_err());
        fs::remove_file(h.data.join("recovery/a.djr")).unwrap();
        fs::write(h.data.join("workspace.json"), r#"{"v":1}"#).unwrap();
        world.refuses = false;
        world.live = next_live;
        publish::publish(start(&h, &mut world).unwrap()).unwrap();
    }
}

#[test]
fn corruption_during_shutdown_still_blocks_a_retry() {
    for corrupt in ["truncated", &format!("{JOURNAL}broken")] {
        let h = Home::new();
        fs::create_dir(h.data.join("recovery")).unwrap();
        let journal = h.data.join("recovery/a.djr");
        fs::write(&journal, JOURNAL).unwrap();
        let corrupt = corrupt.to_owned();
        let mut world = World { live: vec![process(12, Role::Core { unit: false }), process(13, Role::Holder)], ..World::default() };
        assert!(look::check(&h.places, &mut world).unwrap().unreadable.is_empty());
        world.on_signal = Some(Box::new(move |_, _| fs::write(&journal, &corrupt).unwrap()));
        for _ in 0..2 {
            assert!(start(&h, &mut world).is_err());
            assert_eq!(world.signals, [(12, Request::Terminate)]);
        }
        assert_eq!(fs::read_to_string(h.data.join("backups/before-1/data/recovery/a.djr")).unwrap(), JOURNAL);
    }
}

#[test]
fn the_default_workspace_beside_a_set_aside_copy_needs_a_decision() {
    let h = Home::new();
    let aside = h.data.join("workspace.json.bad-1700000000");
    fs::write(&aside, "{").unwrap();
    File::open(&aside).unwrap().set_modified(std::time::UNIX_EPOCH + std::time::Duration::from_secs(1699999995)).unwrap();
    let workspace = h.data.join("workspace.json");
    let full = fs::read(&workspace).unwrap();
    fs::write(&workspace, r#"{"v":1,"projects":[{"cwd":"/a"}],"open_sessions":[],"settings":{"setup_seen":true}}"#).unwrap();
    let mut world = World { live: vec![process(11, Role::Window)], ..World::default() };
    assert!(start(&h, &mut world).is_err());
    assert!(world.signals.is_empty());
    fs::write(workspace, full).unwrap();
    assert!(start(&h, &mut world).is_ok());
}

#[test]
fn writers_are_durable_before_the_first_stop() {
    let h = Home::new();
    let mut world = World { live: vec![process(9, Role::Window), process(10, Role::CoreChild), process(11, Role::HolderChild), process(12, Role::KeeperChild)], refuses: true, ..World::default() };
    for p in &mut world.live[1..] {
        p.conversation = Some("chat".into());
    }
    assert!(start(&h, &mut world).is_err());
    let saved = switch::Record::load(&look::check(&h.places, &mut world).unwrap()).unwrap().unwrap();
    assert_eq!(saved.writers, world.live[1..]);
    world.live.clear();
    world.uncertain = true;
    let switch = start(&h, &mut world).unwrap();
    fs::write(switch.stage().join("state"), "ready").unwrap();
    publish::publish(switch).unwrap();
    let permit = may_start_core(&h.places, &mut world).unwrap().unwrap();
    assert!(!permit.may_resume("chat", &mut world));
    assert!(permit.may_resume("another", &mut world));
    world.uncertain = false;
    world.live.push(process(12, Role::KeeperChild));
    assert!(!permit.may_resume("chat", &mut world));
    world.live.clear();
    assert!(permit.may_resume("chat", &mut world));
}

#[test]
fn a_throwaway_writer_that_ignores_hangup_is_stopped() {
    use deckhand_os::process;
    use rustix::process::{Pid, Signal, kill_process};
    use std::io::{Read, Write};
    use std::os::unix::process::CommandExt;
    use std::process::{Child, Command, Stdio};

    struct Writer(Child);
    impl Drop for Writer {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }
    impl Writer {
        fn pid(&self) -> Pid {
            Pid::from_raw(self.0.id() as i32).unwrap()
        }
    }
    impl Processes for Writer {
        fn user(&self) -> u32 {
            rustix::process::getuid().as_raw()
        }
        fn list(&mut self, _: &Folders) -> io::Result<Vec<Process>> {
            let Some((who, group)) = self.current(self.pid().as_raw_nonzero().get())? else { return Ok(vec![]) };
            Ok(vec![Process { who, group, conversation: Some("chat".into()), role: Role::KeeperChild }])
        }
        fn answers(&mut self, _: &Path) -> io::Result<bool> {
            unreachable!()
        }
    }
    impl Control for Writer {
        fn current(&mut self, pid: i32) -> io::Result<Option<(Identity, i32)>> {
            assert_eq!(pid as u32, self.0.id());
            if self.0.try_wait()?.is_some() {
                return Ok(None);
            }
            let program = format!("{:?}", process::program(self.pid()).unwrap());
            Ok(Some((Identity { pid, user: self.user(), program, birth: process::born(self.pid()).unwrap() }, pid)))
        }
        fn signal(&mut self, p: &Identity, request: Request) -> io::Result<()> {
            assert_eq!(request, Request::Terminate);
            assert_eq!(self.current(p.pid)?.unwrap().0, *p);
            kill_process(self.pid(), Signal::TERM)?;
            self.0.wait()?;
            Ok(())
        }
        fn wait(&mut self, _: &Identity, _: std::time::Duration) -> io::Result<()> {
            Ok(())
        }
    }
    let h = Home::new();
    // EOF on the test's pipe ends the child even if the runner itself dies.
    let mut child = Writer(
        Command::new("/bin/sh")
            .env_clear()
            .env("HOME", &h.places[0].home)
            .current_dir(&h.places[0].home)
            .process_group(0)
            .arg("-c")
            .arg("trap '' HUP; printf r; while read line; do echo written >> chat; printf w; done")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap(),
    );
    let mut ready = [0];
    child.0.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
    kill_process(child.pid(), Signal::HUP).unwrap();
    child.0.stdin.as_mut().unwrap().write_all(b"go\n").unwrap();
    child.0.stdout.as_mut().unwrap().read_exact(&mut ready).unwrap();
    assert_eq!(fs::read(h.places[0].home.join("chat")).unwrap(), b"written\n");
    let report = look::check(&h.places, &mut child).unwrap();
    let _switch = stop(&h.places, &report, 4096, &mut child).unwrap();
    assert!(child.0.try_wait().unwrap().is_some());
}

fn workspace_with_notes(h: &Home, search: &Path) -> PathBuf {
    let main = &h.places[0].home;
    let notes = main.join("memory");
    fs::create_dir(&notes).unwrap();
    fs::write(notes.join("FORGOTTEN.md"), "forgotten").unwrap();
    let w = serde_json::json!({"v":1,"settings":{"home_dir":main,"folders":{"memory":search}}});
    fs::write(h.data.join("workspace.json"), w.to_string()).unwrap();
    notes
}

#[test]
fn backups_are_private_exact_and_exclude_whole_credentials() {
    let h = Home::new();
    let notes = workspace_with_notes(&h, Path::new(""));
    let private = ["made", "up"].concat();
    for name in ["tokens.json", "handover.json", "web-devices.json", "web_push_vapid.json", "web_push_subscriptions.json", "usage-salt"] {
        fs::write(h.data.join(name), &private).unwrap();
    }
    fs::write(notes.join("auth.json"), &private).unwrap();
    fs::write(notes.join("USER.md"), b"\x00raw\xff").unwrap();
    let _switch = start(&h, &mut World::default()).unwrap();
    let backup = h.data.join("backups/v1-1");
    for (path, (mode, _, _, _, bytes)) in image(&backup) {
        assert_eq!(mode & 0o777, if path.is_dir() { 0o700 } else { 0o600 });
        assert_ne!(bytes, private.as_bytes());
    }
    assert_eq!(fs::read(backup.join("notes/USER.md")).unwrap(), b"\x00raw\xff");
    assert_eq!(fs::read(backup.join("data/workspace.json")).unwrap(), fs::read(h.data.join("workspace.json")).unwrap());
    let manifest = fs::read_to_string(backup.join("manifest.json")).unwrap();
    for name in ["tokens.json", "handover.json", "web-devices.json", "web_push_vapid.json", "web_push_subscriptions.json", "usage-salt", "auth.json", "sign-in"] {
        assert!(manifest.contains(name));
    }
}

#[test]
fn no_private_copy_is_inside_a_resolved_search_root() {
    for name in ["", "backups", "v2", "v2.kept-1"] {
        let h = Home::new();
        let target = h.data.join(name);
        if !target.exists() {
            fs::create_dir(&target).unwrap();
        }
        let link = h.places[0].home.join("alias");
        symlink(&target, &link).unwrap();
        workspace_with_notes(&h, &link);
        let mut world = World::default();
        let attempt = start(&h, &mut world).and_then(publish::publish);
        assert!(attempt.is_err(), "{name}");
        assert!(may_start_core(&h.places, &mut world).is_err());
    }
}

#[test]
fn fingerprint_tracks_forgetting_not_shared_runs_or_accounts() {
    let h = Home::new();
    let notes = workspace_with_notes(&h, Path::new(""));
    let mut world = World::default();
    publish::publish(start(&h, &mut world).unwrap()).unwrap();
    fs::create_dir_all(h.data.join("jobs/a/runs/1")).unwrap();
    fs::create_dir(h.data.join("antigravity")).unwrap();
    fs::write(h.data.join("jobs/a/runs/1/meta.json"), "{}").unwrap();
    fs::write(h.data.join("antigravity/accounts.json"), "{}").unwrap();
    assert!(may_start_core(&h.places, &mut world).unwrap().is_some());
    fs::write(notes.join("FORGOTTEN.md"), "another").unwrap();
    assert!(may_start_core(&h.places, &mut world).is_err());
    fs::write(notes.join("FORGOTTEN.md"), "forgotten").unwrap();
    fs::write(h.data.join("jobs/a/state.json"), "{}").unwrap();
    assert!(may_start_core(&h.places, &mut world).is_err());
}

#[test]
fn backup_follows_only_v1_store_links() {
    let h = Home::new();
    for name in ["antigravity/accounts.json", "jobs/a/state.json"] {
        let path = h.data.join(name);
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        let target = path.with_extension("actual");
        fs::write(&target, "{}").unwrap();
        symlink(target, path).unwrap();
    }
    publish::publish(start(&h, &mut World::default()).unwrap()).unwrap();
    for name in ["antigravity/accounts.json", "jobs/a/state.json"] {
        assert_eq!(fs::read(h.data.join("backups/v1-1/data").join(name)).unwrap(), b"{}");
    }
}

#[test]
fn unsafe_or_unreadable_stores_do_not_block_the_rest() {
    for kind in ["link", "hardlink", "mode"] {
        let h = Home::new();
        let path = h.data.join("services.json");
        let target = h.data.join("other");
        fs::write(&target, "{}").unwrap();
        match kind {
            "link" => symlink(target, &path).unwrap(),
            "hardlink" => fs::hard_link(target, &path).unwrap(),
            _ => {
                fs::rename(target, &path).unwrap();
                fs::set_permissions(&path, std::os::unix::fs::PermissionsExt::from_mode(0o044)).unwrap();
            }
        }
        publish::publish(start(&h, &mut World::default()).unwrap()).unwrap();
        let backup = h.data.join("backups/v1-1");
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(backup.join("manifest.json")).unwrap()).unwrap();
        assert_eq!(manifest["unreadable"], serde_json::json!(["data/services.json"]));
        assert!(!backup.join("data/services.json").exists());
        assert!(backup.join("data/workspace.json").exists());
    }
}

#[test]
fn followed_links_cannot_smuggle_excluded_stores_into_the_backup() {
    for name in ["usage-salt", "web_push_vapid.json", "handover.json", "grants.json", "antigravity/profiles/a/file", "auth.json", "secrets/foo.json", "repo/.git/config", "my_secret"] {
        let h = Home::new();
        let target = h.data.join(name);
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, "not for the backup").unwrap();
        symlink(target, h.data.join("machines.json")).unwrap();
        publish::publish(start(&h, &mut World::default()).unwrap()).unwrap();
        let backup = h.data.join("backups/v1-1");
        assert!(!backup.join("data/machines.json").exists(), "{name}");
        let manifest: serde_json::Value = serde_json::from_slice(&fs::read(backup.join("manifest.json")).unwrap()).unwrap();
        assert!(manifest["excluded"].as_array().unwrap().contains(&serde_json::json!("data/machines.json")));
    }
}

#[test]
fn hardlinked_workspace_or_recovery_refuses_to_switch_unbacked() {
    for rel in ["workspace.json", "recovery/a.djr"] {
        let h = Home::new();
        if rel.starts_with("recovery/") {
            fs::create_dir(h.data.join("recovery")).unwrap();
            fs::write(h.data.join(rel), JOURNAL).unwrap();
        }
        fs::hard_link(h.data.join(rel), h.data.join("external-link")).unwrap();
        assert!(start(&h, &mut World::default()).is_err(), "{rel}");
    }
}

#[test]
fn a_corrupt_timeline_is_preserved_without_a_partial_sqlite_copy() {
    let h = Home::new();
    fs::write(h.data.join("memory-timelines.db"), "not a database").unwrap();
    let mut world = World { live: vec![process(12, Role::Core { unit: false })], ..World::default() };
    publish::publish(start(&h, &mut world).unwrap()).unwrap();
    assert!(world.live.is_empty());
    let backup = h.data.join("backups/v1-1");
    assert_eq!(fs::read(backup.join("data/memory-timelines.db")).unwrap(), b"not a database");
    assert!(!backup.join("timelines.sqlite").exists());
    let manifest: serde_json::Value = serde_json::from_slice(&fs::read(backup.join("manifest.json")).unwrap()).unwrap();
    assert_eq!(manifest["unreadable"], serde_json::json!(["data/memory-timelines.db"]));
}

#[test]
fn timeline_rows_not_pages_and_a_wal_only_change_count() {
    let h = Home::new();
    let db = h.data.join("memory-timelines.db");
    let conn = rusqlite::Connection::open(&db).unwrap();
    conn.execute_batch("CREATE TABLE entries(scope, seq, at, actor, source, text); CREATE TABLE blocks(scope, lo, width, rev, summary); INSERT INTO entries VALUES('atlas',0,1,'user','','old');")
        .unwrap();
    let mut world = World::default();
    publish::publish(start(&h, &mut world).unwrap()).unwrap();
    conn.execute_batch("VACUUM; PRAGMA journal_mode=WAL;").unwrap();
    assert!(may_start_core(&h.places, &mut world).unwrap().is_some());
    let before = fs::read(&db).unwrap();
    conn.execute_batch("UPDATE entries SET text='new'").unwrap();
    assert_eq!(fs::read(&db).unwrap(), before);
    assert!(may_start_core(&h.places, &mut world).is_err());
    let saved = rusqlite::Connection::open(h.data.join("backups/v1-1/timelines.sqlite")).unwrap();
    assert_eq!(saved.query_row("SELECT text FROM entries", [], |r| r.get::<_, String>(0)).unwrap(), "old");
}

fn again(h: &Home) -> switch::Switch<'_> {
    let mut world = World::default();
    let first = start(h, &mut world).unwrap();
    fs::write(first.stage().join("state"), "first").unwrap();
    publish::publish(first).unwrap();
    assert!(may_start_core(&h.places, &mut world).unwrap().is_some());
    switch::rolled_back(&h.places, 1, &mut world).unwrap();
    assert!(may_start_core(&h.places, &mut world).is_err());
    fs::write(h.data.join("machines.json"), "{}").unwrap();
    let next = start(h, &mut world).unwrap();
    fs::write(next.stage().join("state"), "second").unwrap();
    fs::create_dir(h.data.join("plugins")).unwrap();
    stage_plugin(&next);
    next
}

fn stage_plugin(switch: &switch::Switch<'_>) {
    let plugin = switch.stage().join("plugins/example");
    fs::create_dir_all(&plugin).unwrap();
    fs::write(plugin.join("plugin.toml"), "sample").unwrap();
}

#[test]
fn neither_an_unknown_store_nor_a_changed_lock_is_replaced() {
    let h = Home::new();
    let next = again(&h);
    // The old store has moved, the staged one has not.
    switch::FAULT.set(Some((5, libc::ENOSPC)));
    assert!(publish::publish(next).is_err());
    assert_eq!(fs::read(h.data.join("v2.kept-2/state")).unwrap(), b"first");
    fs::create_dir(h.data.join("v2")).unwrap();
    fs::write(h.data.join("v2/unrelated"), "mine").unwrap();
    let before = image(&h.data);
    let mut world = World::default();
    assert!(publish::recover(&h.places, &mut world).is_err());
    assert_eq!(image(&h.data), before);
    let h = Home::new();
    let next = start(&h, &mut world).unwrap();
    fs::rename(h.data.join("core.lock"), h.data.join("earlier")).unwrap();
    fs::write(h.data.join("core.lock"), "").unwrap();
    assert!(publish::publish(next).is_err());
    assert!(!h.data.join("v2").exists());
}

#[test]
fn interrupted_publication_preserves_both_generations_and_all_of_v1() {
    let h = Home::new();
    let original = fs::read(h.data.join("workspace.json")).unwrap();
    let next = again(&h);
    let mut world = World::default();
    switch::FAULT.set(Some((3, libc::EACCES)));
    assert!(publish::publish(next).is_err());
    assert_eq!(fs::read(h.data.join("v2/state")).unwrap(), b"first");
    assert!(may_start_core(&h.places, &mut world).is_err());
    switch::FAULT.set(Some((1, libc::ENOSPC)));
    assert!(publish::recover(&h.places, &mut world).is_err());
    assert!(may_start_core(&h.places, &mut world).is_err());
    publish::recover(&h.places, &mut world).unwrap();
    publish::recover(&h.places, &mut world).unwrap();
    assert!(may_start_core(&h.places, &mut world).unwrap().is_some());
    assert_eq!(fs::read(h.data.join("v2/state")).unwrap(), b"second");
    assert_eq!(fs::read(h.data.join("v2.kept-2/state")).unwrap(), b"first");
    assert_eq!(fs::read(h.data.join("plugins/example/plugin.toml")).unwrap(), b"sample");
    assert_eq!(fs::read(h.data.join("workspace.json")).unwrap(), original);
    assert_eq!(fs::read(h.data.join("machines.json")).unwrap(), b"{}");
}

// Repeated durable writes run only on Linux. Interrupt recovery at each of its remaining write boundaries.
#[cfg(target_os = "linux")]
#[test]
#[ignore = "the same for long: two interruptions at every publication boundary"]
fn every_publish_boundary_is_retryable_twice() {
    // Both plans have ten boundaries: creating plugins on first install or keeping the previous store on a retry.
    for fresh in [true, false] {
        for first in 0..10 {
            for second in 0..=8 {
                let h = Home::new();
                let mut world = World::default();
                let next = if fresh {
                    let switch = start(&h, &mut world).unwrap();
                    assert!(!h.data.join("plugins").exists());
                    fs::write(switch.stage().join("state"), "second").unwrap();
                    stage_plugin(&switch);
                    switch
                } else {
                    again(&h)
                };
                switch::FAULT.set(Some((first, if second % 2 == 0 { libc::ENOSPC } else { libc::EACCES })));
                assert!(publish::publish(next).is_err());
                let done = if first == 0 {
                    // Intent not yet written; the stage isn't authority. Rebuild without reusing it.
                    let retry = start(&h, &mut world).unwrap();
                    fs::write(retry.stage().join("state"), "second").unwrap();
                    stage_plugin(&retry);
                    publish::publish(retry).unwrap();
                    true
                } else {
                    switch::FAULT.set(Some((second, libc::ENOSPC)));
                    let retry = publish::recover(&h.places, &mut world);
                    switch::FAULT.set(None);
                    if retry.is_err() {
                        publish::recover(&h.places, &mut world).unwrap();
                    }
                    retry.is_ok()
                };
                assert_eq!(fs::read(h.data.join("plugins/example/plugin.toml")).unwrap(), b"sample");
                assert_eq!(fs::read(h.data.join("v2/state")).unwrap(), b"second");
                if !fresh {
                    let kept = if first == 0 { "v2.kept-3/state" } else { "v2.kept-2/state" };
                    assert_eq!(fs::read(h.data.join(kept)).unwrap(), b"first");
                }
                if done {
                    break;
                }
            }
        }
    }
}

#[test]
fn the_whole_fixture_leaves_no_credential_or_changed_source() {
    let temp = tempfile::tempdir().unwrap();
    let root = temp.path().canonicalize().unwrap();
    let script = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/import-v1/make.py");
    assert!(std::process::Command::new("python3").env("HOME", &root).arg("-B").arg(script).arg(&root).status().unwrap().success());
    let scratch = root.join("copies");
    fs::create_dir(&scratch).unwrap();
    let places = ["data", "old"].map(|name| {
        let data = root.join(name);
        Places::new(&root.join("home"), Folders { run: data.join("run"), data }, vec![], &scratch)
    });
    let source = root.join("data");
    let before = image(&source);
    let mut world = World::default();
    let report = look::check(&places, &mut world).unwrap();
    assert_eq!(report.list.handed_over, [7]);
    let switch = stop(&places, &report, 4096, &mut world).unwrap();
    publish::publish(switch).unwrap();
    let marker = ["FAKE", "CREDENTIAL"].join("-");
    for (_, _, _, _, bytes) in image(&source.join("backups")).into_values() {
        assert!(!bytes.windows(marker.len()).any(|part| part == marker.as_bytes()));
    }
    let after = image(&source);
    for (path, was) in before {
        if path != source {
            assert_eq!(after.get(&path), Some(&was), "{}", path.display());
        }
    }
}

#[test]
fn holder_handoff_keeps_both_roots_excluded_and_the_old_choice() {
    let h = Home::new();
    fs::create_dir(&h.old).unwrap();
    fs::rename(h.data.join("workspace.json"), h.old.join("workspace.json")).unwrap();
    let mut world = World { live: vec![process(13, Role::Holder)], ..World::default() };
    let switch = start(&h, &mut world).unwrap();
    assert_eq!(switch.data(), h.old);
    publish::publish(switch).unwrap();
    let permit = may_start_core(&h.places, &mut world).unwrap().unwrap();
    let files: Vec<_> = permit.locks.instance_files().map(|f| f.try_clone().unwrap()).collect();
    drop(permit);
    assert_eq!(files.len(), 2);
    for root in [&h.data, &h.old] {
        assert!(File::open(root.join("instance.lock")).unwrap().try_lock_shared().is_err());
    }
    assert!(may_start_core(&h.places, &mut world).is_err());
    assert!(may_start_core_with_holder(&h.places, &mut world, &files[..1]).is_err());
    let report = look::check_with_holder(&h.places, &mut world, &files).unwrap();
    assert!(!report.running && report.data == h.old);
    let second = may_start_core_with_holder(&h.places, &mut world, &files).unwrap().unwrap();
    assert_eq!(second.locks.instance_files().count(), 2);
    drop(second);
    drop(files);
    assert_eq!(look::check(&h.places, &mut world).unwrap().data, h.old);
}

#[test]
fn the_start_gate_and_serve_share_the_same_lock() {
    let h = Home::new();
    let mut world = World::default();
    publish::publish(start(&h, &mut world).unwrap()).unwrap();
    let permit = may_start_core(&h.places, &mut world).unwrap().unwrap();
    let lock = permit.core_lock.try_clone().unwrap();
    assert!(deckhand_os::lock::is_at(&lock, &h.data.join("v2")));
    let result = link::serve(&h.places[0].folders.run, lock, |_| {
        assert!(link::the_lock(&h.data, std::time::Duration::ZERO).unwrap().is_none());
        Err(link::Instead::Fails("reached serve".into()))
    });
    assert_eq!(result.err().as_deref(), Some("reached serve"));
    drop(permit);
    assert!(link::the_lock(&h.data, std::time::Duration::ZERO).unwrap().is_some());
}

#[test]
fn a_missing_backup_or_late_consent_cannot_activate() {
    let h = Home::new();
    let mut world = World::default();
    let old = look::check(&h.places, &mut world).unwrap();
    publish::publish(stop(&h.places, &old, 4096, &mut world).unwrap()).unwrap();
    assert!(stop(&h.places, &old, 4096, &mut world).is_err());
    fs::write(h.data.join("backups/v1-1/data/workspace.json"), "different").unwrap();
    assert!(may_start_core(&h.places, &mut world).is_err());
    assert_eq!(look::check(&h.places, &mut world).unwrap().phase, Some(switch::Phase::Prepared));
}

#[test]
fn an_inherited_job_lock_is_not_a_proven_exit() {
    let h = Home::new();
    let job = h.data.join("jobs/a");
    fs::create_dir_all(&job).unwrap();
    let lock = File::create(job.join("run.lock")).unwrap();
    lock.lock().unwrap();
    let mut world = World::default();
    assert!(look::check(&h.places, &mut world).unwrap().running);
    assert!(start(&h, &mut world).is_err());
    drop(lock);
    assert!(start(&h, &mut world).is_ok());
}

#[test]
fn only_signed_off_stages_reach_the_start_gate() {
    let h = Home::new();
    let mut world = World::default();
    switch::SAVES.set(0);
    assert!(may_start_core(&h.places, &mut world).is_err());
    let switch = start(&h, &mut world).unwrap();
    assert_eq!(switch::SAVES.get(), 2); // before shutdown, after backup
    assert!(may_start_core(&h.places, &mut world).is_err());
    publish::publish(switch).unwrap();
    assert_eq!(switch::SAVES.get(), 4); // intent, prepared
    assert!(may_start_core(&h.places, &mut world).unwrap().is_some());
    assert!(may_start_core(&h.places, &mut world).unwrap().is_some());
    assert_eq!(switch::SAVES.get(), 5); // activation once
}

#[cfg(target_os = "linux")]
#[test]
fn interrupted_backup_or_activation_can_restart() {
    let mut reached = false;
    for at in 0..32 {
        let h = Home::new();
        let original = fs::read(h.data.join("workspace.json")).unwrap();
        let mut world = World::default();
        switch::FAULT.set(Some((at, libc::ENOSPC)));
        let result = start(&h, &mut world);
        switch::FAULT.set(None);
        if let Ok(switch) = result {
            publish::publish(switch).unwrap();
            for point in [0, 1] {
                switch::FAULT.set(Some((point, libc::ENOSPC)));
                assert!(may_start_core(&h.places, &mut world).is_err());
            }
            assert!(may_start_core(&h.places, &mut world).unwrap().is_some());
            reached = true;
            break;
        }
        assert_eq!(fs::read(h.data.join("workspace.json")).unwrap(), original);
        assert!(may_start_core(&h.places, &mut world).is_err());
        assert!(start(&h, &mut world).is_ok());
    }
    assert!(reached);
}
