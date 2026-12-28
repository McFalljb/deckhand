//! The holder rotates a service log; a window reads the same files through a core with a made-up store.

use std::{
    fs,
    io::{Read, Seek, SeekFrom, Write},
    os::unix::{fs::DirBuilderExt, net::UnixStream},
    path::Path,
    process::{Child, Command, Stdio},
    sync::mpsc,
    time::{Duration, Instant},
};

use deckhand_core::{
    engine::{
        Core, Setup,
        io::{Event, LinkId, Peer, Pool},
        outbox::{Next, Sending},
    },
    model::place::Place,
};
use deckhand_engine::engine::testing::{self, There, disk};
use deckhand_holder_wire::{
    ChildKey,
    frame::{Frame, measure},
    launch::{Confinement, Launch, Role, Service},
    limits::{HEADER_BYTES, WIRE},
    message::{ToCore, ToHolder},
    record::Process,
};
use deckhand_os::{places, process};
use deckhand_protocol::{
    command::{
        CommandArgs,
        automation::{ServiceLogs, ServiceSave},
    },
    hello::{Client, ClientRun, Hello, WindowHello, write_hello},
    id::{ClientId, RequestId},
    message::{ClientMessage, CoreMessage, FromCore, Request, ViewSubscribe, read_core, write},
    text::{Secret, Text},
    version::PROTOCOL,
    view::{OneView, Selector, ViewName},
};
use notify::{RecursiveMode, Watcher};
use rustix::process::Pid;

const LIMIT: u64 = 10 << 20;
const LINK: LinkId = LinkId(1);
const PYTHON: &str = "/usr/bin/python3";

struct Reap(Child);
impl Drop for Reap {
    fn drop(&mut self) {
        // Only this guard reaps the holder. TERM lets it end and reap its own children first.
        if matches!(self.0.try_wait(), Ok(None)) {
            let _ = process::signal(Pid::from_raw(self.0.id() as i32).unwrap(), libc::SIGTERM);
            let _ = self.0.wait();
        }
    }
}

fn write_service(home: &Path, data: &Path, log: &Path) -> i32 {
    let run = home.join("run");
    let sockets = places::prepare_run(&run).unwrap();
    let (tx, rx) = mpsc::channel();
    let mut watcher = notify::recommended_watcher(move |event| _ = tx.send(event)).unwrap();
    for dir in [&sockets, log.parent().unwrap()] {
        watcher.watch(dir, RecursiveMode::NonRecursive).unwrap();
    }
    let deadline = Instant::now() + Duration::from_secs(5);
    let changed = || {
        let left = deadline.checked_duration_since(Instant::now()).expect("holder timed out");
        rx.recv_timeout(left).unwrap().unwrap();
    };
    let holder = Path::new(env!("CARGO_BIN_EXE_deckhand-core-serve")).with_file_name("deckhand-core");
    assert!(holder.is_file(), "build deckhand-holder before this test");
    // The alarm survives exec, including if the test process itself dies. Neither child runs a shell.
    let mut command = Command::new(PYTHON);
    command.env_clear().env("HOME", home).env("TMPDIR", home).current_dir(home).stdin(Stdio::null()).stdout(Stdio::null());
    command.args(["-I", "-S", "-B", "-c", "import os, signal, sys; signal.alarm(10); os.execv(sys.argv[1], sys.argv[1:])"]);
    command.arg(holder).args(["hold", "--run"]).arg(&run).arg("--data").arg(data).arg("--again");
    let _holder = Reap(command.spawn().unwrap());
    // The socket's name appears before listen succeeds.
    while !fs::read_to_string(sockets.join("holder.log")).is_ok_and(|lines| lines.contains("listens on ")) {
        changed();
    }
    let mut stream = UnixStream::connect(&places::holder_sockets(&run).unwrap()[0]).unwrap();
    stream.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
    let mut frame = Vec::new();
    ToHolder::Hello { wire: WIRE, secret: None }.put(&mut frame).unwrap();
    stream.write_all(&frame).unwrap();
    let pid = loop {
        frame.resize(HEADER_BYTES, 0);
        stream.read_exact(&mut frame).unwrap();
        frame.resize(measure(&frame).unwrap(), 0);
        stream.read_exact(&mut frame[HEADER_BYTES..]).unwrap();
        match ToCore::read(&Frame::parse(&frame, false).unwrap()).unwrap() {
            ToCore::Listed => {
                let output = "import os, signal; signal.alarm(3); os.write(1, b'private-output\\n'); os.write(2, b'stderr\\nunfinished')";
                let service = Service { log: log.display().to_string(), run_lock: data.join("services/printer/run.lock").display().to_string(), spec: "abc123".into() };
                let launch = Launch {
                    argv: [PYTHON, "-I", "-S", "-B", "-c", output].map(String::from).into(),
                    env: vec![format!("HOME={}", home.display()), format!("TMPDIR={}", home.display())],
                    cwd: home.display().to_string(),
                    label: "printer".into(),
                    role: Role::Service(service),
                    confinement: Confinement,
                };
                frame.clear();
                ToHolder::Spawn { key: ChildKey::new(1).unwrap(), launch }.put(&mut frame).unwrap();
                stream.write_all(&frame).unwrap();
            }
            ToCore::Child { record, .. } => match record.process {
                Process::Starting | Process::Running => {}
                Process::Ended { code: Some(0), signal: None, .. } => break record.program.unwrap().pid,
                other => panic!("stand-in failed: {other:?}"),
            },
            ToCore::Refused { text, .. } => panic!("holder refused: {text}"),
            _ => {}
        }
    };
    // Exit can precede the writer draining the pipe. Don't read its tail while it is still appending.
    while !fs::read(log).is_ok_and(|bytes| bytes.ends_with(b"unfinished")) {
        changed();
    }
    pid
}

struct Window {
    core: Core,
    io: There,
    next: RequestId,
}

impl Window {
    fn open(setup: Setup, io: There) -> Self {
        let mut core = Core::start(Box::new(io.clone()), setup, &deckhand_core::ALL).unwrap();
        let peer = Peer::Program { line: vec![testing::program(100)], ours: testing::signed("1.0.0") };
        core.turn(Event::Opened { link: LINK, peer }).unwrap();
        let hello = Hello {
            protocol: PROTOCOL,
            client: Client::Window(WindowHello { token: Secret::new(testing::WINDOW) }),
            version: None,
            run: Some(ClientRun { id: ClientId(1), received: Default::default() }),
        };
        core.turn(Event::Said { link: LINK, bytes: write_hello(&hello) }).unwrap();
        let Next::Send(Sending::Message(raw)) = io.0.borrow_mut().links.get_mut(&LINK).unwrap().take() else { panic!("missing Welcome") };
        let FromCore::Message(CoreMessage::Welcome(welcome)) = read_core(&raw).unwrap() else { panic!("window refused") };
        let views = vec![Selector::View(OneView { view: ViewName::Services })];
        core.turn(Event::Said { link: LINK, bytes: write(&ClientMessage::ViewSubscribe(ViewSubscribe { views })) }).unwrap();
        Self { core, io, next: RequestId { epoch: welcome.store_epoch, client: 1, seq: 1.into() } }
    }

    fn ask<C: CommandArgs + Into<deckhand_protocol::command::Command>>(&mut self, command: C, files: impl disk::Stepped + 'static) -> C::Reply {
        let id = self.next;
        self.next.seq = (id.seq.get() + 1).into();
        let bytes = write(&ClientMessage::Command(Request { id, command: command.into() }));
        let before = self.io.0.borrow().jobs.keys().copied().collect::<Vec<_>>();
        self.core.turn(Event::Said { link: LINK, bytes }).unwrap();
        let mut worker = testing::a_worker(files);
        // Run only file work requested by this command, never startup work or host programs.
        for _ in 0..3 {
            let slot = self.io.0.borrow().jobs.keys().find(|s| s.pool == Pool::Files && !before.contains(s)).copied();
            let Some(slot) = slot else { break };
            let job = self.io.0.borrow_mut().jobs.remove(&slot).unwrap();
            self.core.turn(Event::Done { slot, made: job.run(&mut worker) }).unwrap();
        }
        self.core.check();
        let mut world = self.io.0.borrow_mut();
        while let Next::Send(Sending::Message(raw)) = world.links.get_mut(&LINK).unwrap().take() {
            if let FromCore::Message(CoreMessage::Finished(done)) = read_core(&raw).unwrap()
                && done.id == id
            {
                return done.answer.read::<C>().unwrap();
            }
        }
        panic!("no completion for {}", C::NAME)
    }
}

#[test]
fn window_resumes_the_holder_log_across_rotation() {
    let temp = if cfg!(target_os = "macos") { tempfile::tempdir_in("/private/tmp") } else { tempfile::tempdir() }.unwrap();
    let root = temp.path().canonicalize().unwrap();
    let home = Place::new(root.to_str().unwrap()).unwrap();
    let data = home.inside("data").unwrap();
    let setup = Setup { home: home.clone(), data: data.clone(), temporary: vec![home.clone()], socket: home.inside("run/v2/core.sock").unwrap(), ..testing::setup() };
    let mut window = Window::open(setup.clone(), There::default());
    let disk = disk::Disk::default();
    disk.folder(data.path());
    disk.put(PYTHON, "stand-in");
    disk.mode(PYTHON, 0o755);
    let toml = Text::new(format!("name = 'Printer'\nargv = ['{PYTHON}']\nstart = 'manual'\n")).unwrap();
    let saved = window.ask(ServiceSave { toml, service: None, hash: None }, disk.files());
    let mut read = ServiceLogs { service: saved.service, after: None, max_bytes: Some(128), log: None };
    let logs = data.path().join("services/printer/logs");
    fs::DirBuilder::new().mode(0o700).recursive(true).create(&logs).unwrap();
    let log = logs.join("current.log");
    // Leave one byte for the first byte of the holder's UTF-8 dash, in the middle of a line.
    let mut file = fs::File::create(&log).unwrap();
    let prefix = b"\nready\nhalf";
    file.set_len(LIMIT - 1 - prefix.len() as u64).unwrap();
    file.seek(SeekFrom::End(0)).unwrap();
    file.write_all(prefix).unwrap();
    let files = || disk::real(&root, &disk::Steps::default());
    let first = window.ask(read.clone(), files());
    assert_eq!(first.text, "ready\n");
    assert_eq!(first.next.offset.get(), LIMIT - 5);
    read.after = Some(first.next.clone());
    let pid = write_service(&root, data.path(), &log);
    assert_eq!(file.metadata().unwrap().len(), LIMIT);
    let page = window.ask(read.clone(), files());
    assert_eq!(page.from, first.next);
    assert_eq!(LIMIT - page.from.offset.get() + page.next.offset.get(), page.text.len() as u64);
    assert_eq!(page.path.unwrap().as_str(), logs.join("current.log.1").to_str().unwrap());
    assert_eq!(page.text, format!("half— started pid {pid}, spec abc123…\nprivate-output\nstderr\n"));
    assert!(!page.gap && page.after.is_none());
    assert_ne!(page.next.run, page.from.run);
    read.after = Some(page.next.clone());
    let recovered = There::default();
    {
        let world = window.io.0.borrow();
        assert!(String::from_utf8_lossy(&world.said).contains("private-output"));
        assert!(!world.store.values().any(|row| row.contains("private-output")));
        let mut next = recovered.0.borrow_mut();
        next.store = world.store.clone();
        next.revision = world.revision;
    }
    let next = window.next;
    drop(window);
    let mut window = Window::open(setup, recovered);
    assert_eq!(window.next.epoch, next.epoch);
    window.next = next;
    let held = window.ask(read, files());
    assert_eq!((held.text.as_str(), held.next, held.gap), ("", page.next, false));
    let world = window.io.0.borrow();
    let replayed = String::from_utf8_lossy(&world.said);
    assert!(replayed.contains("\"Printer\""), "the recovered services view should include the saved service");
    assert!(!replayed.contains("private-output"));
}
