//! End-to-end runtime proofs for managed services (`Desk` + scripted holder + `ServiceWorld`):
//! start, health probes, backoff, crash loop, daemonized detection, external port occupancy,
//! graceful -> force stop, stop/restart/delete precedence, `stop_all` budget, `keep_sessions = false`,
//! ownership verification (low-fd reader & stranger spared), lock-safe delete, authority, plugin seam,
//! unread `service_lives` fail-closed, and core crash/power-cut between every step of a service's life.

use std::time::Duration;

use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Exit,
    command::{
        automation::{ServiceDelete, ServiceHealth, ServiceRestart, ServiceRow, ServiceStart, ServiceStatus, ServiceStop},
        desk::{NoticeKind, SettingSet},
    },
    error::ErrorCode,
    id::{PluginId, ServiceId},
    message::{Call, CallWhat, CoreMessage, Notify},
    plugin::PluginCapability,
    policy::Level,
    settings::Setting,
};

use super::{a_desk, data_dir, disk, list, place, save, send, set_env};
use crate::{
    engine::{
        io::{PortBusy, ProcessId, ServiceSignal},
        testing::{self, Desk, Ends, HOME, Someone, SyntheticProcess, SyntheticServiceLock},
    },
    services::{Services, approve_plugin_service, backoff_ms, is_stopping, lock_path, may_run, member_ours, stop_plugin_services, user_id},
};

const NO_PROBE_SPEC: &str = "name = \"Worker\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
const PROBE_SPEC: &str = "name = \"Web\"\nargv = [\"/bin/cat\"]\nports = [18787]\nhealth = \"tcp:18787\"\nstart = \"manual\"\n";
const DECKHAND_SPEC: &str = "name = \"Daemon\"\nargv = [\"/bin/cat\"]\nstart = \"deckhand\"\n";
const NEVER_RESTART_SPEC: &str = "name = \"OneShot\"\nargv = [\"/bin/cat\"]\nports = [18788]\nhealth = \"tcp:18788\"\nstart = \"manual\"\nrestart = \"never\"\n";

fn pump(desk: &mut Desk) {
    for _ in 0..16 {
        if desk.is_at_work("") {
            desk.works("");
        } else {
            break;
        }
    }
}

/// Pumps workers AND tells the scripted holder to start any pending service spawn, returning the new `ChildKey` if any.
fn pump_and_start_child(desk: &mut Desk) -> Option<ChildKey> {
    pump(desk);
    desk.holder(|h| h.reads_all());
    let starting = desk.there.0.borrow().holder.starting();
    let mut started = None;
    for key in starting {
        desk.holder(|h| vec![h.starts(key)]);
        started = Some(key);
    }
    pump(desk);
    started
}

fn row(desk: &mut Desk, who: &mut Someone, id: &ServiceId) -> ServiceRow {
    let reply = list(desk, who, None).expect("service.list succeeds");
    reply.services.into_iter().find(|r| r.service == *id).unwrap_or_else(|| panic!("service {id} missing from service.list"))
}

fn lock_str(desk: &Desk, slug: &str) -> String {
    lock_path(desk.model().engine.data(), slug).unwrap().told().as_str().to_owned()
}

fn notified(desk: &mut Desk, who: &Someone) -> Vec<Notify> {
    desk.reads(who.link)
        .into_iter()
        .filter_map(|msg| match msg {
            CoreMessage::Call(Call { what: CallWhat::Notify(n), .. }) => Some(n),
            _ => None,
        })
        .collect()
}

fn end_if_running(desk: &mut Desk, key: ChildKey, code: Option<i32>) {
    if desk.there.0.borrow().holder.running().contains(&key) {
        desk.holder(|h| vec![h.ends(key, code)]);
    }
}

fn start_service_up(desk: &mut Desk, window: &mut Someone, id: &ServiceId) -> ChildKey {
    let r = send(desk, window, ServiceStart { service: id.clone() }).expect("service.start succeeds");
    assert_eq!(r.status, ServiceStatus::Starting);
    let key = pump_and_start_child(desk).expect("holder spawned service child");
    assert!(desk.model()[Services].lives.get(id).is_some_and(|l| l.child == Some(key) && l.leader.is_some()));
    key
}

#[test]
fn start_up_without_probe_and_with_tcp_probe_health_recovery_and_restart_never() {
    // Pure backoff doubling and cap (1s, 2s, 4s, ..., 5 min).
    assert_eq!(backoff_ms(0), 1_000);
    assert_eq!(backoff_ms(1), 2_000);
    assert_eq!(backoff_ms(2), 4_000);
    assert_eq!(backoff_ms(9), 300_000);
    assert_eq!(backoff_ms(30), 300_000);

    let (mut desk, mut window) = a_desk();
    desk.attaches();

    // 1. Without health probe: Starting -> alive 3 s -> Running, health: None, since & pid set.
    let worker_id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let key = start_service_up(&mut desk, &mut window, &worker_id);
    let r0 = row(&mut desk, &mut window, &worker_id);
    assert_eq!(r0.status, ServiceStatus::Starting);
    assert_eq!(r0.health, ServiceHealth::None);
    assert!(r0.pid.is_some());
    assert!(r0.since.is_none());

    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    let r1 = row(&mut desk, &mut window, &worker_id);
    assert_eq!(r1.status, ServiceStatus::Running);
    assert_eq!(r1.health, ServiceHealth::None);
    assert!(r1.since.is_some());

    // Crash once -> backoff_n == 1 -> respawns after 1 s -> stays up 10 min -> backoff_n resets to 0!
    desk.holder(|h| vec![h.ends(key, Some(1))]);
    pump(&mut desk);
    assert_eq!(desk.model()[Services].lives.get(&worker_id).unwrap().backoff_n, 1);
    desk.later(Duration::from_secs(1));
    let key = pump_and_start_child(&mut desk).expect("worker respawns after 1s backoff");
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &worker_id).status, ServiceStatus::Running);
    desk.later(Duration::from_secs(600));
    pump(&mut desk);
    assert_eq!(desk.model()[Services].lives.get(&worker_id).unwrap().backoff_n, 0, "backoff must reset after 10 min continuously Running");

    // Stop cleanly before testing probed services.
    send(&mut desk, &mut window, ServiceStop { service: worker_id.clone() }).unwrap();
    end_if_running(&mut desk, key, Some(0));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &worker_id).status, ServiceStatus::Stopped);

    // 2. With TCP health probe: Starting probes every 1 s -> Running + every_interface badge -> 3 fails -> Unhealthy -> Recover!
    let web_id = save(&mut desk, &mut window, PROBE_SPEC, None, None).unwrap().service;
    let key1 = start_service_up(&mut desk, &mut window, &web_id);
    // Probe fails at 1 s -> stays Starting.
    desk.later(Duration::from_secs(1));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &web_id).status, ServiceStatus::Starting);
    assert_eq!(row(&mut desk, &mut window, &web_id).health, ServiceHealth::Failing);

    // Port opens on 0.0.0.0 -> probe succeeds -> Running + health Ok + every_interface = Some(true).
    {
        let mut world = desk.there.0.borrow_mut();
        world.services.tcp_up.insert(18787);
        world.services.port_owners.insert(18787, PortBusy::Held { pid: Some(1234), name: Some("web".into()), every_interface: true });
    }
    desk.later(Duration::from_secs(1));
    pump(&mut desk);
    let rw = row(&mut desk, &mut window, &web_id);
    assert_eq!(rw.status, ServiceStatus::Running);
    assert_eq!(rw.health, ServiceHealth::Ok);
    assert_eq!(rw.every_interface, Some(true));

    // Close TCP port -> 3 probes (30 s each) -> Unhealthy + triggers Recover stop!
    {
        let mut world = desk.there.0.borrow_mut();
        world.services.tcp_up.remove(&18787);
        world.services.port_owners.remove(&18787);
    }
    for _ in 0..2 {
        desk.later(Duration::from_secs(30));
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &web_id).status, ServiceStatus::Running);
    }
    desk.later(Duration::from_secs(30));
    pump(&mut desk);
    // 3 failed probes with restart=on_failure triggers Recover -> stops key1 -> 1s Backoff -> respawns key2!
    end_if_running(&mut desk, key1, Some(0));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &web_id).status, ServiceStatus::Backoff);
    desk.later(Duration::from_secs(1));
    let key2 = pump_and_start_child(&mut desk).expect("recover spawns a fresh child after backoff");
    assert_ne!(key1, key2);
    assert_eq!(row(&mut desk, &mut window, &web_id).status, ServiceStatus::Starting);

    // Starting timeout (60 s without healthy probe) triggers Recover stop (prevent auto-kill via ignores_term to observe Stopping).
    let leader2 = desk.model()[Services].lives.get(&web_id).unwrap().leader.unwrap();
    desk.there.0.borrow_mut().services.ignores_term.insert(leader2);
    desk.later(Duration::from_secs(60));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &web_id).status, ServiceStatus::Stopping);
    send(&mut desk, &mut window, ServiceStop { service: web_id.clone() }).unwrap();
    end_if_running(&mut desk, key2, Some(0));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &web_id).status, ServiceStatus::Stopped);

    // 3. `restart = "never"`: 3 failed probes -> stays Unhealthy without stopping or restarting!
    let oneshot_id = save(&mut desk, &mut window, NEVER_RESTART_SPEC, None, None).unwrap().service;
    let _k_never = start_service_up(&mut desk, &mut window, &oneshot_id);
    desk.there.0.borrow_mut().services.tcp_up.insert(18788);
    desk.later(Duration::from_secs(1));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &oneshot_id).status, ServiceStatus::Running);

    desk.there.0.borrow_mut().services.tcp_up.remove(&18788);
    for _ in 0..3 {
        desk.later(Duration::from_secs(30));
        pump(&mut desk);
    }
    assert_eq!(row(&mut desk, &mut window, &oneshot_id).status, ServiceStatus::Unhealthy, "restart=never must stay Unhealthy, not restart");
}

#[test]
fn crash_backoff_crash_loop_bell_redaction_and_daemonized_detection() {
    let (mut desk, mut window) = a_desk();
    let secret_val = ["sec", "Crash", "Tok42"].concat();
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh"), ("SVC_TOKEN", &secret_val)]);
    desk.attaches();

    // 1. Crash loop: 5 crashes in 10 min -> Failed + NoticeKind::Service bell with secret redacted!
    let crash_spec = format!("name = \"Api {secret_val}\"\nargv = [\"/bin/cat\"]\npass_env = [\"SVC_TOKEN\"]\nstart = \"manual\"\n");
    let crash_id = save(&mut desk, &mut window, &crash_spec, None, None).unwrap().service;
    let mut key = start_service_up(&mut desk, &mut window, &crash_id);
    for attempt in 0..5 {
        desk.holder(|h| vec![h.ends(key, Some(1))]);
        pump(&mut desk);
        if attempt < 4 {
            assert_eq!(row(&mut desk, &mut window, &crash_id).status, ServiceStatus::Backoff, "crash {attempt} must back off");
            desk.later(Duration::from_secs(1 << attempt));
            key = pump_and_start_child(&mut desk).expect("backoff tick must respawn");
        }
    }
    let bells = notified(&mut desk, &window);
    let bell = bells.iter().find(|n| n.kind == NoticeKind::Service).expect("crash loop rings Service bell");
    assert!(!bell.title.as_str().contains(&secret_val), "bell title leaked secret: {}", bell.title.as_str());
    assert!(bell.title.as_str().contains("[REDACTED]"), "bell title must redact env secret: {}", bell.title.as_str());
    let failed_row = row(&mut desk, &mut window, &crash_id);
    assert_eq!(failed_row.status, ServiceStatus::Failed);
    assert_eq!(failed_row.exit, Some(Exit::Code(1)));

    // 2. Daemonized detection: clean exit 0 within 3 s while declared port is held by the service's own group/lock -> Failed + bell!
    let daemon_spec = "name = \"Forker\"\nargv = [\"/bin/cat\"]\nports = [18790]\nstart = \"manual\"\n";
    let daemon_id = save(&mut desk, &mut window, daemon_spec, None, None).unwrap().service;
    let daemon_lock = lock_str(&desk, "forker");
    let dkey = start_service_up(&mut desk, &mut window, &daemon_id);
    let dleader = desk.model()[Services].lives.get(&daemon_id).unwrap().leader.unwrap();
    {
        let mut world = desk.there.0.borrow_mut();
        world.services.witnesses.insert(ProcessId { pid: 9090, started: dleader.started + 1 }, dkey);
        // Owned daemonized child in the service's own process group holding port 18790.
        world.services.locks.insert(
            daemon_lock.clone(),
            SyntheticServiceLock {
                processes: vec![SyntheticProcess {
                    id: ProcessId { pid: 9090, started: dleader.started + 1 },
                    group: dleader.pid,
                    holds_lock_fd: true,
                    ignores_term: false,
                    stranger: false,
                    name: "forker-bg".into(),
                }],
                external_lock_holder: None,
            },
        );
        world.services.port_owners.insert(18790, PortBusy::Held { pid: Some(9090), name: Some("forker-bg".into()), every_interface: false });
    }
    desk.holder(|h| vec![h.ends(dkey, Some(0))]);
    desk.works("ExitPortCheckWork");
    // An unrelated occupant keeps the fence up even after cleanup ends the genuine daemon.
    desk.there.0.borrow_mut().services.locks.get_mut(&daemon_lock).unwrap().external_lock_holder = Some("outsider".into());
    pump(&mut desk);
    assert!(desk.there.0.borrow().services.locks[&daemon_lock].processes.is_empty());
    assert_eq!(row(&mut desk, &mut window, &daemon_id).status, ServiceStatus::Failed);
    desk.cuts(usize::MAX);
    desk.attaches();
    pump(&mut desk);
    let drow = row(&mut desk, &mut window, &daemon_id);
    assert_eq!(drow.status, ServiceStatus::Failed, "quick exit 0 with port held by own group must be marked Failed (daemonized)");
    assert!(drow.note.as_ref().is_some_and(|n| n.as_str().contains("foreground")), "note should explain daemonized: {:?}", drow.note);
    desk.holder_dies();
    desk.attaches();
    pump(&mut desk);
    let replaced = row(&mut desk, &mut window, &daemon_id);
    assert_eq!(replaced.status, ServiceStatus::Failed, "a released daemon is not a newly lost child");
    assert_eq!(replaced.note, drow.note);
    desk.there.0.borrow_mut().services.port_owners.remove(&18790);
    desk.there.0.borrow_mut().services.locks.remove(&daemon_lock);

    // 2b. Unrelated listener on declared port after quick exit 0 -> NOT daemonized (restart=always backs off to restart)!
    let other_spec = "name = \"QuickRestart\"\nargv = [\"/bin/cat\"]\nports = [18794]\nrestart = \"always\"\nstart = \"manual\"\n";
    let other_id = save(&mut desk, &mut window, other_spec, None, None).unwrap().service;
    let okey = start_service_up(&mut desk, &mut window, &other_id);
    desk.there.0.borrow_mut().services.port_owners.insert(18794, PortBusy::Held { pid: Some(9191), name: Some("other-app".into()), every_interface: false });
    desk.holder(|h| vec![h.ends(okey, Some(0))]);
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &other_id).status, ServiceStatus::Backoff, "unrelated listener must not trigger daemonized failure");
    desk.there.0.borrow_mut().services.port_owners.remove(&18794);

    // 3. External port occupied before spawn -> stays Stopped, names external owner, NEVER signals external process!
    let busy_spec = "name = \"BusyPort\"\nargv = [\"/bin/cat\"]\nports = [18791]\nstart = \"manual\"\n";
    let busy_id = save(&mut desk, &mut window, busy_spec, None, None).unwrap().service;
    desk.there.0.borrow_mut().services.port_owners.insert(18791, PortBusy::Held { pid: Some(7777), name: Some("nginx".into()), every_interface: false });
    let signals_before = desk.there.0.borrow().services.signals.len();
    send(&mut desk, &mut window, ServiceStart { service: busy_id.clone() }).unwrap();
    pump(&mut desk);
    let brow = row(&mut desk, &mut window, &busy_id);
    assert_eq!(brow.status, ServiceStatus::Backoff, "external port busy backs off without signalling external owner");
    assert!(brow.note.as_ref().is_some_and(|n| n.as_str().contains("18791") && n.as_str().contains("nginx")), "external port owner must appear on card: {:?}", brow.note);
    assert_eq!(desk.there.0.borrow().services.signals.len(), signals_before, "external port owner must NEVER be signalled");
}

#[test]
fn graceful_stop_force_kill_precedence_and_stop_all_budget() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    let key1 = pump_and_start_child(&mut desk).expect("fresh start=deckhand auto-starts");
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

    // Leader ignores SIGTERM: SIGTERM sent immediately, SIGKILL sent at 10 s!
    let leader1 = desk.model()[Services].lives.get(&id).unwrap().leader.unwrap();
    desk.there.0.borrow_mut().services.ignores_term.insert(leader1);

    // Restart -> Stopping(Restart), then Stop beats Restart -> Stopping(Stop) + stopped_by_user = true!
    send(&mut desk, &mut window, ServiceRestart { service: id.clone() }).unwrap();
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopping);
    send(&mut desk, &mut window, ServiceStop { service: id.clone() }).unwrap();
    pump(&mut desk);
    assert!(row(&mut desk, &mut window, &id).stopped_by_user, "Stop must beat Restart and set stopped_by_user");

    // Still running after 5 s (SIGTERM ignored).
    desk.later(Duration::from_secs(5));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopping);

    // At 10 s grace deadline, SIGKILL kills the ignoring leader and settles to Stopped (not Restart)!
    desk.later(Duration::from_secs(5));
    pump(&mut desk);
    desk.holder(|h| h.reads_all());
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopped);
    assert!(row(&mut desk, &mut window, &id).stopped_by_user);
    let signals = desk.there.0.borrow().services.signals.clone();
    assert!(signals.iter().any(|(_, pid, sig)| *pid == leader1.pid && *sig == ServiceSignal::Term));
    assert!(signals.iter().any(|(_, pid, sig)| *pid == leader1.pid && *sig == ServiceSignal::Kill));
    let _ = key1;

    // Start again, then test real `Quit { stop_sessions: Some(true) }` (`StopAll` budget):
    // SIGTERM sent immediately, SIGKILL at 10 s kills the SIGTERM-ignoring leader without setting `stopped_by_user`!
    let _key2 = start_service_up(&mut desk, &mut window, &id);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);
    let leader2 = desk.model()[Services].lives.get(&id).unwrap().leader.unwrap();
    desk.there.0.borrow_mut().services.ignores_term.insert(leader2);

    let qreq = window.request(deckhand_protocol::command::desk::Quit { stop_sessions: Some(true), unsaved: None });
    let qid = qreq.id;
    desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(qreq));
    pump(&mut desk);
    assert!(is_stopping(desk.model()));
    assert!(desk.core.ending().is_none(), "StopAll must wait for service shutdown before Ending::StopAll");
    assert!(!row(&mut desk, &mut window, &id).stopped_by_user, "stop_all must NOT set stopped_by_user");
    desk.later(Duration::from_secs(10));
    pump(&mut desk);
    assert_eq!(desk.model()[Services].runtime.get(&id).unwrap().machine.status(), crate::services::Status::Stopped);
    assert!(!is_stopping(desk.model()));
    assert!(!desk.model()[Services].services.get(&id).unwrap().stopped_by_user);
    assert_eq!(desk.core.ending(), Some(crate::engine::ends::Ending::StopAll));
    super::extract_answer::<deckhand_protocol::command::desk::Quit>(qid, desk.reads(window.link)).expect("Quit answered").expect("Quit succeeded");
}

#[test]
fn keep_sessions_off_runs_and_restarts_with_next_core() {
    let (mut desk, mut window) = a_desk();
    // Turn Keep sessions running OFF via the real setting command.
    send(&mut desk, &mut window, SettingSet { setting: Setting::KeepSessions(false) }).unwrap();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    let key1 = pump_and_start_child(&mut desk).expect("start=deckhand must start even with keep_sessions=false");
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

    // Real Quit with keep_sessions=false stops the service cleanly via the real quit lifecycle without setting stopped_by_user!
    let qreq = window.request(deckhand_protocol::command::desk::Quit { stop_sessions: None, unsaved: None });
    let qid = qreq.id;
    desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(qreq));
    pump(&mut desk);
    assert_eq!(desk.core.ending(), Some(crate::engine::ends::Ending::Quit));
    super::extract_answer::<deckhand_protocol::command::desk::Quit>(qid, desk.reads(window.link)).expect("Quit answered").expect("Quit succeeded");
    assert!(!desk.model()[Services].services.get(&id).unwrap().stopped_by_user, "keep_sessions=false Quit must not set stopped_by_user");

    // Next core starts cleanly and restarts `start = "deckhand"`!
    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window2 = desk.window();
    let key2 = pump_and_start_child(&mut desk).expect("next core must restart start=deckhand when keep_sessions was off");
    assert_ne!(key1, key2);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Running);

    // User stops it -> next core respects `stopped_by_user` and does NOT auto-start it.
    send(&mut desk, &mut window2, ServiceStop { service: id.clone() }).unwrap();
    end_if_running(&mut desk, key2, Some(0));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Stopped);
    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window3 = desk.window();
    assert!(pump_and_start_child(&mut desk).is_none(), "stopped_by_user must not auto-start on next core");
    assert_eq!(row(&mut desk, &mut window3, &id).status, ServiceStatus::Stopped);
}

#[test]
fn ownership_spares_low_fd_reader_and_stranger_and_delete_waits_for_lock() {
    // Pure ownership decision table.
    assert!(!member_ours(false, false));
    assert!(member_ours(true, false));
    assert!(member_ours(false, true));
    assert!(may_run(false, false, true)); // fail closed when uncertain

    let (mut desk, mut window) = a_desk();
    desk.attaches();
    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let lock = lock_str(&desk, "worker");
    let key = start_service_up(&mut desk, &mut window, &id);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);

    // Attach:
    //  - a daemonized child holding run.lock at fd 100 (`holds_lock_fd: true`)
    //  - a low-fd reader (`holds_lock_fd: false`, `stranger: true`) -> MUST NEVER be signalled!
    //  - an unrelated stranger reusing a group (`stranger: true`) -> MUST NEVER be signalled!
    let daemon = SyntheticProcess { id: ProcessId { pid: 5001, started: 1 }, group: 5001, holds_lock_fd: true, ignores_term: false, stranger: false, name: "daemon-child".into() };
    let low_fd_reader = SyntheticProcess { id: ProcessId { pid: 5002, started: 1 }, group: 5002, holds_lock_fd: false, ignores_term: false, stranger: true, name: "tail".into() };
    let stranger = SyntheticProcess { id: ProcessId { pid: 5003, started: 1 }, group: 5001, holds_lock_fd: false, ignores_term: false, stranger: true, name: "unrelated".into() };
    desk.there.0.borrow_mut().services.witnesses.insert(daemon.id, key);
    desk.there.0.borrow_mut().services.locks.insert(lock.clone(), SyntheticServiceLock { processes: vec![daemon, low_fd_reader, stranger], external_lock_holder: None });

    // Leader exits, leaving fd-100 daemon + strangers -> cleanup kills ONLY fd-100 daemon, spares both strangers!
    send(&mut desk, &mut window, ServiceStop { service: id.clone() }).unwrap();
    end_if_running(&mut desk, key, Some(0));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopped);
    {
        let world = desk.there.0.borrow();
        let procs = &world.services.locks[&lock].processes;
        assert!(!procs.iter().any(|p| p.id.pid == 5001), "fd-100 daemon must be killed");
        assert!(procs.iter().any(|p| p.id.pid == 5002), "low-fd reader must be spared");
        assert!(procs.iter().any(|p| p.id.pid == 5003), "stranger must be spared");
    }

    // External lock holder holds `run.lock` -> `ServiceDelete` MUST refuse, keep record & folder, and name holder!
    desk.there.0.borrow_mut().services.locks.get_mut(&lock).unwrap().external_lock_holder = Some("backup-tool (pid 8888)".into());
    let refused = send(&mut desk, &mut window, ServiceDelete { service: id.clone() }).unwrap_err();
    assert_eq!(refused.code(), ErrorCode::Busy);
    assert!(refused.message().contains("backup-tool"), "delete refusal must name lock holder: {}", refused.message());
    assert!(desk.model()[Services].services.get(&id).is_some(), "record must survive refused delete");
    let spec_path = format!("{}/services/worker/service.toml", data_dir(&desk));
    assert!(disk(&desk).get(&spec_path).is_some(), "service folder must survive refused delete");

    // Once external lock holder releases `run.lock`, `ServiceDelete` removes both record and folder cleanly!
    desk.there.0.borrow_mut().services.locks.get_mut(&lock).unwrap().external_lock_holder = None;
    send(&mut desk, &mut window, ServiceDelete { service: id.clone() }).unwrap();
    assert!(desk.model()[Services].services.get(&id).is_none(), "record removed after lock freed");
    assert!(desk.model()[Services].lives.get(&id).is_none(), "life removed after delete");
    assert!(disk(&desk).get(&spec_path).is_none(), "folder removed after lock freed");

    // Disk edit while running keeps running + marks `changed: true`; saving new approved bytes replaces cleanly;
    // starting a stopped changed service refuses until reviewed!
    let edit_id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let edit_key = start_service_up(&mut desk, &mut window, &edit_id);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    let edit_spec_path = format!("{}/services/worker/service.toml", data_dir(&desk));
    let modified = "name = \"Worker v2\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    disk(&desk).put(&edit_spec_path, modified);
    let listed = list(&mut desk, &mut window, Some(edit_id.clone())).unwrap();
    assert!(listed.services[0].changed);
    assert_eq!(listed.services[0].status, ServiceStatus::Running, "disk edit must not stop running service");

    // Saving the new approved spec replaces the running instance cleanly!
    let prev_hash = listed.services[0].hash;
    save(&mut desk, &mut window, modified, Some(edit_id.clone()), Some(prev_hash)).unwrap();
    end_if_running(&mut desk, edit_key, Some(0));
    let replaced_key = pump_and_start_child(&mut desk).expect("Replace spawns new approved version");
    assert_ne!(edit_key, replaced_key);
    send(&mut desk, &mut window, ServiceStop { service: edit_id.clone() }).unwrap();
    end_if_running(&mut desk, replaced_key, Some(0));
    pump(&mut desk);

    // Edit while stopped -> Start refuses (`Stale`) until reviewed!
    disk(&desk).put(&edit_spec_path, "name = \"Worker v3\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n");
    list(&mut desk, &mut window, Some(edit_id.clone())).unwrap();
    let err = send(&mut desk, &mut window, ServiceStart { service: edit_id.clone() }).unwrap_err();
    assert_eq!(err.code(), ErrorCode::Stale);
}

#[test]
fn authority_plugin_seam_and_unread_life_fail_closed() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;

    // Paired Mac (`UserElsewhere`) can start/stop/restart, CANNOT delete (local-only)!
    let mut paired = desk.pairs(testing::a_machine()).unwrap();
    assert_eq!(send(&mut desk, &mut paired, ServiceDelete { service: id.clone() }).unwrap_err().code(), ErrorCode::UserOnly);
    let started = send(&mut desk, &mut paired, ServiceStart { service: id.clone() }).unwrap();
    assert_eq!(started.status, ServiceStatus::Starting);
    let key = pump_and_start_child(&mut desk).unwrap();
    send(&mut desk, &mut paired, ServiceStop { service: id.clone() }).unwrap();
    end_if_running(&mut desk, key, Some(0));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut paired, &id).status, ServiceStatus::Stopped);

    // Browser can start/stop, CANNOT delete!
    let mut browser = desk.browser();
    assert_eq!(send(&mut desk, &mut browser, ServiceDelete { service: id.clone() }).unwrap_err().code(), ErrorCode::UserOnly);
    send(&mut desk, &mut browser, ServiceStart { service: id.clone() }).unwrap();
    let bkey = pump_and_start_child(&mut desk).unwrap();
    send(&mut desk, &mut browser, ServiceStop { service: id.clone() }).unwrap();
    end_if_running(&mut desk, bkey, Some(0));
    pump(&mut desk);

    // Agent at Strict level refused on start.
    let mut strict_agent = desk.agent(1, Level::Strict);
    assert!(send(&mut desk, &mut strict_agent, ServiceStart { service: id.clone() }).is_err());

    // Plugin seam: approve + auto-start + `stop_plugin_services`.
    let plugin_id: PluginId = "demo".parse().unwrap();
    let plugin_svc = desk.tries(|cx| approve_plugin_service(cx, plugin_id.clone(), "helper", DECKHAND_SPEC.into(), place("/bin/cat"))).unwrap();
    let pkey = pump_and_start_child(&mut desk).expect("plugin service with start=deckhand auto-starts");
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &plugin_svc).status, ServiceStatus::Running);
    desk.does(|cx| stop_plugin_services(cx, &plugin_id));
    pump(&mut desk);
    end_if_running(&mut desk, pkey, Some(0));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &plugin_svc).status, ServiceStatus::Stopped);

    // Plugin with Services capability can start/stop services, cannot delete.
    let mut plugin_caller = desk.plugin("demo", &[PluginCapability::Service]);
    assert!(send(&mut desk, &mut plugin_caller, ServiceDelete { service: id.clone() }).is_err());

    // Unread `service_lives` row from a newer core fails closed (`CoreOutdated`) without panicking `check()`!
    {
        let mut world = desk.there.0.borrow_mut();
        world.store.insert(("service_lives".into(), serde_json::to_string(&id).unwrap()), r#"{"generation":"future-type"}"#.into());
    }
    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window2 = desk.window();
    assert!(desk.model()[Services].lives.has_unread());
    assert_eq!(send(&mut desk, &mut window2, ServiceStart { service: id.clone() }).unwrap_err().code(), ErrorCode::CoreOutdated);
    assert_eq!(send(&mut desk, &mut window2, ServiceStop { service: id.clone() }).unwrap_err().code(), ErrorCode::CoreOutdated);
    assert_eq!(send(&mut desk, &mut window2, ServiceRestart { service: id.clone() }).unwrap_err().code(), ErrorCode::CoreOutdated);
    assert_eq!(send(&mut desk, &mut window2, ServiceDelete { service: id.clone() }).unwrap_err().code(), ErrorCode::CoreOutdated);
}

#[test]
fn core_crash_and_power_cut_between_every_life_phase() {
    // Phase 1: Crash right after `Life` commit BEFORE `launch::News::Runs` arrives -> holder still starts child -> next core claims it!
    for end_kind in [Ends::Killed, Ends::PowerCut] {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        // Run PreSpawnWork -> commits `Life` + queues Spawn on holder, BEFORE holder replies Runs!
        pump(&mut desk);
        assert!(desk.model()[Services].lives.get(&id).is_some_and(|l| l.child.is_some() && l.leader.is_none()));
        let child_key = desk.model()[Services].lives.get(&id).unwrap().child.unwrap();
        // Holder starts the child (updating its record to Running) while core crashes before receiving `Runs`!
        desk.holder(|h| {
            let _ = h.reads_all();
            h.begins(child_key);
            let _ = h.says(child_key);
            vec![]
        });
        desk.restart(end_kind);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
        desk.attaches();
        let mut window2 = desk.window();
        if end_kind == Ends::Killed {
            // Core died while machine & holder stayed up: MUST claim the existing child (never start a second copy)!
            pump(&mut desk);
            assert_eq!(desk.there.0.borrow().holder.running().len(), 1, "must claim existing child without double-spawning");
            assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Running);
        } else {
            // Power cut / reboot: old holder & child lost power, new boot ID -> next core restarts start=deckhand cleanly (1 copy)!
            let fresh_key = pump_and_start_child(&mut desk).expect("after power cut reboot, start=deckhand restarts cleanly");
            assert_ne!(fresh_key, child_key);
            assert_eq!(desk.there.0.borrow().holder.running().len(), 1, "exactly one fresh copy after reboot");
            desk.later(Duration::from_secs(3));
            pump(&mut desk);
            assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Running);
        }
    }

    // Phase 2: Crash while Running with holder silent (unattached) -> stays Away, NEVER double-started!
    {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let _k = pump_and_start_child(&mut desk).unwrap();
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

        // Holder link cut -> Away (still alive in holder), then core crashes and restarts WITHOUT holder attaching yet!
        desk.cuts(0);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away);
        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
        let mut window2 = desk.window();
        // Before holder reattaches, the service is known live (`Away`), NEVER double-started!
        assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Away);
        // When holder reattaches, the running child is claimed cleanly -> Running, still only 1 child!
        desk.attaches();
        pump(&mut desk);
        assert_eq!(desk.there.0.borrow().holder.running().len(), 1);
        assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Running);
    }

    // Phase 3: Crash while Running AND holder dies -> next core sees `Dead`, cleans up previous group, then restarts `start = "deckhand"`!
    {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let key1 = pump_and_start_child(&mut desk).unwrap();
        desk.later(Duration::from_secs(3));
        pump(&mut desk);

        desk.holder_dies();
        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
        desk.attaches();
        let mut window2 = desk.window();
        pump(&mut desk);
        desk.later(Duration::from_secs(1));
        let key2 = pump_and_start_child(&mut desk).expect("dead holder triggers cleanup then restart");
        assert_ne!(key1, key2);
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Running);
    }

    // Phase 4: Crash while `Stopping(Stop)` -> next core remembers `stopped_by_user` and stops the claimed child!
    {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let key = pump_and_start_child(&mut desk).unwrap();
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        let leader = desk.model()[Services].lives.get(&id).unwrap().leader.unwrap();
        desk.there.0.borrow_mut().services.ignores_term.insert(leader);
        send(&mut desk, &mut window, ServiceStop { service: id.clone() }).unwrap();
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopping);

        // Core crashes mid-stop!
        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
        desk.attaches();
        let mut window2 = desk.window();
        pump(&mut desk);
        assert!(row(&mut desk, &mut window2, &id).stopped_by_user);
        assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Stopping, "must resume stopping claimed child");
        desk.holder(|h| vec![h.ends(key, Some(0))]);
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Stopped);
        assert!(row(&mut desk, &mut window2, &id).stopped_by_user);
    }

    // Phase 5: Crash while `Stopping(Delete)` -> next core remembers Delete intent and keeps stopping until gone!
    {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
        let key = start_service_up(&mut desk, &mut window, &id);
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        let leader = desk.model()[Services].lives.get(&id).unwrap().leader.unwrap();
        desk.there.0.borrow_mut().services.ignores_term.insert(leader);
        let req = window.request(ServiceDelete { service: id.clone() });
        desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(req));
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopping);

        // Crash mid-delete!
        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
        desk.attaches();
        let mut window2 = desk.window();
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Stopping, "must resume Stopping(Delete) after crash");
        desk.holder(|h| vec![h.ends(key, Some(0))]);
        pump(&mut desk);
        // Once child exits, service is stopped and a retry of Delete finishes removal cleanly.
        send(&mut desk, &mut window2, ServiceDelete { service: id.clone() }).unwrap();
        assert!(desk.model()[Services].services.get(&id).is_none());
        let _ = user_id("worker");
    }
}

// ---- R1 regression tests (each verified RED before fix, GREEN after fix)

#[test]
fn p0_1_disconnected_holder_before_runs_with_closed_lock_fd_never_double_spawns() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    // PreSpawnWork commits Life with `child = Some(key), leader = None` and queues Spawn on holder.
    pump(&mut desk);
    let key1 = desk.model()[Services].lives.get(&id).unwrap().child.expect("child recorded before Runs");
    assert!(desk.model()[Services].lives.get(&id).unwrap().leader.is_none());

    // Holder starts the child (so holder's ChildRecord knows its PID), the child closes fd 100 (`run.lock`),
    // AND the holder link drops BEFORE the `Runs` frame reaches the core!
    desk.holder(|h| {
        let _ = h.reads_all();
        h.begins(key1);
        let _ = h.says(key1);
        vec![]
    });
    desk.there.0.borrow_mut().services.closed_lock_fd.insert(key1);
    desk.cuts(0);
    // Pump any inspection workers queued on HolderGone.
    pump(&mut desk);

    // Must STAY `Away` (never convert to HolderGone/GroupGone/Backoff just because lock is free when leader=None!).
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away, "unknown-leader service with closed lock fd must stay Away");
    assert_eq!(desk.there.0.borrow().holder.running().len(), 1);

    // Advance past any backoff delay, then reattach the SAME holder: MUST reclaim key1 and NEVER spawn a second copy!
    desk.later(Duration::from_secs(5));
    desk.attaches();
    pump(&mut desk);
    desk.later(Duration::from_secs(5));
    assert!(pump_and_start_child(&mut desk).is_none(), "must reclaim existing child, never spawn a second copy");
    assert_eq!(desk.there.0.borrow().holder.running().len(), 1, "exactly one copy running");
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);
    assert!(desk.model()[Services].lives.get(&id).unwrap().leader.is_some(), "reclaim must record leader pid");
}

#[test]
fn p0_2_delete_refuses_symlinked_services_parent_without_deleting_target() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let d = disk(&desk);
    // Create an unrelated directory with a matching slug and a precious file.
    d.put("/srv/work/precious/worker/keep.txt", "do not delete");
    // Replace `<data>/services` with a symlink to `/srv/work/precious`!
    let services_root = format!("{}/services", data_dir(&desk));
    d.delete(&services_root);
    d.link(&services_root, "/srv/work/precious");

    let err = send(&mut desk, &mut window, ServiceDelete { service: id.clone() }).unwrap_err();
    assert_eq!(err.code(), ErrorCode::WrongKind, "symlinked services parent must be refused: {err:?}");
    assert_eq!(d.get("/srv/work/precious/worker/keep.txt").as_deref(), Some(b"do not delete".as_slice()), "unrelated target directory must NEVER be removed");
    assert!(desk.model()[Services].services.get(&id).is_some(), "record must stay intact when delete is refused");
}

#[test]
fn p0_4_delete_reserves_idle_and_spawning_service_against_start_and_save() {
    // Part A: Deleting a pre-spawning (`spawning = true`) service cancels the pending start and blocks concurrent start/save.
    let (mut desk, mut window) = a_desk();
    desk.attaches();
    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;

    // Queue ServiceStart (PreSpawnWork is now in flight; spawning == true, live == false, prev == false).
    let start_reply = send_without_pumping(&mut desk, &mut window, ServiceStart { service: id.clone() });
    assert_eq!(start_reply.unwrap().status, ServiceStatus::Starting);
    assert!(desk.is_at_work("PreSpawnWork"));

    // Issue ServiceDelete while PreSpawnWork is STILL running (do not pump yet).
    let del_req = window.request(ServiceDelete { service: id.clone() });
    let del_id = del_req.id;
    desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(del_req));

    // Concurrent ServiceStart and ServiceSave MUST be refused (`Busy`) while delete is in flight!
    let err_start = send_without_pumping(&mut desk, &mut window, ServiceStart { service: id.clone() }).unwrap_err();
    assert_eq!(err_start.code(), ErrorCode::Busy, "start during delete must be refused: {err_start:?}");
    let err_save = send_without_pumping(
        &mut desk,
        &mut window,
        deckhand_protocol::command::automation::ServiceSave {
            toml: deckhand_protocol::text::Text::new("name = \"Worker v2\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n").unwrap(),
            service: Some(id.clone()),
            hash: None,
        },
    )
    .unwrap_err();
    assert_eq!(err_save.code(), ErrorCode::Busy, "save during delete must be refused: {err_save:?}");

    // Now finish PreSpawnWork BEFORE DeleteFilesWork: cancelled PreSpawnWork MUST NOT launch a child!
    desk.works("PreSpawnWork");
    desk.holder(|h| h.reads_all());
    assert!(desk.there.0.borrow().holder.starting().is_empty(), "cancelled pre-spawn must never launch child during delete");
    assert!(desk.there.0.borrow().holder.running().is_empty(), "no live child may exist while delete runs");

    // Finish DeleteFilesWork: delete completes cleanly and removes record & files.
    pump(&mut desk);
    let del_res = super::extract_answer::<ServiceDelete>(del_id, desk.reads(window.link)).expect("delete answered");
    del_res.expect("delete succeeds cleanly");
    assert!(desk.model()[Services].services.get(&id).is_none());

    // Part B: Deleting an IDLE service also blocks concurrent start and save while DeleteFilesWork is in flight!
    let id2 = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let del2_req = window.request(ServiceDelete { service: id2.clone() });
    let del2_id = del2_req.id;
    desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(del2_req));
    assert!(desk.is_at_work("DeleteFilesWork"));

    let err_start2 = send_without_pumping(&mut desk, &mut window, ServiceStart { service: id2.clone() }).unwrap_err();
    assert_eq!(err_start2.code(), ErrorCode::Busy, "start during idle delete must be refused");
    let err_save2 = send_without_pumping(
        &mut desk,
        &mut window,
        deckhand_protocol::command::automation::ServiceSave {
            toml: deckhand_protocol::text::Text::new("name = \"Worker v3\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n").unwrap(),
            service: Some(id2.clone()),
            hash: None,
        },
    )
    .unwrap_err();
    assert_eq!(err_save2.code(), ErrorCode::Busy, "save during idle delete must be refused");

    pump(&mut desk);
    super::extract_answer::<ServiceDelete>(del2_id, desk.reads(window.link)).expect("idle delete answered").expect("idle delete succeeds");
    assert!(desk.model()[Services].services.get(&id2).is_none());
}

#[test]
fn p0_5_delayed_signal_worker_cannot_kill_replacement_gen_or_clear_wrong_prev_gen() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let key1 = start_service_up(&mut desk, &mut window, &id);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

    // Issue Restart -> queues SignalWork(gen=1, Term) WITHOUT executing it yet!
    let r = send_without_pumping(&mut desk, &mut window, ServiceRestart { service: id.clone() }).unwrap();
    assert_eq!(r.status, ServiceStatus::Stopping);
    assert!(desk.is_at_work("SignalWork"));

    // Leader 1 exits independently BEFORE SignalWork(gen=1) finishes!
    // `on_launch_over` queues InspectWork; run ONLY InspectWork first!
    desk.holder(|h| vec![h.ends(key1, Some(0))]);
    if desk.is_at_work("InspectWork") {
        desk.works("InspectWork");
    }
    // If Gen 2 had already been allowed to start while SignalWork(gen=1) was still in flight,
    // running SignalWork(gen=1) next would discover and KILL Gen 2!
    if desk.is_at_work("PreSpawnWork") {
        desk.works("PreSpawnWork");
        desk.holder(|h| h.reads_all());
        let starting = desk.there.0.borrow().holder.starting();
        for key in starting {
            desk.holder(|h| vec![h.starts(key)]);
        }
    }
    // Now run the delayed SignalWork(gen=1)!
    if desk.is_at_work("SignalWork") {
        desk.works("SignalWork");
    }
    // Pump any remaining follow-up work to complete the restart cleanly.
    let key2 = pump_and_start_child(&mut desk).or_else(|| desk.model()[Services].lives.get(&id).and_then(|l| l.child));
    let key2 = key2.expect("replacement generation must exist and survive");
    assert_ne!(key1, key2);
    assert!(desk.there.0.borrow().holder.running().contains(&key2), "delayed SignalWork from gen 1 MUST NOT kill replacement gen 2!");
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);
}

#[test]
fn p0_6_quit_stop_all_stops_detached_descendants_and_enforces_hard_12s_bound() {
    use crate::engine::ends::Ending;
    use deckhand_protocol::command::desk::Quit;

    // Part A: Real `Quit { stop_sessions: Some(true) }` stops a SIGTERM-ignoring leader AND its detached fd-100 child before Ending::StopAll!
    {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let lock = lock_str(&desk, "daemon");
        let key = pump_and_start_child(&mut desk).unwrap();
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        let leader = desk.model()[Services].lives.get(&id).unwrap().leader.unwrap();
        desk.there.0.borrow_mut().services.ignores_term.insert(leader);
        let detached = SyntheticProcess { id: ProcessId { pid: 6101, started: 1 }, group: 6101, holds_lock_fd: true, ignores_term: true, stranger: false, name: "detached-child".into() };
        desk.there.0.borrow_mut().services.witnesses.insert(detached.id, key);
        desk.there.0.borrow_mut().services.locks.insert(lock.clone(), SyntheticServiceLock { processes: vec![detached], external_lock_holder: None });

        // Send real Quit with stop_sessions = Some(true).
        let req = window.request(Quit { stop_sessions: Some(true), unsaved: None });
        let qid = req.id;
        desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(req));
        pump(&mut desk);

        // Core must NOT have ended yet while the service + detached child are stopping!
        assert!(desk.core.ending().is_none(), "Quit StopAll must stop services before Ending::StopAll");
        assert!(is_stopping(desk.model()));
        assert!(!row(&mut desk, &mut window, &id).stopped_by_user, "StopAll must not set stopped_by_user");

        // Advance 10 s -> SIGKILL kills BOTH the leader AND the detached fd-100 child -> Quit completes with Ending::StopAll!
        desk.later(Duration::from_secs(10));
        pump(&mut desk);
        assert!(desk.there.0.borrow().services.locks[&lock].processes.is_empty(), "detached fd-100 descendant must be killed by StopAll");
        assert!(!is_stopping(desk.model()));
        assert_eq!(desk.core.ending(), Some(Ending::StopAll), "Quit must end with Ending::StopAll after services stop");
        super::extract_answer::<Quit>(qid, desk.reads(window.link)).expect("Quit answered").expect("Quit succeeded");
    }

    // Part B: Inaccessible external lock holder -> hard 12-second completion bound (NEVER loops KILL every 2s forever!).
    {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let _id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let lock = lock_str(&desk, "daemon");
        let _key = pump_and_start_child(&mut desk).unwrap();
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        desk.there.0.borrow_mut().services.locks.insert(lock.clone(), SyntheticServiceLock { processes: vec![], external_lock_holder: Some("root-backup (pid 42)".into()) });

        let req = window.request(Quit { stop_sessions: Some(true), unsaved: None });
        let qid = req.id;
        desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(req));
        pump(&mut desk);
        assert!(desk.core.ending().is_none());

        // At 10 s: KILL fires, external lock holder still holds lock -> still Stopping until 12 s budget!
        desk.later(Duration::from_secs(10));
        pump(&mut desk);

        // At 12 s: hard budget expires -> stops looping KILL, is_stopping becomes false, Quit finishes with Ending::StopAll!
        desk.later(Duration::from_secs(2));
        pump(&mut desk);
        assert!(!is_stopping(desk.model()), "StopAll must finish within hard 12s budget even for inaccessible survivor");
        assert_eq!(desk.core.ending(), Some(Ending::StopAll), "Quit must complete at 12s hard bound");
        super::extract_answer::<Quit>(qid, desk.reads(window.link)).expect("Quit answered").expect("Quit succeeded");

        // Advancing further MUST NOT keep scheduling KILL every 2 seconds!
        let sigs_at_12s = desk.there.0.borrow().services.signals.len();
        desk.later(Duration::from_secs(10));
        pump(&mut desk);
        assert_eq!(desk.there.0.borrow().services.signals.len(), sigs_at_12s, "must not loop KILL after 12s StopAll budget");
    }
}

#[test]
fn p1_7_acknowledged_user_stop_survives_immediate_power_cut() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    let _key = pump_and_start_child(&mut desk).unwrap();
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

    // User stops the service (acknowledged!).
    let reply = send(&mut desk, &mut window, ServiceStop { service: id.clone() }).unwrap();
    assert!(matches!(reply.status, ServiceStatus::Stopping | ServiceStatus::Stopped));

    // Power cut IMMEDIATELY after acknowledged ServiceStop!
    desk.restart(Ends::PowerCut);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window2 = desk.window();
    assert!(pump_and_start_child(&mut desk).is_none(), "acknowledged user Stop MUST survive power cut and NOT auto-start on next boot");
    let r = row(&mut desk, &mut window2, &id);
    assert!(r.stopped_by_user, "stopped_by_user must survive immediate power cut");
    assert_eq!(r.status, ServiceStatus::Stopped);
}

#[test]
fn p1_8_boot_preserves_waiting_manual_start_and_reclaim_preserves_restart_intent() {
    // Part A: Manual service requested to Start before first holder attachment enters Waiting and starts on attach!
    {
        let (mut desk, mut window) = a_desk();
        // NOTE: holder NOT attached yet!
        let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
        let r = send(&mut desk, &mut window, ServiceStart { service: id.clone() }).unwrap();
        assert_eq!(r.status, ServiceStatus::Waiting);

        // First holder attach runs Boot(None): MUST preserve Waiting start intention and launch!
        desk.attaches();
        let key = pump_and_start_child(&mut desk).expect("first holder attach must start Waiting manual service");
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);
        let _ = key;
    }

    // Part B: Crash during `Stopping(Restart)` preserves restart intent when the old child is reclaimed!
    {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
        let key1 = start_service_up(&mut desk, &mut window, &id);
        desk.later(Duration::from_secs(3));
        pump(&mut desk);
        let leader1 = desk.model()[Services].lives.get(&id).unwrap().leader.unwrap();
        desk.there.0.borrow_mut().services.ignores_term.insert(leader1);

        send(&mut desk, &mut window, ServiceRestart { service: id.clone() }).unwrap();
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopping);

        // Core crashes mid-restart while old child still lives in holder!
        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
        desk.attaches();
        let mut window2 = desk.window();
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Stopping, "reclaim after crash during Stopping(Restart) must resume stopping");
        // Old child exits -> replacement child MUST launch!
        desk.holder(|h| vec![h.ends(key1, Some(0))]);
        let key2 = pump_and_start_child(&mut desk).expect("reclaimed Restart intent must spawn replacement child");
        assert_ne!(key1, key2);
    }
}

#[test]
fn p1_9_queue_full_does_not_strand_health_probes_or_early_exit_port_checks() {
    use crate::engine::{
        Cx, Outcome, Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        on,
    };
    use deckhand_protocol::{command::desk::Done, error::Refusal};

    #[derive(Debug, Clone, PartialEq)]
    struct HoldNet(u32);
    impl Work for HoldNet {
        type Made = ();
        const POOL: Pool = Pool::Network;
        const EFFECT: Effect = Effect::Looks;
        const AT_MOST: Duration = Duration::from_secs(30);
        fn work(self, _: &mut dyn Outside) -> Result<(), Refusal> {
            Ok(())
        }
    }
    #[derive(Debug, Clone, PartialEq)]
    struct AfterHoldNet(u32);
    impl Step for AfterHoldNet {
        type Came = ();
        type Reply = Done;
        fn go_on(self, _: &mut Cx<'_>, _: Result<(), Refusal>) -> Outcome<Done> {
            Ok(Done {}.into())
        }
    }
    impl Unasked for AfterHoldNet {}

    let (mut desk, mut window) = a_desk();
    desk.attaches();

    // 1. Health probe QueueFull must NOT leave `probe_in_flight = true` forever!
    let web_id = save(&mut desk, &mut window, PROBE_SPEC, None, None).unwrap().service;
    let _wkey = start_service_up(&mut desk, &mut window, &web_id);
    desk.there.0.borrow_mut().services.tcp_up.insert(18787);

    // Fill Pool::Network completely (4 running + 32 queued = 36).
    desk.does(|cx| {
        for i in 0..36_u32 {
            cx.begin(on::work(HoldNet(i)), AfterHoldNet(i)).unwrap();
        }
    });
    // Trigger probe tick while Pool::Network is full -> QueueFull!
    desk.later(Duration::from_secs(1));
    // Now drain the filler HoldNet jobs.
    for _ in 0..40 {
        if desk.is_at_work("HoldNet") {
            desk.works("HoldNet");
        } else {
            break;
        }
    }
    // Next tick MUST probe and transition web_id to Running (never permanently stranded)!
    desk.later(Duration::from_secs(1));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &web_id).status, ServiceStatus::Running, "health probe must recover after QueueFull");

    // 2. Early-exit port check QueueFull must NOT leave a dead service marked live!
    let exit_spec = "name = \"QuickExit\"\nargv = [\"/bin/cat\"]\nports = [18792]\nstart = \"manual\"\n";
    let exit_id = save(&mut desk, &mut window, exit_spec, None, None).unwrap().service;
    let ekey = start_service_up(&mut desk, &mut window, &exit_id);
    // Fill Pool::Network completely again.
    desk.does(|cx| {
        for i in 100..136_u32 {
            cx.begin(on::work(HoldNet(i)), AfterHoldNet(i)).unwrap();
        }
    });
    // Leader exits 0 within 3 s while Pool::Network is full!
    desk.holder(|h| vec![h.ends(ekey, Some(0))]);
    for _ in 0..40 {
        if desk.is_at_work("HoldNet") {
            desk.works("HoldNet");
        } else {
            break;
        }
    }
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &exit_id).status, ServiceStatus::Stopped, "early exit with QueueFull must process exit cleanly and not leave service live");
}

#[test]
fn p1_10_daemonization_requires_owned_group_or_lock_holder_not_unrelated_listener() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    // Service with `restart = "always"` exits 0 within 3 s while an UNRELATED program holds its port:
    // MUST NOT be marked Failed (Daemonized) — must back off and restart!
    let spec = "name = \"ShortLived\"\nargv = [\"/bin/cat\"]\nports = [18795]\nrestart = \"always\"\nstart = \"manual\"\n";
    let id = save(&mut desk, &mut window, spec, None, None).unwrap().service;
    let key = start_service_up(&mut desk, &mut window, &id);
    // Unrelated external program (pid 7777, not in service group and not holding run.lock) listens on 18795.
    desk.there.0.borrow_mut().services.port_owners.insert(18795, PortBusy::Held { pid: Some(7777), name: Some("unrelated".into()), every_interface: false });
    desk.holder(|h| vec![h.ends(key, Some(0))]);
    pump(&mut desk);
    let r = row(&mut desk, &mut window, &id);
    assert_eq!(r.status, ServiceStatus::Backoff, "unrelated port listener must NOT falsely mark service daemonized: {r:?}");
    desk.there.0.borrow_mut().services.port_owners.remove(&18795);
}

// ---- R2 pivot regression tests (RED on c14b6a144, GREEN after bounded pivot)

#[test]
fn same_holder_rechecks_an_exited_one_shot_without_restarting_it() {
    for replaced in [false, true] {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, NEVER_RESTART_SPEC, None, None).unwrap().service;
        let key = start_service_up(&mut desk, &mut window, &id);
        let lock = lock_str(&desk, "oneshot");
        desk.there.0.borrow_mut().services.locks.entry(lock.clone()).or_default().external_lock_holder = Some("outsider".into());
        desk.holder(|h| vec![h.ends(key, Some(0))]);
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away);
        if replaced {
            desk.holder_dies();
        } else {
            desk.cuts(usize::MAX);
        }
        desk.there.0.borrow_mut().services.locks.remove(&lock);
        desk.attaches();
        pump(&mut desk);
        desk.later(Duration::from_secs(2));
        assert!(pump_and_start_child(&mut desk).is_none());
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopped);
        assert!(desk.there.0.borrow().services.signals.is_empty());
    }
}

#[test]
fn boot_policy_survives_a_released_child_fence_on_the_same_holder() {
    for start in ["deckhand", "login"] {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let spec = format!("{}restart = \"never\"\n", DECKHAND_SPEC.replace("deckhand", start));
        let id = save(&mut desk, &mut window, &spec, None, None).unwrap().service;
        let key = pump_and_start_child(&mut desk).unwrap();
        let lock = lock_str(&desk, "daemon");
        desk.there.0.borrow_mut().services.locks.entry(lock.clone()).or_default().external_lock_holder = Some("outsider".into());
        desk.holder(|h| vec![h.ends(key, Some(0))]);
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away);

        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin")]);
        desk.attaches();
        assert!(pump_and_start_child(&mut desk).is_none(), "boot must respect the occupied lock");
        desk.cuts(usize::MAX);
        desk.there.0.borrow_mut().services.locks.remove(&lock);
        desk.attaches();
        pump(&mut desk);
        desk.later(Duration::from_secs(2));
        assert!(pump_and_start_child(&mut desk).is_some_and(|next| next != key), "start={start}");
        assert_eq!(desk.there.0.borrow().holder.ran.len(), 2);
        assert!(desk.there.0.borrow().services.signals.is_empty());
    }
}

#[test]
fn boot_policy_survives_missing_or_failed_start_and_receipt_retirement() {
    for failed in [false, true] {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let key = desk.model()[Services].lives.get(&id).unwrap().child.unwrap();
        if failed {
            desk.holder(|h| {
                h.reads_all();
                h.fails(key, deckhand_holder_wire::record::Step::Program, 2);
                vec![]
            });
        }
        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin")]);
        desk.attaches();
        pump(&mut desk);
        desk.later(Duration::from_secs(2));
        assert!(pump_and_start_child(&mut desk).is_some_and(|new| new != key), "failed={failed}");
        assert!(desk.there.0.borrow().services.cancelled.contains(&key));
        assert_eq!(desk.there.0.borrow().holder.ran.len(), 1);
    }
}

#[test]
fn disconnected_exit_resumes_restart_only_after_retirement() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();
    let id = save(&mut desk, &mut window, &format!("{NO_PROBE_SPEC}restart = \"always\"\n"), None, None).unwrap().service;
    let key = start_service_up(&mut desk, &mut window, &id);
    desk.cuts(0);
    desk.holder(|h| {
        h.stops(key, Some(0));
        vec![]
    });
    pump(&mut desk);
    assert!(desk.there.0.borrow().services.attempts.is_empty());
    desk.attaches();
    desk.later(Duration::from_secs(2));
    assert!(pump_and_start_child(&mut desk).is_some_and(|new| new != key));
}

#[test]
fn refused_fenced_delete_preserves_files_and_releases_durable_intent() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();
    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    start_service_up(&mut desk, &mut window, &id);
    let lock = lock_str(&desk, "worker");
    desk.there.0.borrow_mut().services.locks.entry(lock.clone()).or_default().external_lock_holder = Some("outsider".into());
    assert_eq!(send(&mut desk, &mut window, ServiceDelete { service: id.clone() }).unwrap_err().code(), ErrorCode::Busy);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away);
    desk.there.0.borrow_mut().services.locks.remove(&lock);
    desk.restart(Ends::PowerCut);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin")]);
    desk.attaches();
    let mut next = desk.window();
    start_service_up(&mut desk, &mut next, &id);
}

#[test]
fn unused_preflight_does_not_accumulate_under_backpressure_or_stop() {
    for (full_before, stop) in [(true, false), (false, true), (false, false)] {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
        desk.there.0.borrow_mut().holder.full = full_before;
        send_without_pumping(&mut desk, &mut window, ServiceStart { service: id.clone() }).unwrap();
        assert_eq!(desk.is_at_work("PreSpawnWork"), !full_before);
        if stop {
            send_without_pumping(&mut desk, &mut window, ServiceStop { service: id }).unwrap();
        } else {
            desk.there.0.borrow_mut().holder.full = true;
        }
        pump(&mut desk);
        assert!(desk.there.0.borrow().services.attempts.is_empty());
        assert!(desk.there.0.borrow().holder.on_its_way().is_empty());
    }
}

#[test]
fn receipts_and_log_writer_are_required_on_the_current_attachment() {
    let (mut desk, mut window) = a_desk();
    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    send(&mut desk, &mut window, ServiceStart { service: id.clone() }).unwrap();
    assert!(pump_and_start_child(&mut desk).is_none());
    desk.attaches();
    assert!(desk.is_at_work("PreSpawnWork"));
    desk.cuts(0);
    assert!(desk.model()[crate::terminal::Terminals].holder_revision().is_none());
    let receipt = deckhand_holder_wire::launch::SERVICE_RECEIPT_REVISION;
    for revision in [receipt - 1, receipt] {
        desk.there.0.borrow_mut().holder.revision = revision;
        desk.attaches();
        assert!(pump_and_start_child(&mut desk).is_none(), "holder revision {revision}");
        assert!(desk.there.0.borrow().holder.ran.is_empty());
        assert!(desk.there.0.borrow().services.attempts.is_empty());
        desk.cuts(0);
    }
    desk.there.0.borrow_mut().holder.revision = deckhand_holder_wire::launch::SERVICE_LOG_WRITER_REVISION;
    desk.attaches();
    let key = pump_and_start_child(&mut desk).unwrap();
    assert_eq!(desk.model()[Services].lives.get(&id).unwrap().child, Some(key));
    assert!(matches!(desk.there.0.borrow().holder.ran[0].launch.role, deckhand_holder_wire::launch::Role::ReceiptedService(..)));
    let proof = desk.model()[Services].lives.get(&id).unwrap().receipt.clone().unwrap();
    desk.cuts(0);
    desk.there.0.borrow_mut().holder.revision = receipt;
    desk.attaches();
    assert!(pump_and_start_child(&mut desk).is_none());
    let life = desk.model()[Services].lives.get(&id).unwrap();
    assert_eq!((life.child, life.receipt.as_ref()), (Some(key), Some(&proof)));
    assert_eq!(desk.there.0.borrow().holder.ran.len(), 1);
    assert!(desk.there.0.borrow().services.signals.is_empty());
}

#[test]
fn receipt_recovers_before_runs_only_after_replacement_holder() {
    for (prepared, crash_after_proof) in [(false, false), (true, false), (false, true), (true, true)] {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let life = desk.model()[Services].lives.get(&id).unwrap();
        let key = life.child.unwrap();
        let gate = life.receipt.clone().unwrap();
        assert_eq!(gate.child, key);
        assert_eq!(life.slot.boot(), Some(desk.model().engine.boot()));
        assert_eq!(desk.there.0.borrow().services.attempts[&gate.attempt.directory], gate.attempt);
        desk.holder(|h| {
            h.reads_all();
            if prepared {
                h.begins(key);
            }
            vec![]
        });
        desk.there.0.borrow_mut().services.closed_lock_fd.insert(key);
        desk.there.0.borrow_mut().services.closed_witness_fd.insert(key);
        desk.cuts(0);
        pump(&mut desk);
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away);
        assert!(desk.there.0.borrow().services.signals.is_empty());
        assert!(!desk.there.0.borrow().services.cancelled.contains(&key));
        desk.holder_dies();
        desk.restart(Ends::Killed);
        set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin")]);
        desk.attaches();
        if crash_after_proof {
            desk.works("Recover");
            assert!(desk.is_at_work("Retire"));
            assert!(desk.there.0.borrow().services.attempts.contains_key(&gate.attempt.directory));
            desk.restart(Ends::Killed);
            set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin")]);
            desk.attaches();
        }
        pump(&mut desk);
        desk.later(Duration::from_secs(1));
        let next = pump_and_start_child(&mut desk).expect("after cancellation or stopping the verified survivor, policy starts a fresh copy");
        assert_ne!(key, next);
        let world = desk.there.0.borrow();
        assert_eq!(world.holder.ran.iter().filter(|r| r.runs).map(|r| r.key).collect::<Vec<_>>(), [next]);
        assert_eq!(world.services.signals.len(), usize::from(prepared));
        assert_eq!(world.services.cancelled.contains(&key), !prepared);
        assert!(!world.services.attempts.contains_key(&gate.attempt.directory));
    }
}

#[test]
fn publication_before_lock_does_not_prove_exec_or_allow_replacement() {
    for failed in [false, true] {
        let (mut desk, mut window) = a_desk();
        desk.attaches();
        let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
        let lock = lock_str(&desk, "daemon");
        let key = desk.model()[Services].lives.get(&id).unwrap().child.unwrap();
        desk.holder(|h| h.reads_all());
        let pid = ProcessId { pid: 5100, started: 6 };
        {
            let mut world = desk.there.0.borrow_mut();
            world.services.before_lock.insert(key, pid);
            world.services.witnesses.insert(pid, key);
            world.services.locks.entry(lock.clone()).or_default().processes.push(SyntheticProcess {
                id: pid,
                group: pid.pid,
                holds_lock_fd: false,
                ignores_term: false,
                stranger: false,
                name: "pre-exec".into(),
            });
        }
        desk.cuts(0);
        desk.attaches();
        assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Starting);
        assert!(desk.there.0.borrow().services.signals.is_empty());
        if failed {
            // A different program wins the reusable lock. An authoritative failure
            // does not erase the published decision, or authorize killing that program.
            let outsider = SyntheticProcess { id: ProcessId { pid: 5101, started: 7 }, group: 5101, holds_lock_fd: true, ignores_term: false, stranger: true, name: "outsider".into() };
            desk.there.0.borrow_mut().services.locks.get_mut(&lock).unwrap().processes = vec![outsider];
            desk.holder(|h| vec![h.fails(key, deckhand_holder_wire::record::Step::Lock, 11)]);
        } else {
            desk.holder_dies();
            desk.attaches();
        }
        assert!(!desk.is_at_work("PreSpawnWork"));
        assert!(desk.there.0.borrow().holder.ran.is_empty());
        pump(&mut desk);
        desk.later(Duration::from_secs(1));
        let replacement = pump_and_start_child(&mut desk);
        let world = desk.there.0.borrow();
        assert!(!world.services.cancelled.contains(&key));
        if failed {
            assert!(world.services.signals.is_empty() && replacement.is_none());
            assert_eq!(world.services.locks[&lock].processes[0].id.pid, 5101);
            assert!(desk.model()[Services].lives.get(&id).unwrap().receipt.is_some());
        } else {
            assert_eq!(world.services.signals, [(lock.clone(), pid.pid, ServiceSignal::Kill)]);
            assert!(world.services.locks[&lock].processes.is_empty());
            assert!(replacement.is_some_and(|next| next != key));
        }
    }
}

#[test]
fn r2_1_replacement_holder_with_unknown_pid_and_closed_fd100_stays_away_never_double_spawns() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    pump(&mut desk);
    let key1 = desk.model()[Services].lives.get(&id).unwrap().child.expect("child recorded before Runs");
    assert!(desk.model()[Services].lives.get(&id).unwrap().leader.is_none());

    // Holder starts child, child closes fd 100 (free lock!), BEFORE `Runs` reaches core -> HOLDER DIES!
    desk.holder(|h| {
        let _ = h.reads_all();
        h.begins(key1);
        vec![]
    });
    desk.there.0.borrow_mut().services.closed_lock_fd.insert(key1);
    // The directory was stripped. Neither a free lock nor a missing receipt proves absence.
    desk.there.0.borrow_mut().services.attempts.clear();
    desk.holder_dies();
    // Replacement holder (different Instance!) attaches on the SAME boot!
    desk.attaches();
    pump(&mut desk);
    desk.later(Duration::from_secs(5));
    pump(&mut desk);

    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away, "replacement holder cannot prove unknown-PID child dead: must stay Away");
    assert_eq!(desk.there.0.borrow().holder.ran.iter().filter(|r| r.runs).count(), 1, "original OS process still running as the sole copy");
    assert!(desk.there.0.borrow().holder.running().is_empty(), "replacement holder must spawn ZERO copies alongside unknown-PID survivor");

    // Even after a core crash & restart on the SAME boot with the replacement holder, MUST STAY Away!
    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window2 = desk.window();
    pump(&mut desk);
    desk.later(Duration::from_secs(5));
    assert!(pump_and_start_child(&mut desk).is_none(), "must stay Away across core restart on same boot");
    assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Away);
    assert_eq!(desk.there.0.borrow().holder.ran.iter().filter(|r| r.runs).count(), 1);
    assert!(desk.there.0.borrow().holder.running().is_empty());

    // Only a different OS boot (PowerCut / reboot) retires old process identity and allows fresh start!
    desk.restart(Ends::PowerCut);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window3 = desk.window();
    let fresh = pump_and_start_child(&mut desk).expect("different boot retires unknown old identity");
    assert_ne!(fresh, key1);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window3, &id).status, ServiceStatus::Running);
    assert_eq!(desk.there.0.borrow().holder.running().len(), 1);
}

#[test]
fn r2_5_restart_before_runs_never_signals_unidentified_child_or_overlaps_replacement() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    // PreSpawnWork commits Submitted (`child = Some(key1), leader = None`) without delivering Runs!
    send(&mut desk, &mut window, ServiceStart { service: id.clone() }).unwrap();
    pump(&mut desk);
    let key1 = desk.model()[Services].lives.get(&id).unwrap().child.expect("child submitted");
    assert!(desk.model()[Services].lives.get(&id).unwrap().leader.is_none());

    // Restart BEFORE `Runs` arrives: MUST NOT queue SignalWork against an unidentified submitted child!
    let reply = send_without_pumping(&mut desk, &mut window, ServiceRestart { service: id.clone() }).unwrap();
    assert_eq!(reply.status, ServiceStatus::Stopping);
    assert!(!desk.is_at_work("SignalWork"), "must never launch destructive SignalWork against an unidentified Submitted child");

    // Holder reports spawn failed (`Fate::Failed`) -> proven never ran -> cleanly starts replacement gen 2!
    desk.holder(|h| {
        let _ = h.reads_all();
        vec![h.fails(key1, deckhand_holder_wire::record::Step::Program, 2)]
    });
    let key2 = pump_and_start_child(&mut desk).expect("proven Failed launch must cleanly start replacement gen 2");
    assert_ne!(key1, key2);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

    // Part B: On a Running service (known leader), Restart queues ONE serialized SignalWork(Term).
    // If leader exits BEFORE SignalWork(Term) completes, NO overlapping InspectWork is started and
    // gen 3 MUST NOT start until SignalWork(Term) finishes!
    let r2 = send_without_pumping(&mut desk, &mut window, ServiceRestart { service: id.clone() }).unwrap();
    assert_eq!(r2.status, ServiceStatus::Stopping);
    assert!(desk.is_at_work("SignalWork"));
    // Leader exits cleanly while SignalWork(Term) is still active!
    desk.holder(|h| vec![h.ends(key2, Some(0))]);
    assert!(!desk.is_at_work("InspectWork"), "must NOT launch overlapping InspectWork while SignalWork is active");
    assert!(!desk.is_at_work("PreSpawnWork"), "must NOT start replacement gen 3 while gen 2 SignalWork is still executing");
    // Now finish SignalWork(Term) -> retires gen 2 -> starts gen 3 cleanly!
    desk.works("SignalWork");
    let key3 = pump_and_start_child(&mut desk).expect("gen 3 starts cleanly only after gen 2 SignalWork finishes");
    assert_ne!(key2, key3);
    assert!(desk.there.0.borrow().holder.running().contains(&key3));
}

#[test]
fn r2_6_stop_all_mixed_idle_and_running_enrolls_full_batch_within_12s_budget() {
    use crate::engine::ends::Ending;
    use deckhand_protocol::command::desk::Quit;

    let (mut desk, mut window) = a_desk();
    desk.attaches();

    // Service A sorts FIRST alphabetically and is IDLE (Stopped).
    let idle_spec = "name = \"Aaa Idle\"\nargv = [\"/bin/cat\"]\nstart = \"manual\"\n";
    let _idle_id = save(&mut desk, &mut window, idle_spec, None, None).unwrap().service;

    // Service B sorts SECOND and is RUNNING with an inaccessible/unverifiable OS state (`uncertain`)!
    let busy_spec = "name = \"Zzz Busy\"\nargv = [\"/bin/cat\"]\nstart = \"deckhand\"\n";
    let busy_id = save(&mut desk, &mut window, busy_spec, None, None).unwrap().service;
    let busy_lock = lock_str(&desk, "zzz-busy");
    let _key = pump_and_start_child(&mut desk).unwrap();
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &busy_id).status, ServiceStatus::Running);
    desk.there.0.borrow_mut().services.uncertain.insert(busy_lock);

    // Send real `Quit { stop_sessions: Some(true) }`: idle first service MUST NOT clear StopAll deadline!
    let req = window.request(Quit { stop_sessions: Some(true), unsaved: None });
    let qid = req.id;
    desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(req));
    pump(&mut desk);

    assert!(desk.core.ending().is_none(), "Quit must wait for busy second service");
    assert!(is_stopping(desk.model()), "StopAll must keep busy second service enrolled");
    assert!(desk.model()[Services].stop_all_deadline.get(&()).is_some(), "idle first service must NOT clear StopAll 12s deadline");

    // Advance 10 s (KILL fires) + 2 s (exact 12 s bound — NOT 15 s fallback!).
    desk.later(Duration::from_secs(10));
    pump(&mut desk);
    assert!(desk.core.ending().is_none(), "still within 12s budget at 10s");
    desk.later(Duration::from_secs(2));
    pump(&mut desk);
    assert!(!is_stopping(desk.model()), "StopAll must finish at exact 12s deadline for mixed idle+running batch");
    assert_eq!(desk.core.ending(), Some(Ending::StopAll), "Quit must complete at 12s, not wait for 15s fallback");
    super::extract_answer::<Quit>(qid, desk.reads(window.link)).expect("Quit answered").expect("Quit succeeded");
}

#[test]
fn r2_8_waiting_manual_start_survives_core_crash_before_holder_attach() {
    let (mut desk, mut window) = a_desk();
    // Holder NOT attached yet!
    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let r = send(&mut desk, &mut window, ServiceStart { service: id.clone() }).unwrap();
    assert_eq!(r.status, ServiceStatus::Waiting);

    // Core crashes BEFORE holder ever attaches!
    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window2 = desk.window();
    let key = pump_and_start_child(&mut desk).expect("accepted Waiting manual start MUST survive core crash and start on attach");
    assert!(desk.there.0.borrow().holder.running().contains(&key));
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Running);
}

#[test]
fn r2_9_programs_queue_full_retains_cleanup_obligation_for_restart_never() {
    use crate::engine::{
        Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        on,
    };
    use deckhand_protocol::command::desk::Done;

    #[derive(Debug, Clone, PartialEq)]
    struct HoldProg(u32);
    impl Work for HoldProg {
        type Made = ();
        const POOL: Pool = Pool::Programs;
        const EFFECT: Effect = Effect::Looks;
        const AT_MOST: Duration = Duration::from_secs(30);
        fn work(self, _: &mut dyn Outside) -> Result<(), deckhand_protocol::error::Refusal> {
            Ok(())
        }
    }
    #[derive(Debug, Clone, PartialEq)]
    struct AfterHoldProg(u32);
    impl Step for AfterHoldProg {
        type Came = ();
        type Reply = Done;
        fn go_on(self, _: &mut crate::engine::Cx<'_>, _: Result<(), deckhand_protocol::error::Refusal>) -> crate::engine::Outcome<Done> {
            Ok(Done {}.into())
        }
    }
    impl Unasked for AfterHoldProg {}

    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let spec = "name = \"OneShot\"\nargv = [\"/bin/cat\"]\nrestart = \"never\"\nstart = \"manual\"\n";
    let id = save(&mut desk, &mut window, spec, None, None).unwrap().service;
    let slug = desk.model()[Services].services.get(&id).unwrap().slug.clone();
    let lock = lock_str(&desk, &slug);
    let key = start_service_up(&mut desk, &mut window, &id);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    let orphan = SyntheticProcess { id: ProcessId { pid: 7201, started: 1 }, group: 7201, holds_lock_fd: true, ignores_term: false, stranger: false, name: "orphan".into() };
    desk.there.0.borrow_mut().services.witnesses.insert(orphan.id, key);
    desk.there.0.borrow_mut().services.locks.insert(lock.clone(), SyntheticServiceLock { processes: vec![orphan], external_lock_holder: None });

    // Fill Pool::Programs completely (4 running + 32 queued = 36) so cleanup receives QueueFull!
    desk.does(|cx| {
        for i in 0..36_u32 {
            cx.begin(on::work(HoldProg(i)), AfterHoldProg(i)).unwrap();
        }
    });
    // Leader exits cleanly with restart=never while Pool::Programs is full!
    desk.holder(|h| vec![h.ends(key, Some(0))]);
    // Drain the filler HoldProg jobs.
    for _ in 0..40 {
        if desk.is_at_work("HoldProg") {
            desk.works("HoldProg");
        } else {
            break;
        }
    }
    // Advance 1 s and pump: retained cleanup obligation MUST fire, kill the orphan, and clear lock!
    desk.later(Duration::from_secs(1));
    pump(&mut desk);
    assert!(desk.there.0.borrow().services.locks[&lock].processes.is_empty(), "retained cleanup obligation for restart=never MUST kill surviving fd-100 child after QueueFull recovery");
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopped);
}

// ---- S2 post-pivot bounded correction regressions (paired #3, #6 late-PID batch bounds, #8 Preparing crash, #9 non-W2-B obligation)

#[test]
fn s2_3_paired_unrelated_exclusive_reacquirer_zero_signals_and_stays_away() {
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    let lock = lock_str(&desk, "daemon");
    let key1 = pump_and_start_child(&mut desk).expect("start=deckhand launches");
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

    // Paired independent-oracle history A (stranger / unrelated exclusive reacquirer):
    // Leader exits cleanly, and an UNRELATED process (`stranger: true`) acquires `LOCK_EX` on the
    // reusable `run.lock` at fd 100 — identical observable lock state to a detached inheritor!
    let reacquirer = SyntheticProcess { id: ProcessId { pid: 8101, started: 10 }, group: 8101, holds_lock_fd: true, ignores_term: false, stranger: true, name: "unrelated-reacquirer".into() };
    desk.there.0.borrow_mut().services.witnesses.insert(reacquirer.id, ChildKey::new(99).unwrap());
    desk.there.0.borrow_mut().services.locks.insert(lock.clone(), SyntheticServiceLock { processes: vec![reacquirer], external_lock_holder: None });

    let signals_before = desk.there.0.borrow().services.signals.len();
    desk.holder(|h| vec![h.ends(key1, Some(0))]);
    pump(&mut desk);
    desk.later(Duration::from_secs(15));
    pump(&mut desk);

    // Stranger MUST receive ZERO signals, MUST stay alive, service MUST stay durably `Away`, and ZERO replacement may spawn!
    assert_eq!(desk.there.0.borrow().services.signals.len(), signals_before, "unrelated exclusive fd-100 reacquirer MUST receive ZERO signals");
    assert!(desk.there.0.borrow().services.locks[&lock].processes.iter().any(|p| p.id.pid == 8101), "unrelated exclusive reacquirer must remain alive");
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Away, "ambiguous unverified lock holder must stay Away");
    assert!(desk.there.0.borrow().holder.running().is_empty(), "must NEVER spawn a replacement while lock is fenced");
}

#[test]
fn s2_3_paired_detached_inheritor_stops_before_replacement() {
    // Paired independent-oracle history B (genuine detached inheritor):
    // Identical observable lock state to history A (`holds_lock_fd: true`, `group != leader.pid`),
    // EXCEPT the independent oracle knows this process is a genuine detached inheritor (`stranger: false`).
    // The witness, not the oracle flag, grants permission:
    // genuine detached inheritor must eventually be stopped before replacement starts.
    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    let lock = lock_str(&desk, "daemon");
    let key1 = pump_and_start_child(&mut desk).expect("start=deckhand launches");
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Running);

    let inheritor = SyntheticProcess { id: ProcessId { pid: 8102, started: 10 }, group: 8102, holds_lock_fd: true, ignores_term: false, stranger: false, name: "detached-inheritor".into() };
    desk.there.0.borrow_mut().services.witnesses.insert(inheritor.id, key1);
    desk.there.0.borrow_mut().services.locks.insert(lock.clone(), SyntheticServiceLock { processes: vec![inheritor], external_lock_holder: None });

    send(&mut desk, &mut window, ServiceRestart { service: id.clone() }).unwrap();
    end_if_running(&mut desk, key1, Some(0));
    pump(&mut desk);
    desk.later(Duration::from_secs(12));
    let key2 = pump_and_start_child(&mut desk);

    assert!(desk.there.0.borrow().services.locks[&lock].processes.is_empty(), "genuine detached inheritor must eventually stop before replacement (requires W2-B generation witness)");
    let key2 = key2.expect("replacement must start once genuine detached inheritor is stopped (requires W2-B generation witness)");
    assert_ne!(key1, key2);
}

#[test]
fn s2_6_stop_all_late_pid_at_3s_escalates_at_10s_and_completes_by_12s() {
    use crate::engine::ends::Ending;
    use deckhand_protocol::command::desk::Quit;

    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    // Submit child to holder WITHOUT delivering `Runs` yet (`Submitted`, `leader == None`).
    pump(&mut desk);
    let key = desk.model()[Services].lives.get(&id).unwrap().child.expect("child submitted");
    assert!(desk.model()[Services].lives.get(&id).unwrap().leader.is_none());

    // Start StopAll batch at T0 (grace escalation MUST fire at T0+10s, completion by T0+12s).
    let req = window.request(Quit { stop_sessions: Some(true), unsaved: None });
    let qid = req.id;
    desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(req));
    pump(&mut desk);
    assert!(is_stopping(desk.model()));
    assert!(desk.core.ending().is_none());

    // At T0 + 3s: holder delivers `Runs` for a TERM-ignoring leader!
    desk.later(Duration::from_secs(3));
    desk.holder(|h| {
        let _ = h.reads_all();
        h.begins(key);
        let msg = h.says(key);
        vec![msg]
    });
    let leader = desk.model()[Services].lives.get(&id).unwrap().leader.expect("leader delivered at +3s");
    desk.there.0.borrow_mut().services.ignores_term.insert(leader);
    pump(&mut desk);

    // SIGTERM sent at +3s, ignored by leader; NO SIGKILL yet!
    assert!(desk.there.0.borrow().services.signals.iter().any(|(_, pid, sig)| *pid == leader.pid && *sig == ServiceSignal::Term), "SIGTERM must be sent when late PID arrives at +3s");
    assert!(!desk.there.0.borrow().services.signals.iter().any(|(_, pid, sig)| *pid == leader.pid && *sig == ServiceSignal::Kill), "SIGKILL must not fire before +10s");

    // At T0 + 9s: still Stopping, still NO SIGKILL.
    desk.later(Duration::from_secs(6));
    pump(&mut desk);
    assert!(desk.core.ending().is_none());
    assert!(!desk.there.0.borrow().services.signals.iter().any(|(_, pid, sig)| *pid == leader.pid && *sig == ServiceSignal::Kill), "SIGKILL must wait until original batch +10s");

    // At T0 + 10s (NOT +13s!): batch's original +10s deadline fires SIGKILL, kills the TERM-ignoring leader, and completes Quit!
    desk.later(Duration::from_secs(1));
    pump(&mut desk);
    assert!(
        desk.there.0.borrow().services.signals.iter().any(|(_, pid, sig)| *pid == leader.pid && *sig == ServiceSignal::Kill),
        "late PID at +3s MUST still escalate to SIGKILL at original batch +10s (NOT +13s)"
    );
    assert!(desk.there.0.borrow().holder.running().is_empty(), "TERM-ignoring leader must be killed at +10s");
    assert!(!is_stopping(desk.model()), "StopAll must complete before +12s once leader is killed at +10s");
    assert_eq!(desk.core.ending(), Some(Ending::StopAll), "Quit must complete cleanly with Ending::StopAll by +12s");
    super::extract_answer::<Quit>(qid, desk.reads(window.link)).expect("Quit answered").expect("Quit succeeded");
}

#[test]
fn s2_6_stop_all_late_pid_at_11s_kills_immediately_and_completes_once_by_12s() {
    use crate::engine::ends::Ending;
    use deckhand_protocol::command::desk::Quit;

    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let id = save(&mut desk, &mut window, DECKHAND_SPEC, None, None).unwrap().service;
    pump(&mut desk);
    let key = desk.model()[Services].lives.get(&id).unwrap().child.expect("child submitted");
    assert!(desk.model()[Services].lives.get(&id).unwrap().leader.is_none());

    // Start StopAll batch at T0.
    let req = window.request(Quit { stop_sessions: Some(true), unsaved: None });
    let qid = req.id;
    desk.says(&window, &deckhand_protocol::message::ClientMessage::Command(req));
    pump(&mut desk);
    assert!(is_stopping(desk.model()));
    assert!(desk.core.ending().is_none());

    // Advance to T0 + 10s: leader STILL unknown -> zero signals sent, still waiting within 12s budget.
    desk.later(Duration::from_secs(10));
    pump(&mut desk);
    assert!(desk.there.0.borrow().services.signals.is_empty(), "must never signal unidentified Submitted child");
    assert!(desk.core.ending().is_none());

    // At T0 + 11s: holder delivers `Runs` for a TERM-ignoring leader!
    // Because original +10s escalation has ALREADY passed, SIGKILL MUST fire IMMEDIATELY at +11s!
    desk.later(Duration::from_secs(1));
    desk.holder(|h| {
        let _ = h.reads_all();
        h.begins(key);
        let msg = h.says(key);
        vec![msg]
    });
    let leader = desk.model()[Services].lives.get(&id).unwrap().leader.expect("leader delivered at +11s");
    desk.there.0.borrow_mut().services.ignores_term.insert(leader);
    pump(&mut desk);

    assert!(
        desk.there.0.borrow().services.signals.iter().any(|(_, pid, sig)| *pid == leader.pid && *sig == ServiceSignal::Kill),
        "late PID delivered at +11s (past +10s escalation) MUST trigger immediate SIGKILL"
    );
    assert!(desk.there.0.borrow().holder.running().is_empty(), "TERM-ignoring leader must be killed immediately at +11s");
    assert!(!is_stopping(desk.model()), "StopAll must complete by +12s");
    assert_eq!(desk.core.ending(), Some(Ending::StopAll), "Quit must complete cleanly by +12s");
    super::extract_answer::<Quit>(qid, desk.reads(window.link)).expect("Quit answered").expect("Quit succeeded");

    // Advancing past +12s MUST NOT trigger a second completion or extra signals!
    let sigs_after = desk.there.0.borrow().services.signals.len();
    desk.later(Duration::from_secs(5));
    pump(&mut desk);
    assert_eq!(desk.there.0.borrow().services.signals.len(), sigs_after, "no further signals after single StopAll completion");
    assert!(desk.reads(window.link).is_empty(), "no duplicate Quit completion after +12s");
}

#[test]
fn s2_8_manual_start_survives_crash_before_attach_and_second_crash_in_preparing_with_one_submission() {
    let (mut desk, mut window) = a_desk();
    // Holder NOT attached yet!
    let id = save(&mut desk, &mut window, NO_PROBE_SPEC, None, None).unwrap().service;
    let r = send(&mut desk, &mut window, ServiceStart { service: id.clone() }).unwrap();
    assert_eq!(r.status, ServiceStatus::Waiting);

    // Crash #1: before holder attaches.
    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    // Holder attaches -> service enters `Preparing` (`PreSpawnWork` queued, NOT yet submitted to holder!).
    desk.attaches();
    assert!(desk.is_at_work("PreSpawnWork"), "attaching must begin PreSpawnWork (Preparing)");
    assert!(desk.there.0.borrow().holder.starting().is_empty(), "must not have submitted to holder yet");
    assert!(desk.there.0.borrow().holder.ran.is_empty(), "zero submissions before Crash #2");

    // Crash #2: while in `Preparing` (AFTER attach, BEFORE `launch::start` submission!).
    desk.restart(Ends::Killed);
    set_env(&mut desk, &[("HOME", HOME), ("PATH", "/usr/bin:/bin"), ("SHELL", "/bin/zsh")]);
    desk.attaches();
    let mut window2 = desk.window();
    let key = pump_and_start_child(&mut desk).expect("manual Start MUST survive second crash during Preparing and submit once on re-attach");
    assert_eq!(desk.there.0.borrow().holder.ran.len(), 1, "must result in EXACTLY ONE submission");
    assert_eq!(desk.there.0.borrow().holder.running(), vec![key]);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);
    assert_eq!(row(&mut desk, &mut window2, &id).status, ServiceStatus::Running);
}

#[test]
fn s2_9_programs_queue_full_retains_inspect_and_retire_for_restart_never() {
    use crate::engine::{
        Step, Unasked,
        io::{Effect, Outside, Pool, Work},
        on,
    };
    use deckhand_protocol::command::desk::Done;

    #[derive(Debug, Clone, PartialEq)]
    struct HoldProg2(u32);
    impl Work for HoldProg2 {
        type Made = ();
        const POOL: Pool = Pool::Programs;
        const EFFECT: Effect = Effect::Looks;
        const AT_MOST: Duration = Duration::from_secs(30);
        fn work(self, _: &mut dyn Outside) -> Result<(), deckhand_protocol::error::Refusal> {
            Ok(())
        }
    }
    #[derive(Debug, Clone, PartialEq)]
    struct AfterHoldProg2(u32);
    impl Step for AfterHoldProg2 {
        type Came = ();
        type Reply = Done;
        fn go_on(self, _: &mut crate::engine::Cx<'_>, _: Result<(), deckhand_protocol::error::Refusal>) -> crate::engine::Outcome<Done> {
            Ok(Done {}.into())
        }
    }
    impl Unasked for AfterHoldProg2 {}

    let (mut desk, mut window) = a_desk();
    desk.attaches();

    let spec = "name = \"OneShotClean\"\nargv = [\"/bin/cat\"]\nrestart = \"never\"\nstart = \"manual\"\n";
    let id = save(&mut desk, &mut window, spec, None, None).unwrap().service;
    let key = start_service_up(&mut desk, &mut window, &id);
    desk.later(Duration::from_secs(3));
    pump(&mut desk);

    // Fill Pool::Programs completely (8 running + 64 queued = 72) so post-exit cleanup receives QueueFull!
    desk.does(|cx| {
        for i in 0..72_u32 {
            cx.begin(on::work(HoldProg2(i)), AfterHoldProg2(i)).unwrap();
        }
        assert!(cx.begin(on::work(HoldProg2(999)), AfterHoldProg2(999)).is_err(), "Pool::Programs must be full");
    });
    desk.holder(|h| vec![h.ends(key, Some(0))]);
    // Service is still Draining (NOT yet retired!) because QueueFull blocked inspection/cleanup.
    assert!(matches!(desk.model()[Services].runtime.get(&id).unwrap().machine.slot, crate::services::GenerationSlot::Draining { .. }));
    assert!(desk.model()[Services].runtime.get(&id).unwrap().control_retry_at.is_some());

    // Drain filler jobs, advance 1 s, and pump -> retained obligation MUST fire and retire Draining -> Vacant cleanly!
    for _ in 0..80 {
        if desk.is_at_work("HoldProg2") {
            desk.works("HoldProg2");
        } else {
            break;
        }
    }
    desk.later(Duration::from_secs(1));
    pump(&mut desk);
    assert!(
        matches!(desk.model()[Services].runtime.get(&id).unwrap().machine.slot, crate::services::GenerationSlot::Vacant),
        "retained cleanup obligation for restart=never must retire Draining -> Vacant after QueueFull"
    );
    assert_eq!(row(&mut desk, &mut window, &id).status, ServiceStatus::Stopped);
}

fn send_without_pumping<C: deckhand_protocol::command::CommandArgs + Into<deckhand_protocol::command::Command>>(
    desk: &mut Desk,
    who: &mut Someone,
    cmd: C,
) -> Result<C::Reply, deckhand_protocol::error::Refusal> {
    let req = who.request(cmd);
    let id = req.id;
    desk.says(who, &deckhand_protocol::message::ClientMessage::Command(req));
    super::extract_answer::<C>(id, desk.reads(who.link)).unwrap_or_else(|| panic!("no immediate answer for {id:?}"))
}
