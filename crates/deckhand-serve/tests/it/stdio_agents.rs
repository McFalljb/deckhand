//! A real holder and store, and two successive cores. The stand-in can't finish before the second core answers it.
#![cfg(target_os = "linux")]
use deckhand_core::{
    ALL,
    acp::{self, ChannelError},
    activity,
    engine::{
        Core, Setup,
        io::{BeganWith, Event, Found, Storage},
    },
    harness::{self, Can, Do, Program, Saw, Sought, Talk, Wish},
    launch::{self, Owner},
    model::place::Place,
    policy::StartedBy,
};
use deckhand_files::credentials::Places;
use deckhand_protocol::{
    activity::{ActivityState, Outcome},
    caller::{AgentRole, Placement},
    id::AgentId,
    limits::FRAME_BYTES_MAX,
    text::{Line, Sha256, Text},
    version::Release,
};
use deckhand_serve::{
    holder::{self, First, Link},
    io::{World, files::users_trash, logs::Logs, store::Store, watch::Eyes, workers::Workers},
    launch::system::{System, WAITS},
    link::Links,
};
use serde_json::json;
use std::{
    fs,
    os::unix::{fs::PermissionsExt, process::ExitStatusExt},
    path::Path,
    process::{Child, Command},
    sync::Arc,
    time::{Duration, Instant},
};

const SERVER: &str = include_str!("../../../deckhand-harness/src/harness/recorded/codex/server.jsonl");
const TIME: Duration = Duration::from_secs(5);
struct Reap(Child);
impl Drop for Reap {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

#[test]
fn codex_survives_core_death_and_bad_peers_end_alone() {
    exercise("stdio_agents::codex_survives_core_death_and_bad_peers_end_alone", SERVER, CODEX, false);
}

mod antigravity;
const CODEX: &str = r##"#!/usr/bin/python3
import json, signal, sys
signal.alarm(8)
lines=open('lines').read().splitlines()
def read(): return json.loads(sys.stdin.readline())
def send(s): print(s,flush=True)
assert read()['method']=='initialize'
if sys.argv[0].endswith('broken'): send('{'); sys.stdin.readline(); sys.exit()
if sys.argv[0].endswith('early'): send(lines[-1]); sys.stdin.readline(); sys.exit()
if sys.argv[0].endswith('large'): send('x'*(16<<20)); sys.stdin.readline(); sys.exit()
send(lines[0]); assert read()['method']=='initialized'; assert read()['method']=='account/read'
send(lines[1]); assert read()['method']=='thread/start'
send(lines[2]); assert read()['method']=='turn/start'
for s in lines[3:5]: send(s)
send(json.dumps(dict(id=4,method='item/commandExecution/requestApproval',params=dict(threadId=json.loads(lines[2])['result']['thread']['id'],turnId='one',itemId='a',command='pwd'))))
assert read()==dict(id=4,result=dict(decision='decline'))
for s in lines[5:]: send(s)
assert not sys.stdin.readline()
"##;
fn exercise(name: &str, stream: &str, script: &str, agy: bool) {
    // Execute this same test in a throwaway working directory as a core. No user environment, shell or real agent.
    if let Some(mode) = std::env::args().find_map(|s| s.strip_prefix("--skip=as-core-").map(str::to_owned)) {
        return run(&std::env::current_dir().unwrap(), &mode, agy);
    }
    let root = tempfile::tempdir().unwrap();
    let root = root.path();
    for dir in ["run", "data/v2", "home/.codex"] {
        fs::create_dir_all(root.join(dir)).unwrap();
    }
    for dir in ["run", "data"] {
        fs::set_permissions(root.join(dir), fs::Permissions::from_mode(0o700)).unwrap();
    }
    fs::write(root.join("lines"), stream.replace("/test-home", root.join("home/.codex").to_str().unwrap())).unwrap();
    // As well as the guard below, an alarm for each program in case the test itself is killed.
    let command = |program: &Path| {
        let mut cmd = Command::new("/usr/bin/python3");
        cmd.env_clear().env("HOME", root.join("home")).current_dir(root).args(["-c", "import os,signal,sys; signal.alarm(15); os.execv(sys.argv[1],sys.argv[1:])"]).arg(program);
        cmd
    };
    let holder = Path::new(env!("CARGO_BIN_EXE_deckhand-core-serve")).with_file_name("deckhand-core");
    use notify::{RecommendedWatcher, RecursiveMode, Watcher};
    let folder = deckhand_os::places::prepare_run(&root.join("run")).unwrap();
    let (tells, heard) = std::sync::mpsc::channel();
    let mut watcher = RecommendedWatcher::new(
        move |event: notify::Result<notify::Event>| {
            if event.is_ok_and(|event| event.paths.iter().any(|p| p.file_name().is_some_and(deckhand_os::places::is_holder_socket))) {
                let _ = tells.send(());
            }
        },
        Default::default(),
    )
    .unwrap();
    watcher.watch(&folder, RecursiveMode::NonRecursive).unwrap();
    let _holder = Reap(command(&holder).arg("hold").arg("--run").arg(root.join("run")).arg("--data").arg(root.join("data")).spawn().expect("build deckhand-holder first"));
    heard.recv_timeout(TIME).unwrap();
    let program = root.join("stand-in");
    fs::write(&program, script).unwrap();
    fs::set_permissions(&program, fs::Permissions::from_mode(0o700)).unwrap();
    for name in ["broken", "early", "large"] {
        fs::copy(&program, root.join(name)).unwrap();
    }
    for mode in ["first", "again"] {
        let mut core = Reap(command(&std::env::current_exe().unwrap()).args(["--exact", name, "--nocapture"]).arg(format!("--skip=as-core-{mode}")).spawn().unwrap());
        let status = core.0.wait().unwrap();
        if mode == "first" {
            assert_eq!(status.signal(), Some(libc::SIGKILL));
        } else {
            assert!(status.success());
        }
    }
}

fn run(root: &Path, mode: &str, agy: bool) {
    let home = root.join("home");
    let run = root.join("run");
    let data = root.join("data");
    let at = |path: &Path| Place::new(path.to_str().unwrap()).unwrap();
    let bus = Links::new().unwrap();
    // Only attach to this test's holder. Never start another one or ask a service manager.
    let looks = holder::looks(System::here(), run.clone(), data.clone(), None, None);
    let link = Link::new(Arc::new(move |_, note| looks(false, note)), &bus, None, WAITS);
    let First::Goes(marked) = link.first(TIME, || false, |most, want| bus.wait(most, want)).unwrap() else { panic!("holder refused: {:?}", link.notes()) };
    let mut store = Store::of(&data);
    let found = Some(Found { marked, ..store.load().unwrap() });
    let workers = Workers::new(Places { home: Some(home.clone()), data: data.clone(), run: Some(run.clone()), ..Default::default() }, users_trash(Some(&home)), bus.waker());
    let eyes = Eyes::new(bus.waker(), |_| {});
    let world = World { store, found, workers: workers.clone(), logs: Logs::new(&data, &run), eyes: eyes.clone(), bus: bus.clone(), holder: link.clone() };
    let setup = Setup {
        home: at(&home),
        data: at(&data),
        home_said: None,
        name: Line::cleaned("test"),
        os: Line::cleaned("linux"),
        arch: Line::cleaned("test"),
        version: None,
        installed: None,
        integrations: None,
        failed_version: None,
        is_tried: false,
        gives_way: false,
        temporary: vec![at(root)],
        socket: at(&run.join("core.sock")),
        boot: deckhand_os::machine::this_start().unwrap(),
        managed: false,
        runs_without_login: false,
        window: Sha256([0; 32]),
        large_view: FRAME_BYTES_MAX as usize,
        holder_needs: TIME,
        began_with: BeganWith([("HOME".into(), home.to_str().unwrap().into()), ("SHELL".into(), "/bin/false".into())].into()),
    };
    let mut core = Core::start(Box::new(world), setup, &ALL).unwrap();
    let agent = AgentId::here(1);
    let mut started = mode == "again";
    let mut sent = started;
    if agy && !started {
        core.try_unit(|cx| {
            launch::users_environment(cx, [("HOME".into(), home.to_str().unwrap().into()), ("PATH".into(), root.to_str().unwrap().into())].into());
            harness::looks_anew(cx);
            Ok(())
        })
        .unwrap()
        .unwrap();
    }
    let until = Instant::now() + TIME;
    loop {
        while let Some(event) = link.next() {
            core.turn(Event::Holder(event)).unwrap();
        }
        if agy {
            while let Some(event) = workers.take() {
                core.turn(event).unwrap();
            }
        }
        let done = core
            .try_unit(|cx| {
                if !started {
                    if agy {
                        if harness::account_for(cx.model, &"antigravity".parse().unwrap(), None, None).is_none() {
                            return Ok(false);
                        }
                    } else {
                        launch::users_environment(cx, [("HOME".into(), home.to_str().unwrap().into()), ("PATH".into(), root.to_str().unwrap().into())].into());
                    }
                    for (n, bin) in [(1, "stand-in"), (2, "broken"), (3, "early"), (4, "large")] {
                        let agent = AgentId::here(n);
                        let wish = Wish {
                            agent,
                            owner: Owner::Agent(agent),
                            session: None,
                            harness: if agy { "antigravity" } else { "codex" }.parse().unwrap(),
                            by: StartedBy::User { role: AgentRole::TabAgent, asked: None },
                            by_hand: true,
                            gives_flags: false,
                            unwatched: false,
                            use_default_for_now: false,
                            warned: vec![],
                            project: None,
                            folder: at(root),
                            placement: Placement::Host,
                            title: None,
                            talk: Talk::New,
                            atlas: None,
                            anew: false,
                            chosen: Default::default(),
                            picked: None,
                            prompt: None,
                            tools: vec![],
                            size: None,
                        };
                        let path = root.join(bin);
                        let program = Sought::There(Program {
                            at: at(&path),
                            is: (&fs::metadata(path).unwrap()).into(),
                            version: Some(if agy { Release { major: 1, minor: 5, patch: 18 } } else { Release { major: 0, minor: 167, patch: 2 } }),
                        });
                        let saw = Saw {
                            prepared: None,
                            resolved_home: (!agy).then(|| at(&home.join(".codex"))),
                            looked: harness::looks(cx, &wish)?,
                            program,
                            conversation: None,
                            works_in: serde_json::from_value(json!({"top":root,"git":false})).unwrap(),
                        };
                        harness::start(cx, &wish, &saw)?;
                    }
                    started = true;
                }
                let what = Do::Prompt(Text::new("Check it").unwrap());
                if !sent && harness::can(cx.model, agent, &what) == Can::Yes {
                    let _ = harness::tell(cx, agent, what)?;
                    sent = true;
                }
                let channel = |n| acp::channel_of_agent(cx.model, AgentId::here(n)).unwrap();
                let main = channel(1);
                if agy {
                    return antigravity::observed(cx, mode);
                }
                if let Some(ask) = main.server_requests.values().find_map(acp::PendingServerRequest::ask) {
                    if mode == "first" {
                        if (2..=4).all(|n| channel(n).error().is_some()) {
                            assert!(matches!(channel(2).error(), Some(ChannelError::MalformedJson { .. })));
                            assert!(matches!(channel(3).error(), Some(ChannelError::ProtocolViolation { .. })));
                            assert!(matches!(channel(4).error(), Some(ChannelError::LineTooLong { .. })));
                            return Ok(true);
                        }
                    } else {
                        acp::decline_permission(cx, ask)?;
                    }
                } else if mode == "again"
                    && let Some((ActivityState::Exited(done), _)) = activity::does(cx.model, agent)
                {
                    assert!(matches!(done.outcome, Outcome::Done(_)), "{:?}", done.outcome);
                    assert_eq!(serde_json::to_string(&main.chat).unwrap().matches("Done.").count(), 1);
                    return Ok(true);
                }
                Ok(false)
            })
            .unwrap()
            .unwrap();
        if done {
            break;
        }
        assert!(Instant::now() < until, "timed out: {:?}", link.notes());
        link.wait(Some(until.saturating_duration_since(Instant::now())), |most, want| bus.wait(most, want)).unwrap();
        link.hear(true);
    }
    if mode == "first" {
        rustix::process::kill_process(rustix::process::getpid(), rustix::process::Signal::KILL).unwrap();
        unreachable!();
    }
    assert!(workers.end(TIME));
    assert!(eyes.end(TIME));
}
