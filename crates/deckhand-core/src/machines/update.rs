//! A transfer belongs to one connection and request. Crossing the switch is irreversible:
//! only the peer's next authenticated version can settle it, not an archive acknowledgement.
use super::{ConnGen, Machines, PublicKey, UpdateProgress, current_gen, online, record_of, set_update_progress};
use crate::{
    engine::{Cx, Handle, Outcome},
    model::Model,
};
use deckhand_protocol::{
    command::desk::{Done, MachineUpdate},
    error::{ErrorCode, Refusal},
    id::{MachineId, RequestId},
    text::Line,
    view::MachineState,
};
use deckhand_release::Version;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArchiveUpdate {
    pub machine: MachineId,
    pub generation: ConnGen,
    pub request: RequestId,
    pub os: Line,
    pub arch: Line,
    pub running: Version,
    pub version: Version,
}
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Stage {
    Queued,
    Sending,
    Cancelling,
    Switching,
}
impl Stage {
    pub(super) fn label(self) -> Line {
        Line::cleaned(match self {
            Self::Queued => "Waiting to send update…",
            Self::Sending => "Sending signed update…",
            Self::Cancelling => "Cancelling update…",
            Self::Switching => "Waiting for the updated core…",
        })
    }
}

/// From the pinned update door's hello (no ordinary Welcome, commands or views).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UpdatePeer {
    pub key: PublicKey,
    pub version: Option<Version>,
    pub managed: bool,
    pub os: Line,
    pub arch: Line,
}
pub fn update_hello(cx: &mut Cx<'_>, machine: MachineId, generation: ConnGen, peer: UpdatePeer) -> Result<(), Refusal> {
    if super::outbound_peer(cx.model, machine).is_none_or(|r| r.public_key != peer.key) || !supported(&peer.os, &peer.arch) {
        return Err(super::not_paired());
    }
    let now = cx.now().mono;
    cx.model[Machines].links.change(&machine).ok_or_else(super::not_paired)?.update_only(generation, now)?;
    let record = cx.model[Machines].records.change(&machine).expect("pinned");
    record.version = peer.version.map(|v| Line::cleaned(&v.to_string()));
    record.os = peer.os;
    record.arch = peer.arch;
    record.managed = peer.managed;
    confirmed(cx, machine);
    Ok(())
}
pub(super) fn confirmed(cx: &mut Cx<'_>, machine: MachineId) {
    let Some(rec) = cx.model[Machines].records.change(&machine) else { return };
    if let Some(progress) = rec.update.take()
        && rec.version.as_ref() != Some(&progress.version)
    {
        cx.model[Machines].links.change(&machine).expect("welcome").problem = Some(Line::cleaned("The other machine did not confirm the requested update."));
    }
}
fn supported(os: &Line, arch: &Line) -> bool {
    matches!((os.as_str(), arch.as_str()), ("macos", "arm64" | "x86_64") | ("linux", "x86_64"))
}
fn generation(model: &Model, machine: MachineId) -> Result<ConnGen, Refusal> {
    if super::link_state(model, machine) == Some(MachineState::NeedsUpdate)
        && let Some(generation) = current_gen(model, machine)
    {
        return Ok(generation);
    }
    online(model, machine)
}
pub(super) fn versions(model: &Model, machine: MachineId) -> Option<(Version, Version)> {
    generation(model, machine).ok()?;
    let peer = record_of(model, machine)?;
    // Record metadata can survive a malformed welcome. It remains useful for display,
    // but is never a substitute for a complete, matching live hello.
    if let Some(hello) = &model[Machines].links.get(&machine)?.remote_core
        && (hello.os != peer.os || hello.arch != peer.arch || hello.version != peer.version || !hello.managed)
    {
        return None;
    }
    let running = peer.version.as_ref()?.as_str().parse().ok()?;
    let version = model.engine.setup().version.as_ref()?.as_str().parse().ok()?;
    (peer.managed && supported(&peer.os, &peer.arch) && running < version).then_some((running, version))
}
impl Handle<Machines> for MachineUpdate {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let machine = self.machine;
        let record = record_of(cx.model, machine).ok_or_else(super::not_paired)?;
        if self.cancel == Some(true) {
            match cx.model[Machines].updates.get(&machine).map(|(_, s)| *s) {
                Some(Stage::Queued) => {
                    cx.model[Machines].updates.remove(&machine);
                }
                Some(Stage::Sending | Stage::Cancelling) => cx.model[Machines].updates.change(&machine).expect("update").1 = Stage::Cancelling,
                _ => return Err(Refusal::new(ErrorCode::NotNow, "There is no update that can still be cancelled.")),
            }
            return Ok(Done {}.into());
        }
        let generation = generation(cx.model, machine)?;
        if cx.model[Machines].updates.get(&machine).is_some()
            || record.update.is_some()
            || matches!(cx.model[Machines].ssh.get(&machine), Some(super::SshStatus::Queued | super::SshStatus::Running(_)))
        {
            return Err(Refusal::new(ErrorCode::Busy, "This machine is already being updated or repaired."));
        }
        let (running, version) = versions(cx.model, machine).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "A managed, older release for a supported system is required."))?;
        let attempt = ArchiveUpdate { machine, generation, request: cx.request().expect("command"), os: record.os.clone(), arch: record.arch.clone(), running, version };
        cx.model[Machines].updates.insert(machine, (attempt, Stage::Queued));
        Ok(Done {}.into())
    }
}
/// The edge takes a committed job once. Fetch the release's signed archive, never pack the hub.
pub fn take_update(cx: &mut Cx<'_>) -> Option<ArchiveUpdate> {
    let job = cx.model[Machines].updates.iter().find(|(_, (_, s))| *s == Stage::Queued).map(|(_, (j, _))| j.clone())?;
    cx.model[Machines].updates.change(&job.machine).expect("queued").1 = Stage::Sending;
    Some(job)
}
/// Check before each send. False means stop only this attempt, then acknowledge with `update_stopped`.
pub fn update_current(model: &Model, job: &ArchiveUpdate) -> bool {
    model[Machines].updates.get(&job.machine).is_some_and(|(j, s)| j == job && *s == Stage::Sending)
        && generation(model, job.machine) == Ok(job.generation)
        && versions(model, job.machine) == Some((job.running, job.version))
}
/// Immediately before committing to the signed offer, after checking the door’s running release.
/// The receiver must recheck its own running version under the install lock too.
pub fn switch_update(cx: &mut Cx<'_>, job: &ArchiveUpdate, peer: &UpdatePeer) -> Result<(), Refusal> {
    if !update_current(cx.model, job)
        || peer.version != Some(job.running)
        || !peer.managed
        || peer.os != job.os
        || peer.arch != job.arch
        || record_of(cx.model, job.machine).is_none_or(|record| record.public_key != peer.key)
    {
        return Err(Refusal::new(ErrorCode::Stale, "The update or the running version changed."));
    }
    cx.model[Machines].updates.change(&job.machine).expect("current").1 = Stage::Switching;
    let version = Line::cleaned(&job.version.to_string());
    set_update_progress(cx, job.machine, Some(UpdateProgress { version, stage: Stage::Switching.label() }))
}
pub fn update_stopped(cx: &mut Cx<'_>, job: &ArchiveUpdate) -> bool {
    if !cx.model[Machines].updates.get(&job.machine).is_some_and(|(active, s)| active == job && *s != Stage::Switching) {
        return false;
    }
    cx.model[Machines].updates.remove(&job.machine);
    true
}
pub(super) fn cut(cx: &mut Cx<'_>, machine: MachineId) {
    cx.model[Machines].updates.remove(&machine);
}
pub(super) fn check(model: &Model) {
    for (machine, (job, stage)) in model[Machines].updates.iter() {
        assert_eq!(*machine, job.machine);
        assert_eq!(current_gen(model, *machine), Some(job.generation));
        assert!(job.version > job.running);
        let progress = record_of(model, *machine).unwrap().update.as_ref();
        assert_eq!(progress.is_some(), *stage == Stage::Switching);
        if let Some(progress) = progress {
            assert_eq!(progress.version.as_str(), job.version.to_string());
            assert_eq!(progress.stage, stage.label());
        }
    }
}
