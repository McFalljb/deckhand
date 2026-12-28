//! All the children together. Between real cores we use the same holder wire as lifecycle's Played,
//! both to start them and to see what the next core can actually recover.

use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, File},
    os::unix::fs::PermissionsExt,
    path::PathBuf,
};

use deckhand_core::engine::io::Marked;
use deckhand_holder_wire::{
    ChildKey, Instance,
    attach::Attached,
    frame::Frame,
    launch::{Confinement, Kind, Launch, Role, Service},
    message::{Leave, Piece, ToCore, ToHolder},
    record::Process,
};
use deckhand_os::framed::Framed;
use rustix::fs::FlockOperation;
use serde_json::json;

use crate::{
    core::Played,
    record::{AGENT, FLOOD, LATE, QUIET, Record, SERVICE, SIZE},
    rig::Rig,
    stand_in::{attach, next, say},
};

pub struct All {
    instance: Instance,
    pub holder: rustix::process::Pid,
    children: BTreeMap<ChildKey, Record>,
    service_log: PathBuf,
    late: Option<File>,
}

fn key(n: u64) -> ChildKey {
    ChildKey::new(n).unwrap()
}

fn service_dir(rig: &Rig, n: u64) -> PathBuf {
    rig.data.join("services").join(n.to_string())
}

fn spawn(rig: &Rig, link: &mut Framed, n: u64) -> Option<File> {
    let dir = rig.root.path().join(n.to_string());
    fs::create_dir(&dir).unwrap();
    let mut hold = None;
    let role = match n {
        FLOOD | QUIET => Role::Terminal(SIZE),
        AGENT => Role::Stdio,
        _ => {
            let log_dir = service_dir(rig, n);
            fs::create_dir_all(&log_dir).unwrap();
            fs::set_permissions(&log_dir, fs::Permissions::from_mode(0o700)).unwrap();
            if n == LATE {
                // Holding the service log directory lock keeps write-log in prepare(), so the holder reports Starting.
                let lock = File::open(&log_dir).unwrap();
                rustix::fs::flock(&lock, FlockOperation::LockExclusive).unwrap();
                hold = Some(lock);
            }
            Role::Service(Service { log: log_dir.join("current.log").display().to_string(), run_lock: log_dir.join("run.lock").display().to_string(), spec: "test".into() })
        }
    };
    let root = rig.root.path().display().to_string();
    let launch = Launch {
        argv: vec![std::env::current_exe().unwrap().display().to_string(), "writer".into(), root.clone(), n.to_string()],
        env: vec![format!("HOME={}", rig.home.display()), "PATH=/usr/bin:/bin".into()],
        cwd: root,
        role,
        label: String::new(),
        confinement: Confinement,
    };
    say(link, &ToHolder::Spawn { key: key(n), launch });
    hold
}

pub fn hear(link: &mut Framed, mut receive: impl FnMut(ToCore<'_>)) -> bool {
    let Some(frames) = next(link) else { return false };
    for bytes in frames {
        receive(ToCore::read(&Frame::parse(&bytes, false).unwrap()).unwrap());
    }
    true
}

pub fn leave(rig: &Rig, mut link: Framed) {
    say(&mut link, &ToHolder::Goodbye(Leave::Stay));
    let mut bye = false;
    rig.wait_until("the holder heard goodbye", || {
        assert!(hear(&mut link, |said| match said {
            ToCore::Bye { .. } => bye = true,
            ToCore::Refused { .. } => panic!("{said:?}"),
            _ => {}
        }));
        bye
    });
}

pub fn prompt(link: &mut Framed, number: u8) {
    for n in [QUIET, AGENT, FLOOD] {
        let piece = Piece { offset: u64::from(number - 1), bytes: &[b'0' + number] };
        say(link, &ToHolder::Input { key: key(n), piece });
    }
}

impl All {
    pub fn begin(rig: &Rig, during_start: bool) -> Self {
        let (link, list) = attach(&rig.run, None);
        assert!(list.children.is_empty());
        let Marked::Last(mark) = Marked::read(&list.mark) else { panic!("the first core didn't commit") };
        leave(rig, link);
        // As in lifecycle/core.rs, write a start before each Spawn. A real core will release an unknown child.
        let mut core = Played::new(rig);
        let mut rows = vec![("probe", json!("keeps"), Some(json!("")))];
        for n in FLOOD..=if during_start { LATE } else { SERVICE } {
            let start = json!({"owner":{"Tab":format!("tab_{n}")},"how":"Sent","holder":list.instance,"epoch":mark.epoch.to_string(),"token":null});
            rows.push(("starts", json!(n), Some(start)));
            rows.push(("probe", json!(format!("child.{n}")), Some(json!(n.to_string()))));
        }
        core.stores(&rows);
        core.leaves(Leave::Stay);
        let (mut link, _) = attach(&rig.run, None);
        for n in FLOOD..=SERVICE {
            spawn(rig, &mut link, n);
        }
        let children = (FLOOD..=SERVICE).map(|n| (key(n), Record::read(rig, key(n)))).collect();
        fs::write(rig.root.path().join("go"), "").unwrap();
        prompt(&mut link, 1);
        let mut late = None;
        if during_start {
            late = spawn(rig, &mut link, LATE);
        }
        leave(rig, link);
        let all = Self { instance: list.instance, holder: rustix::process::Pid::from_raw(list.holder.pid).unwrap(), children, service_log: service_dir(rig, SERVICE).join("current.log"), late };
        rig.wait_until("the first prompt and all three streams", || {
            [FLOOD, QUIET, AGENT].iter().all(|n| all.children[&key(*n)].file("input") == b"1") && all.positions().iter().all(|pos| *pos > 6000)
        });
        let (link, list) = attach(&rig.run, None);
        all.check(&list, during_start);
        leave(rig, link);
        all
    }

    pub fn check(&self, list: &Attached, starting: bool) {
        assert_eq!(list.instance, self.instance);
        assert_eq!(list.holder.pid, self.holder.as_raw_nonzero().get());
        let expected: BTreeSet<_> = self.children.keys().copied().chain(starting.then_some(key(LATE))).collect();
        assert_eq!(list.children.len(), expected.len());
        assert_eq!(list.children.iter().map(|(key, ..)| *key).collect::<BTreeSet<_>>(), expected);
        for (k, kind, record) in &list.children {
            if starting && *k == key(LATE) {
                assert_eq!(record.process, Process::Starting);
                continue;
            }
            let child = &self.children[k];
            child.check();
            let want = match k.get() {
                FLOOD | QUIET => Kind::Terminal,
                AGENT => Kind::Stdio,
                _ => Kind::Service,
            };
            assert_eq!((*kind, record.size), (want, (want == Kind::Terminal).then_some(SIZE)));
            assert_eq!(record.process, Process::Running, "{k:?}");
            let p = record.program.unwrap();
            assert_eq!((p.pid, p.born), (child.pid, child.born), "{k:?}");
        }
    }

    pub fn starts(&mut self, rig: &Rig) {
        self.late = None;
        self.children.insert(key(LATE), Record::read(rig, key(LATE)));
    }

    pub fn positions(&self) -> [u64; 3] {
        let service = self.service_log.metadata().map_or(0, |m| m.len());
        [self.children[&key(FLOOD)].position("output"), self.children[&key(AGENT)].position("output"), service]
    }

    pub fn advanced(&self, before: [u64; 3]) -> bool {
        self.positions().into_iter().zip(before).all(|(now, then)| now > then)
    }

    pub fn finish(self, rig: &Rig) {
        rig.wait_until("the writers acknowledge the final marker and both cursor reports", || self.children.keys().all(|k| rig.root.path().join(format!("{}/done", k.get())).exists()));
        rig.wait_until("the service log writers flush the final marker", || {
            self.children.iter().filter(|(k, _)| k.get() >= SERVICE).all(|(k, child)| {
                let want = format!("— started pid {}, spec test…\n", child.pid).len() + child.file("output").len();
                service_dir(rig, k.get()).join("current.log").metadata().is_ok_and(|m| m.len() as usize >= want)
            })
        });
        crate::core::end(rig);
        let (mut link, list) = attach(&rig.run, None);
        self.check(&list, false);
        let mut streams = BTreeMap::<_, Vec<u8>>::new();
        for (k, kind, record) in &list.children {
            let child = &self.children[k];
            assert_eq!(record.input.written, child.file("input").len() as u64, "{k:?}");
            assert_eq!(record.input.accepted, record.input.written);
            if *kind == Kind::Service {
                let log = fs::read(service_dir(rig, k.get()).join("current.log")).unwrap();
                child.verify(rig, self.instance, &log);
            } else {
                streams.insert(*k, vec![]);
                say(&mut link, &ToHolder::Confirm { key: *k, offset: 0 });
            }
        }
        rig.wait_until("final terminal queries and agent response", || {
            assert!(hear(&mut link, |said| match said {
                ToCore::Output { key, piece } => {
                    let out = streams.get_mut(&key).unwrap();
                    assert_eq!(piece.offset, out.len() as u64, "{key:?}");
                    out.extend_from_slice(piece.bytes);
                }
                ToCore::Refused { .. } => panic!("{said:?}"),
                _ => {}
            }));
            streams.iter().all(|(k, out)| if *k == key(AGENT) { out.ends_with(b" finished\r\n") } else { out.ends_with(b"\x1b[6n") })
        });
        for (k, got) in streams {
            self.children[&k].verify(rig, self.instance, &got);
        }
        leave(rig, link);
    }
}
