//! Window, core (while its terminals are alive), holder, then survivors. Never infer an exit from a free lock.

use std::io;
use std::path::Path;
use std::time::Duration;

use super::Places;
use super::backup::{self, Snapshot};
use super::locks::{self, LOCKS, Locks};
use super::look::{self, Identity, List, Process, Processes, Report, Role};
use super::read::{self, Not, V1};
use super::switch::{Phase, Record, Switch, fingerprint, selected};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Request {
    QuitWindow,
    StopUnit,
    Terminate,
    TerminateGroup,
}

/// A scoped process and clock backend. `signal` must address the verified process, never a bare name.
/// `current` returns None only for a proven exit, an error for uncertainty; the number is the group.
pub trait Control: Processes {
    fn current(&mut self, pid: i32) -> io::Result<Option<(Identity, i32)>>;
    fn signal(&mut self, process: &Identity, request: Request) -> io::Result<()>;
    fn wait(&mut self, process: &Identity, within: Duration) -> io::Result<()>;
    fn available(&self, data: &Path) -> io::Result<u64> {
        let space = rustix::fs::statvfs(data)?;
        Ok(space.f_bavail.saturating_mul(space.f_frsize))
    }
}

pub(super) fn gone(p: &Process, system: &mut impl Control) -> bool {
    match system.current(p.who.pid) {
        Ok(None) => true,
        Ok(Some((now, _))) => now.pid == p.who.pid && now.birth != 0 && now.birth != p.who.birth,
        Err(_) => false,
    }
}

fn writer(p: &Process) -> bool {
    p.conversation.is_some() || matches!(p.role, Role::HolderChild | Role::CoreChild | Role::KeeperChild | Role::Job(_))
}

fn end(p: &Process, system: &mut impl Control) -> io::Result<()> {
    let request = match p.role {
        Role::Window => Request::QuitWindow,
        Role::Core { unit: true } => Request::StopUnit,
        Role::Mod | Role::Service(_) => Request::TerminateGroup,
        Role::Other => return Err(io::Error::other("not a verified v1 process")),
        _ => Request::Terminate,
    };
    let Some((now, group)) = system.current(p.who.pid)? else { return Ok(()) };
    if now != p.who || now.user != system.user() || now.pid <= 1 || (request == Request::TerminateGroup && (group != now.pid || p.group != now.pid)) {
        return Err(io::Error::other("process identity or group changed; ask again"));
    }
    system.signal(&p.who, request)?;
    system.wait(&p.who, Duration::from_secs(5))?;
    if !gone(p, system) {
        return Err(io::Error::other(format!("still running: {}; wait or go back", p.who.pid)));
    }
    Ok(())
}

fn final_save(place: &Places, before: &List) -> io::Result<()> {
    let v1 = read::read(place);
    let mut after = List::default();
    look::describe(&v1, &mut after);
    if before.workspace_present && !after.workspace_present {
        return Err(io::Error::other("workspace.json missing or unreadable after shutdown; earlier copy kept"));
    }
    if let Some(name) = before.recoveries.difference(&after.recoveries).next() {
        return Err(io::Error::other(format!("missing recovery {name}; earlier copy kept")));
    }
    for (name, revision) in &before.intact_recoveries {
        if after.intact_recoveries.get(name).is_none_or(|now| now < revision) {
            return Err(io::Error::other(format!("damaged recovery {name}; earlier copy kept")));
        }
    }
    for session in &before.sessions {
        let shells = |s: &look::Session| s.tabs.iter().filter(|(t, _)| t.starts_with("shell:")).count();
        if !after.sessions.iter().any(|s| s.id == session.id && shells(s) >= shells(session)) {
            return Err(io::Error::other(format!("session {} missing from last save; earlier copy kept", session.id)));
        }
    }
    Ok(())
}

fn same_work(place: &Places, before: &List, system: &mut impl Control) -> io::Result<Vec<Process>> {
    let now = look::processes(place, &read::stores::read(&place.folders.data), system)?;
    if now.iter().any(|p| !before.processes.contains(p)) || !look::work_locks(&place.folders.data, system)?.is_subset(&before.busy) {
        return Err(io::Error::other("new work; ask again"));
    }
    Ok(now)
}

fn shutdown(places: &[Places; 2], record: &mut Record, locks: &mut Locks, system: &mut impl Control) -> io::Result<()> {
    let mut touched = false;
    let result = (|| -> io::Result<()> {
        let before = &record.consent.list;
        let place = selected(places, &record.consent)?;
        let order = |p: &Process| match p.role {
            Role::Window => 0,
            Role::Core { .. } => 1,
            Role::Holder | Role::Supervisor => 2,
            Role::HolderChild | Role::CoreChild | Role::KeeperChild => 3,
            Role::Job(_) | Role::Mod => 4,
            Role::Service(_) | Role::Other => 5,
        };
        for round in 0..3 {
            for step in 0..=5 {
                locks.verify(places)?;
                let now = same_work(place, before, system)?;
                if now.iter().any(|p| order(p) < step) {
                    return Err(io::Error::other("v1 restarted; ask again"));
                }
                for p in before.processes.iter().filter(|p| order(p) == step) {
                    if step >= 1 {
                        touched = true;
                    }
                    if step == 3 {
                        system.wait(&p.who, Duration::from_secs(3))?;
                    }
                    end(p, system)?;
                }
                if step == 1 {
                    touched = true;
                    locks.take(places, LOCKS[0])?;
                    final_save(place, before)?;
                } else if step == 2 {
                    locks.take(places, LOCKS[1])?;
                }
            }
            if same_work(place, before, system)?.is_empty()
                && look::work_locks(&place.folders.data, system)?.is_empty()
                && look::holders(&place.folders.run, system)?.is_empty()
                && before.processes.iter().all(|p| gone(p, system))
            {
                locks.verify(places)?;
                return final_save(place, before);
            }
            if round == 2 {
                return Err(io::Error::other("v1 still running after three checks; go back"));
            }
        }
        unreachable!()
    })();
    if result.is_err() && !touched {
        record.phase = Phase::Refused;
        let _ = record.save();
    }
    result
}

fn readable(v1: &V1, data: &Path) -> io::Result<()> {
    let ws = match &v1.workspace {
        Ok(w) => Some(&w.it),
        Err(Not::Missing) => None,
        _ => return Err(io::Error::other("workspace.json cannot be read; ask before switching")),
    };
    if let Ok(asides) = &v1.workspaces_aside {
        for aside in &asides.it {
            let newer = aside.written >= data.join("workspace.json").metadata().and_then(|m| m.modified()).ok();
            if newer || ws.is_none_or(|w| w.projects.len() <= 1 && w.sessions.is_empty()) {
                return Err(io::Error::other(format!("check {} before switching", aside.file.name)));
            }
        }
    }
    Ok(())
}

/// `agreed` is the exact previous check. A new generation never consumes an earlier answer.
pub fn stop<'a>(places: &'a [Places; 2], agreed: &Report, import_bytes: u64, system: &mut impl Control) -> io::Result<Switch<'a>> {
    let mut locks = Locks::serialize(places)?;
    if !agreed.has_v1 || look::check(places, system)? != *agreed {
        return Err(io::Error::other("list changed; ask again"));
    }
    let place = selected(places, agreed)?;
    let previous = Record::load(agreed)?;
    let active = locks::id(&agreed.data.join("v2"))?;
    if let Some(old) = &previous {
        if old.phase == Phase::Publishing {
            return Err(io::Error::other("finish pending publication first"));
        }
        // A window must have exited before we can stop the core. If that very
        // window is still open, the user could save or close work before agreeing again.
        let still_open = old.consent.list.processes.iter().any(|p| p.role == Role::Window && agreed.list.processes.contains(p));
        if old.phase == Phase::Started && !still_open {
            final_save(place, &old.consent.list)?;
        }
    }
    if previous.as_ref().and_then(|r| r.plan.as_ref().map(|p| p.after).or(r.previous)) != active {
        return Err(io::Error::other("unrecognized v2 store"));
    }
    let mut generation = previous.as_ref().map_or(0, |r| r.generation).checked_add(1).ok_or_else(|| io::Error::other("generation exhausted"))?;
    let v1 = read::read(place);
    readable(&v1, &agreed.data)?;
    let snapshot = Snapshot::of(place, &v1)?;
    snapshot.preflight(place, import_bytes, system.available(&agreed.data)?)?;
    while agreed.data.join(format!("backups/before-{generation}")).try_exists()? {
        generation = generation.checked_add(1).ok_or_else(|| io::Error::other("generation exhausted"))?;
    }
    snapshot.private(&agreed.data.join(format!("v2.kept-{generation}")))?;
    snapshot.private(&agreed.data.join(format!("v2.partial-{generation}")))?;
    let profile_generation = previous.as_ref().and_then(|r| r.profile_generation);
    let mut writers = previous.map_or_else(Vec::new, |r| r.writers);
    writers.retain(|p| !gone(p, system));
    for p in agreed.list.processes.iter().filter(|p| writer(p)) {
        if !writers.contains(p) {
            writers.push(p.clone());
        }
    }
    let before = snapshot.save(place, &format!("before-{generation}"), true)?;
    let mut record = Record {
        generation,
        phase: Phase::Started,
        consent: agreed.clone(),
        writers,
        fingerprint: fingerprint(&snapshot, &v1)?,
        previous: active,
        before,
        backup: None,
        plan: None,
        profile_generation,
    };
    if look::check(places, system)? != *agreed {
        return Err(io::Error::other("list changed; ask again"));
    }
    locks.verify(places)?;
    snapshot.verify_earlier()?;
    record.save()?;
    shutdown(places, &mut record, &mut locks, system)?;
    let v1 = read::read(place);
    readable(&v1, &agreed.data)?;
    let snapshot = Snapshot::of(place, &v1)?;
    v1.evidence.verify_against_backup(&snapshot)?;
    snapshot.preflight(place, import_bytes, system.available(&agreed.data)?)?;
    record.fingerprint = fingerprint(&snapshot, &v1)?;
    record.backup = Some(snapshot.save(place, &format!("v1-{generation}"), false)?);
    record.save()?;
    let root = agreed.data.canonicalize()?;
    v1.evidence.verify(&root)?;
    let ownership_digest = super::into::settings::ownership_digest(place, &v1, &[])?;
    let stage = root.join(format!("v2.partial-{generation}"));
    snapshot.private(&stage)?;
    backup::make(&stage)?;
    let stage_id = locks::id(&stage)?.ok_or_else(|| io::Error::other("stage disappeared"))?;
    Ok(Switch {
        places,
        locks,
        record,
        stage_id,
        import_bytes,
        ownership_digest: std::cell::RefCell::new(ownership_digest),
        staged_endpoints: std::cell::RefCell::new(Vec::new()),
        installed_db: std::cell::RefCell::new(None),
        stage_tainted: std::cell::Cell::new(false),
        v1,
    })
}
