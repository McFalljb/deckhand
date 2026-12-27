use std::{fs, os::fd::AsFd, os::unix::fs::symlink, path::Path, sync::mpsc, time::Instant};

use deckhand_holder_wire::launch::{Confinement, Role};
use deckhand_os::{
    poll::{self, Want},
    process::{Life, born, life, signal_group},
    wake::{self, Wakes},
};
use deckhand_protocol::command::files::{DiskHas, DiskHasNothing, OnDisk};
use deckhand_protocol::text::Sha256;
use rustix::process::Pid;
use sha2::{Digest, Sha256 as Hash};

use super::*;
use deckhand_core::{
    engine::io::{Save, files::*},
    model::place::Place,
};
use deckhand_files::{
    program::{End, RunError},
    save::Why,
};

/// Longer than anything here takes.
const LONG: Duration = Duration::from_secs(30);

type Does = Box<dyn FnOnce(&mut dyn Outside) -> Made + Send>;
struct This(Does);
impl std::fmt::Debug for This {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("This")
    }
}
impl Job for This {
    fn run(self: Box<Self>, outside: &mut dyn Outside) -> Made {
        (self.0)(outside)
    }
    fn as_any(&self) -> &dyn Any {
        self
    }
    fn is(&self, _: &dyn Job) -> bool {
        false
    }
}
fn job(does: impl FnOnce(&mut dyn Outside) -> Made + Send + 'static) -> Box<dyn Job> {
    Box::new(This(Box::new(does)))
}
fn says<T: Send + 'static>(what: T) -> Made {
    Ok(Box::new(what))
}
fn slot(pool: Pool, at: usize, generation: u64) -> Slot {
    Slot { pool, at, generation }
}

fn workers(home: &Path) -> (Workers, Wakes) {
    let (waker, wakes) = wake::pair().unwrap();
    (Workers::new(Places { home: Some(home.into()), data: home.join("data"), ..Places::default() }, Trash::Folder(home.join(".Trash")), waker), wakes)
}
/// As the core's loop does it: it sleeps until it is woken, and takes all that there is.
fn ends(workers: &Workers, wakes: &Wakes, wanted: usize) -> Vec<(Slot, Made)> {
    let (mut all, until) = (vec![], Instant::now() + LONG);
    while all.len() < wanted {
        assert!(Instant::now() < until, "only {} of {wanted} ended", all.len());
        let woken = poll::wait(&[Want { name: (), fd: wakes.as_fd(), read: true, write: false }], Some(LONG)).unwrap();
        assert!(!woken.is_empty(), "a job has ended, or none ever does, and nobody woke the loop");
        wakes.clear();
        while let Some(event) = workers.take() {
            let Event::Done { slot, made } = event else { panic!("{event:?}") };
            all.push((slot, made));
        }
    }
    all
}
fn code(made: &Made) -> Option<ErrorCode> {
    made.as_ref().err().map(Refusal::code)
}

/// As many as there are places, all at once, and none on the thread that starts them.
#[test]
fn every_place_has_a_thread_of_its_own() {
    let home = tempfile::tempdir().unwrap();
    let (workers, wakes) = workers(home.path());
    let slots: Vec<_> = Pool::ALL.iter().flat_map(|pool| (0..limits::workers(*pool).0).map(|at| slot(*pool, at, 1))).collect();
    let (all, core) = (Arc::new(std::sync::Barrier::new(slots.len())), thread::current().id());
    for slot in &slots {
        let all = all.clone();
        workers.start(
            *slot,
            job(move |_| {
                all.wait(); // (it would never end if one had to wait for another's place)
                says(thread::current().id() != core)
            }),
        );
    }
    let mut ended = ends(&workers, &wakes, slots.len());
    ended.sort_by_key(|(slot, _)| *slot);
    assert_eq!(ended.iter().map(|(slot, _)| *slot).collect::<Vec<_>>(), slots);
    assert!(ended.into_iter().all(|(_, made)| *made.unwrap().downcast::<bool>().unwrap()));
}

/// In whatever way: done, refused, panicked, ended early, or never begun.
#[test]
fn every_job_ends_once_and_says_how() {
    let home = tempfile::tempdir().unwrap();
    let (workers, wakes) = workers(home.path());
    let places = limits::workers(Pool::Programs).0;
    for round in 0..200_u64 {
        let of = |at: usize| (round + at as u64) % 5;
        for at in 0..places {
            let slot = slot(Pool::Programs, at, round);
            let until_cancelled = |outside: &mut dyn Outside| {
                while !outside.cancelled() {
                    thread::yield_now();
                }
                says("cancelled")
            };
            match of(at) {
                0 => workers.start(slot, job(|_| says("done"))),
                1 => workers.start(slot, job(|_| Err(Refusal::new(ErrorCode::NotFound, "It isn't there.")))),
                2 => workers.start(slot, job(|_| panic!("a mistake"))),
                3 => {
                    workers.start(slot, job(until_cancelled));
                    workers.cancel(Slot { generation: round + 1, ..slot }); // (another one)
                    workers.cancel(slot);
                }
                // (no system has room for this one's stack)
                _ => workers.start_on(thread::Builder::new().stack_size(1 << 60), slot, job(|_| unreachable!("it has no thread"))),
            }
        }
        let mut ended = ends(&workers, &wakes, places);
        ended.sort_by_key(|(slot, _)| *slot);
        for (at, (slot, made)) in ended.into_iter().enumerate() {
            assert_eq!((slot.at, slot.generation), (at, round));
            let wanted = [None, Some(ErrorCode::NotFound), Some(ErrorCode::Interrupted), None, Some(ErrorCode::Busy)][of(at) as usize];
            assert_eq!(code(&made), wanted);
            if let Ok(made) = made {
                assert_eq!(*made.downcast::<&str>().unwrap(), if of(at) == 0 { "done" } else { "cancelled" });
            }
        }
        workers.cancel(slot(Pool::Programs, 0, round)); // (it has ended: nothing comes of that)
    }
    assert!(workers.take().is_none() && workers.0.state().running.is_empty());
}

// ---- files

fn on_disk(text: Option<&[u8]>) -> OnDisk {
    text.map_or(OnDisk::Nothing(DiskHasNothing {}), |text| OnDisk::File(DiskHas { hash: Sha256(Hash::digest(text).into()) }))
}
fn a_save(to: &Path, instead_of: Option<&[u8]>) -> Save {
    Save { to: Place::new(to.to_str().unwrap()).unwrap(), text: (*b"ours").into(), instead_of: on_disk(instead_of), within: None }
}
fn does<T: Send + 'static>(workers: &Workers, wakes: &Wakes, work: impl FnOnce(&mut dyn Outside) -> T + Send + 'static) -> T {
    workers.start(slot(Pool::Files, 0, 0), job(move |outside| says(work(outside))));
    let (_, made) = ends(workers, wakes, 1).remove(0);
    *made.unwrap().downcast().unwrap()
}

#[test]
fn a_file_is_read_up_to_a_limit_and_a_sign_in_never() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let (workers, wakes) = workers(&home);
    let at = |name: &str| home.join(name);
    fs::create_dir(at(".codex")).unwrap();
    for (name, text) in [("a.md", "four"), (".codex/auth.json", "secret"), (".env", "in a project")] {
        fs::write(at(name), text).unwrap();
    }
    symlink(at("a.md"), at("link.md")).unwrap();
    symlink(at(".codex/auth.json"), at("notes.md")).unwrap();
    symlink(at("round"), at("round")).unwrap();
    fs::hard_link(at(".codex/auth.json"), at("other.md")).unwrap();
    let read = |name: &str, most| {
        let from = Place::new(at(name).to_str().unwrap()).unwrap();
        does(&workers, &wakes, move |outside| outside.files().read(&from, most, Over::Refuse).map(|read| read.bytes)).map_err(|why| (why.code(), why.message().to_owned()))
    };
    assert_eq!(read("a.md", 4).unwrap(), b"four");
    assert_eq!(read("link.md", 4).unwrap(), b"four");
    for (name, most, code, why) in [
        ("a.md", 3, ErrorCode::TooLarge, "it is too large"),
        ("b.md", 9, ErrorCode::NotFound, "there is no such file"),
        ("", 9, ErrorCode::NotReadable, "it is not a file"),
        ("round", 9, ErrorCode::NotReadable, "it is a symbolic link"),
        (".codex/auth.json", 9, ErrorCode::CredentialsFile, "it is a credentials file, which Deckhand never opens"),
        ("notes.md", 9, ErrorCode::CredentialsFile, "it is a credentials file, which Deckhand never opens"),
        ("other.md", 9, ErrorCode::CredentialsFile, "it is a credentials file, which Deckhand never opens"),
    ] {
        let named = at(name).file_name().unwrap().to_str().unwrap().to_owned();
        assert_eq!(read(name, most).unwrap_err(), (code, format!("{named} can't be read: {why}.")));
    }
}

/// It replaces what it names, and says what became of it.
#[test]
fn a_save_replaces_only_what_it_was_made_from() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let (workers, wakes) = workers(&home);
    let file = home.join("a.md");
    let too_large = vec![0; limits::client::DOC_BYTES_MAX as usize + 1];
    fs::create_dir(home.join(".codex")).unwrap();
    // what is there, what it was made from, and whether it is written
    for (there, from, wanted) in [
        (None, None, "saved"),
        (Some(&b"theirs"[..]), Some(&b"theirs"[..]), "saved"),
        (Some(b"theirs"), None, "changed"),
        (None, Some(b"theirs"), "changed"),
        (Some(b"newer"), Some(b"theirs"), "changed"),
        (Some(&too_large), Some(&too_large), "too large"),
    ] {
        let _ = fs::remove_file(&file);
        there.inspect(|text| fs::write(&file, text).unwrap());
        let save = a_save(&file, from);
        let said = match does(&workers, &wakes, move |outside| outside.files().save(&save)) {
            Saved::Saved(_) => "saved",
            Saved::Untouched(Why::Changed) => "changed",
            Saved::Untouched(Why::TooLarge) => "too large",
            other => panic!("{other:?}"),
        };
        assert_eq!(said, wanted);
        assert_eq!(fs::read(&file).ok().as_deref(), if wanted == "saved" { Some(&b"ours"[..]) } else { there });
        assert_eq!(fs::read_dir(&home).unwrap().count(), 1 + usize::from(file.exists()), "nothing is left beside it");
    }
    let sign_in = a_save(&home.join(".codex/auth.json"), None);
    assert!(matches!(does(&workers, &wakes, move |outside| outside.files().save(&sign_in)), Saved::Untouched(Why::Failed(_))) && !home.join(".codex/auth.json").exists());
}

/// Two jobs: what the first one put into the Trash, the second brings back.
#[test]
fn what_goes_into_the_trash_comes_back() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let (workers, wakes) = workers(&home);
    fs::create_dir(home.join("a")).unwrap();
    fs::write(home.join("a/b.md"), "text").unwrap();
    let at = Place::new(home.join("a").to_str().unwrap()).unwrap();
    let was = at.clone();
    let trashed = does(&workers, &wakes, move |outside| {
        let is = outside.files().at(&at, Last::Itself).unwrap().is.unwrap();
        outside.files().trash(&Item { at, is }).unwrap()
    });
    let there = trashed.now.as_ref().unwrap().item.at.clone();
    assert_eq!((there.path(), home.join("a").exists()), (&*home.join(".Trash/files/a"), false));
    let back = does(&workers, &wakes, move |outside| outside.files().bring_back(&trashed).unwrap());
    assert_eq!((back.at, fs::read(home.join("a/b.md")).unwrap()), (was, b"text".to_vec()));
    let left = |folder: &str| fs::read_dir(home.join(folder)).unwrap().count();
    assert_eq!((left(".Trash/files"), left(".Trash/info")), (0, 0));
}

/// Tries every other act that changes something.
/// Pi's extension has the same file, and takes the same lock.
#[test]
fn a_list_of_accounts_is_changed_as_it_is_by_then_and_never_while_pi_is_at_it() {
    let home = tempfile::tempdir().unwrap();
    let (workers, wakes) = workers(home.path());
    let list = home.path().join("data/antigravity/accounts.json");
    let adds = |name: &'static str| {
        let file = Place::new(list.to_str().unwrap()).unwrap();
        does(&workers, &wakes, move |outside| {
            let mut change = |all: &mut Map<String, Value>| all.insert(name.into(), true.into()).is_none();
            outside.accounts(&file, &mut change).map_err(|why| why.code())
        })
    };
    assert_eq!(adds("one"), Ok(()));
    let lock = list.with_file_name("accounts.json.lock");
    fs::write(&lock, format!(r#"{{"pid":{}}}"#, std::os::unix::process::parent_id())).unwrap();
    assert_eq!(adds("two"), Err(ErrorCode::Busy));
    fs::remove_file(&lock).unwrap();
    fs::write(&list, r#"{"pis":1,"one":true}"#).unwrap();
    assert_eq!(adds("two"), Ok(()));
    let now: Value = serde_json::from_slice(&fs::read(&list).unwrap()).unwrap();
    assert_eq!((&now["pis"], &now["one"], &now["two"]), (&Value::from(1), &Value::from(true), &Value::from(true)));
}

fn changes_nothing(files: &mut dyn Files, there: &Place) -> Vec<Option<Hitch>> {
    let to = there.folder().unwrap().inside("to").unwrap();
    let item = Item { at: there.clone(), is: files.at(there, Last::Itself).unwrap().is.unwrap() };
    let trashed = Trashed { was: to.clone(), now: Some(InTrash { item: item.clone(), note: None }) };
    vec![
        files.make(&to, &New::Folder(NewFolder { mode: 0o755, files: vec![] })).err().map(|not| not.why),
        files.move_to(&item, &to).err().map(|not| not.why),
        files.copy(&Listed::only(item.clone()), &to).err().map(|not| not.why),
        files.trash(&item).err().map(|not| not.why),
        files.bring_back(&trashed).err().map(|not| not.why),
        files.remove(&Listed::only(item.clone())).err().map(|not| not.why),
    ]
}

/// Codex's own folder is known by its name, and an account's is only said.
#[test]
fn an_accounts_folder_is_guarded_from_the_next_job_on_also_once_it_is_removed() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let (workers, wakes) = workers(&home);
    let chat = "sessions/2026/chat.jsonl";
    for folder in ["work", "old", "empty"] {
        fs::create_dir_all(home.join(folder).join("sessions/2026")).unwrap();
        for name in ["auth.json", chat, "AGENTS.md"] {
            fs::write(home.join(folder).join(name), "text").unwrap();
        }
    }
    // (nothing of Codex's is in it any more)
    fs::remove_dir_all(home.join("empty/sessions")).unwrap();
    fs::rename(home.join("empty/auth.json"), home.join("empty/mine.json")).unwrap();
    let reads = |way: &str| {
        let at = Place::new(home.join(way).to_str().unwrap()).unwrap();
        does(&workers, &wakes, move |outside| outside.files().read(&at, 9, Over::Refuse).map(drop).map_err(|why| why.code()))
    };
    let secret = Err(ErrorCode::CredentialsFile);
    let guarded = |folder: &str, removed| Guarded { harness: "codex".parse().unwrap(), folder: Place::new(home.join(folder).to_str().unwrap()).unwrap(), removed };
    assert_eq!(reads("work/auth.json"), Ok(()), "nobody has said that it is one");
    workers.guards(vec![guarded("work", false), guarded("old", true), guarded("empty", true)]);
    for folder in ["work", "old"] {
        assert_eq!([reads(&format!("{folder}/auth.json")), reads(&format!("{folder}/{chat}")), reads(&format!("{folder}/AGENTS.md"))], [secret, secret, Ok(())], "{folder}");
    }
    assert_eq!(reads("empty/mine.json"), Ok(()));
    // (all at once, in place of those before; and a harness that nobody knows is no mistake)
    workers.guards(vec![guarded("old", true), Guarded { harness: "another".parse().unwrap(), ..guarded("work", false) }]);
    assert_eq!([reads("work/auth.json"), reads("old/auth.json")], [Ok(()), secret]);
}

/// The core says which folders are guarded on its own thread, so it never waits for a job that looks at them, on a slow disk.
#[test]
fn nobody_waits_for_a_job_that_looks_where_the_sign_ins_are() {
    let home = tempfile::tempdir().unwrap();
    let (workers, wakes) = workers(home.path());
    let accounts = (0..3_000).map(|n| Account { agent: Agent::Codex, dir: home.path().join(n.to_string()), removed: false }).collect();
    Arc::make_mut(&mut workers.0.places()).accounts = accounts;
    // (the job has them as well while it looks: so whoever gets them then didn't have to wait)
    let is_looking = || Arc::strong_count(&workers.0.places()) > 1;
    let mut was_looking = false;
    for round in 0..50 {
        let is_through = Arc::new(AtomicBool::new(false));
        let (says_so, files) = (is_through.clone(), slot(Pool::Files, 0, round));
        workers.start(
            files,
            job(move |outside| {
                outside.files();
                says_so.store(true, Relaxed);
                says(())
            }),
        );
        while !was_looking && !is_through.load(Relaxed) {
            was_looking = is_looking();
            thread::yield_now();
        }
        ends(&workers, &wakes, 1);
        if was_looking {
            return;
        }
    }
    panic!("they were kept from everybody else for as long as a job looked");
}

/// Another core has the files then.
#[test]
fn nothing_is_written_once_the_core_has_ended() {
    let home = tempfile::tempdir().unwrap();
    let home = home.path().canonicalize().unwrap();
    let (workers, wakes) = workers(&home);
    let ((tell, told), (go_on, may_go_on)) = (mpsc::channel(), mpsc::channel());
    // one that is in the middle of it
    let shared = workers.0.clone();
    let writes = tell.clone();
    workers.start(
        slot(Pool::Files, 0, 1),
        job(move |_| {
            let _busy = Busy::begin(&shared).unwrap();
            writes.send(()).unwrap();
            may_go_on.recv().unwrap();
            says(())
        }),
    );
    // and one that comes to it later
    let there = Place::new(home.join("there").to_str().unwrap()).unwrap();
    fs::write(there.path(), "theirs").unwrap();
    let save = a_save(&home.join("a.md"), None);
    workers.start(
        slot(Pool::Files, 1, 2),
        job(move |outside| {
            tell.send(()).unwrap();
            while !outside.cancelled() {
                thread::yield_now();
            }
            says((changes_nothing(outside.files(), &there), outside.files().save(&save)))
        }),
    );
    (0..2).for_each(|_| told.recv().unwrap());
    let begun = Instant::now();
    assert!(!workers.end(Duration::from_millis(50)), "one of them still writes");
    assert!(begun.elapsed() >= Duration::from_millis(50));
    let (slot_of_it, made) = ends(&workers, &wakes, 1).remove(0);
    let (others, Saved::Untouched(Why::Failed(why))) = *made.unwrap().downcast::<(Vec<Option<Hitch>>, Saved)>().unwrap() else { panic!("it was written") };
    assert_eq!(others, [Some(Hitch::Stopped); 6]);
    assert_eq!(fs::read(home.join("there")).unwrap(), b"theirs");
    assert_eq!((slot_of_it.at, &*why.to_string(), home.join("a.md").exists()), (1, "This core of Deckhand is ending.", false));
    workers.start(slot(Pool::Files, 1, 3), job(|_| unreachable!("nothing is begun either")));
    assert_eq!(code(&ends(&workers, &wakes, 1)[0].1), Some(ErrorCode::Cancelled));
    go_on.send(()).unwrap();
    assert!(workers.end(LONG), "and now all are through");
    assert!(ends(&workers, &wakes, 1)[0].1.is_ok(), "what was done is told");
}

/// Whoever quits Deckhand while an agent is asked for its version, or a skill's check runs, leaves nobody behind, and nobody begins after
/// that. What was to change something says how it ended.
#[test]
fn no_program_of_a_workers_outlives_the_core() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("runs");
    let script = format!("trap '' TERM; echo $$ > '{0}.new'; mv '{0}.new' '{0}'; i=0; while [ $i -lt 2000 ]; do i=$((i+1)); sleep 0.01; done", file.display());
    let argv = ["/bin/sh", "-c", &script].map(String::from).to_vec();
    let env = vec!["PATH=/usr/bin:/bin:/run/current-system/sw/bin".into()];
    let launch = Arc::new(Launch { argv, env, cwd: "/".into(), label: String::new(), role: Role::Stdio, confinement: Confinement });
    // (only the core's `launch` makes a `Look` or a `Run`, so this begins at what a worker does with one)
    let looks = |worker: &Worker, launch: &Launch| worker.look_by(launch).map(|_| End::Code(0)).map_err(|why| why.code());
    let changes = |worker: &Worker, launch: &Launch| {
        let env = launch.env.iter().filter_map(|it| it.split_once('=')).map(|(name, is)| (name.into(), is.into())).collect();
        let run = deckhand_files::program::Run { program: launch.argv[0].clone(), args: launch.argv[1..].into(), folder: "/".into(), env, within: LONG };
        system::run(&run, &worker.going).map(|ran| ran.end).map_err(|why| if matches!(why, RunError::Stopped) { ErrorCode::Cancelled } else { ErrorCode::Internal })
    };
    type Runs = fn(&Worker, &Launch) -> Result<End, ErrorCode>;
    let none = Launch { argv: vec!["/nowhere/none".into()], ..(*launch).clone() };
    for (runs, wanted) in [(looks as Runs, Err(ErrorCode::Cancelled)), (changes, Ok(End::Stopped))] {
        // (one that was begun would say that it isn't there)
        let ((workers, wakes), none) = (workers(home.path()), none.clone());
        let shared = workers.0.clone();
        let begun = does(&workers, &wakes, move |_| runs(&Worker::new(Pool::Programs, shared, Arc::new(AtomicBool::new(true))), &none));
        assert_eq!(begun, Err(ErrorCode::Cancelled));
        outlives_nobody(home.path(), &file, &launch, runs, wanted);
    }
}
fn outlives_nobody(home: &Path, file: &Path, launch: &Arc<Launch>, runs: fn(&Worker, &Launch) -> Result<End, ErrorCode>, wanted: Result<End, ErrorCode>) {
    /// For a test that fails. (The program ends by itself, too.)
    struct Left(Pid, u64);
    impl Drop for Left {
        fn drop(&mut self) {
            if life(self.0, self.1) == Life::Runs {
                let _ = signal_group(self.0, libc::SIGKILL);
            }
        }
    }
    let (workers, wakes) = workers(home);
    let (shared, slot, it) = (workers.0.clone(), slot(Pool::Programs, 0, 0), launch.clone());
    workers.start(
        slot,
        job(move |_| {
            let cancelled = shared.state().running[&slot].clone();
            says(runs(&Worker::new(slot.pool, shared, cancelled), &it))
        }),
    );
    let begun = Instant::now();
    while !file.exists() {
        assert!(begun.elapsed() < LONG);
        thread::yield_now();
    }
    let pid = Pid::from_raw(fs::read_to_string(file).unwrap().trim().parse().unwrap()).unwrap();
    let left = Left(pid, born(pid).unwrap());
    assert!(workers.end(LONG));
    assert!(life(left.0, left.1) == Life::Ended, "the core is gone, and it still runs");
    let (_, made) = ends(&workers, &wakes, 1).remove(0);
    assert_eq!(*made.unwrap().downcast::<Result<End, ErrorCode>>().unwrap(), wanted);
    // one that comes to it later
    fs::remove_file(file).unwrap();
    assert_eq!(runs(&Worker::new(Pool::Programs, workers.0.clone(), Arc::default()), launch), Err(ErrorCode::Cancelled));
    assert!(!file.exists());
}

/// Where the clock is put forward in the night, that day begins an hour later in UTC than the next one, and some days have no midnight.
#[test]
fn a_day_begins_at_midnight_where_the_user_is() {
    let at = |text: &str| Wall::at(text.parse::<Timestamp>().unwrap().as_millisecond());
    let began = |zone: &str, moment: &str| midnight(TimeZone::get(zone).unwrap(), at(moment));
    for (zone, moment, expected) in [
        ("UTC", "2026-03-29T12:00:00Z", "2026-03-29T00:00:00Z"),
        ("Europe/Berlin", "2026-03-29T12:00:00Z", "2026-03-28T23:00:00Z"),
        ("Europe/Berlin", "2026-03-30T12:00:00Z", "2026-03-29T22:00:00Z"),
        ("Europe/Berlin", "2026-03-28T23:00:00Z", "2026-03-28T23:00:00Z"),
        ("America/New_York", "2026-01-01T04:59:59Z", "2025-12-31T05:00:00Z"),
        ("Africa/Cairo", "2026-04-24T12:00:00Z", "2026-04-23T22:00:00Z"),
    ] {
        assert_eq!(began(zone, moment), at(expected), "{zone} {moment}");
    }
    assert_eq!(midnight(TimeZone::UTC, Wall::at(i64::MAX)).ms() % (24 * 60 * 60 * 1000), 0);
}
