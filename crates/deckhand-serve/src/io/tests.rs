//! A core that lives in the real world, but for its links.

use std::{cell::RefCell, fs, rc::Rc, time::Duration};

use deckhand_core::{
    engine::{Core, Event, HOLDER_NEEDS, Setup, io::BeganWith},
    model::place::Place,
};
use deckhand_files::{credentials::Places, system::Trash};
use deckhand_os::{places, process, wake};
use deckhand_protocol::{
    limits::FRAME_BYTES_MAX,
    text::{Line, Sha256},
};

use super::*;

/// Nobody is there.
struct Nobody;
impl MessageBus for Nobody {
    fn send(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn call(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn view(&mut self, _: LinkId, _: Vec<u8>, _: Option<(Channel, Arc<[u8]>)>) -> Sent {
        Sent::Yes
    }
    fn stream(&mut self, _: LinkId, _: Channel, _: Arc<[u8]>) -> Sent {
        Sent::Yes
    }
    fn frame(&mut self, _: LinkId, _: Vec<u8>) -> Sent {
        Sent::Yes
    }
    fn flows(&self, _: LinkId, _: usize) -> bool {
        true
    }
    fn no_views(&mut self, _: LinkId) {}
    fn end_link(&mut self, _: LinkId, _: Vec<u8>) {}
}

/// Only writes down what it is told.
#[derive(Clone, Default)]
struct Told(Rc<RefCell<Vec<Mark>>>);
impl Holder for Told {
    fn tell_holder(&mut self, _: Vec<u8>) {}
    fn has_room(&self) -> bool {
        true
    }
}
impl HolderLink for Told {
    fn stored(&mut self, mark: Mark) {
        self.0.borrow_mut().push(mark);
    }
}

fn world(data: &std::path::Path, marks: &Told) -> World<Nobody, Told> {
    let (waker, _) = wake::pair().unwrap();
    let eyes = Eyes::new(waker.clone(), |_| {});
    World {
        store: Store::of(data),
        found: None,
        workers: Workers::new(Places { data: data.into(), ..Places::default() }, Trash::Folder(data.join("Trash")), waker),
        logs: Logs::new(data, &data.join("run")),
        eyes,
        bus: Nobody,
        holder: marks.clone(),
    }
}

pub(crate) fn core(data: &std::path::Path) -> Core {
    make_core(data, &Told::default())
}

fn make_core(data: &std::path::Path, marks: &Told) -> Core {
    let text = |text: &str| Line::new(text).unwrap();
    let setup = Setup {
        home: Place::new(data.to_str().unwrap()).unwrap(),
        data: Place::new(data.to_str().unwrap()).unwrap(),
        home_said: None,
        name: text("desk"),
        os: text("linux"),
        arch: text("x86_64"),
        version: None,
        managed: false,
        runs_without_login: true,
        window: Sha256([7; 32]),
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: HOLDER_NEEDS,
        began_with: BeganWith::default(),
        installed: None,
        integrations: None,
        failed_version: None,
        is_tried: false,
        gives_way: false,
        temporary: vec![],
        socket: Place::new(data.join("core.sock").to_str().unwrap()).unwrap(),
        boot: "one".into(),
    };
    Core::start(Box::new(world(data, marks)), setup, &deckhand_core::ALL).unwrap()
}

#[test]
fn a_core_starts_from_what_the_one_before_it_stored() {
    let data = tempfile::tempdir().unwrap();
    fs::create_dir(places::data_v2(data.path())).unwrap();
    let marks = Told::default();
    let start = || {
        let mut core = make_core(data.path(), &marks);
        core.turn(Event::Deadline).unwrap();
        marks.0.take()
    };
    let (first, second) = (start(), start());
    assert!(!first.is_empty() && !second.is_empty());
    assert!(first.last().unwrap().epoch == second[0].epoch, "it is the same store");
    let revisions: Vec<_> = first.iter().chain(&second).map(|mark| mark.revision).collect();
    assert!(revisions.is_sorted_by(|a, b| a < b), "{revisions:?}");
    // (a store that was put back begins a new epoch)
    let path = places::store(data.path());
    fs::copy(&path, path.with_extension("old")).unwrap();
    fs::rename(path.with_extension("old"), &path).unwrap();
    assert!(start()[0].epoch != second[0].epoch);
}

/// What a core has to know before its first job.
#[test]
fn a_file_of_its_own_is_there_or_not_or_cant_be_read() {
    let data = tempfile::tempdir().unwrap();
    let world = world(data.path(), &Told::default());
    let file = data.path().join("accounts.json");
    let reads = || world.own_file(&Place::new(file.to_str().unwrap()).unwrap(), 4).map_err(|why| why.code());
    assert_eq!(reads(), Ok(None));
    fs::write(&file, "four").unwrap();
    assert_eq!(reads(), Ok(Some(b"four".into())));
    fs::write(&file, "fives").unwrap();
    assert_eq!(reads(), Err(ErrorCode::NotReadable));
}

#[test]
fn its_clocks_go_on_and_its_chance_never_says_the_same() {
    let data = tempfile::tempdir().unwrap();
    let mut world = world(data.path(), &Told::default());
    let before = world.now();
    std::thread::sleep(Duration::from_millis(20));
    let after = world.now();
    let passed = after.mono.since(before.mono);
    assert!(passed >= Duration::from_millis(20) && passed < Duration::from_secs(20), "{passed:?}");
    // (the time of day can be set meanwhile, but here it is some day after this was written)
    assert!(after.wall.ms() > 1_790_000_000_000);
    assert!(world.random() != world.random());
}

#[test]
fn a_program_runs_only_as_the_one_that_was_meant() {
    let data = tempfile::tempdir().unwrap();
    let world = world(data.path(), &Told::default());
    let me = rustix::process::getpid();
    let (pid, started) = (me.as_raw_nonzero().get() as u32, process::born(me).unwrap());
    let runs = |pid, started| world.runs(ProcessId { pid, started });
    assert!(runs(pid, started));
    assert!(!runs(pid, started + 1) && !runs(pid, 0) && !runs(0, started) && !runs(u32::MAX, started));
}
