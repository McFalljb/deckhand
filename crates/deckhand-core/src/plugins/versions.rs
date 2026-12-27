//! The one activation record. A source write nominates a version; only the verified copy can become current.
use super::{
    Plugins, bad, brakes, holds,
    package::{self, Package, Publish, Version},
    stale, store, worker,
};
use crate::{
    engine::{
        Cx, Handle, Outcome, Step,
        io::{Effect, Outside, Pool, Work, files::New},
        on,
    },
    ledger::{self, Image},
    model::place::{Place, Words},
    policy::{self, Policy},
};
use deckhand_protocol::{
    caller::Caller,
    command::{
        automation::{PluginApprove, PluginPropose, PluginReply, PluginRevert, PluginRevertReply, PluginState},
        library::{GrantAction, LedgerKind},
    },
    error::{ErrorCode, Refusal},
    id::{ChangeId, PluginId},
    plugin::PluginCapability as Cap,
    text::{Line, Sha256, Wall},
};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, fmt, time::Duration};

#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub(super) enum Hold {
    User,
    Blame,
    Brake,
    Damaged,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Approval {
    pub version: Version,
    by: Caller,
    source: Option<ChangeId>,
    at: Wall,
}
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(super) struct Record {
    pub approved: Option<Approval>,
    pub previous: Option<Approval>,
    pub waiting: Option<Version>,
    pub enabled: bool,
    pub agent: bool,
    pub hold: Option<Hold>,
    pub archived: bool,
    pub first: Wall,
    pub generation: u64,
    pub problem: Option<Line>,
    #[serde(default)]
    pub errors: u32,
    #[serde(default)]
    pub strikes: u32,
    #[serde(default)]
    pub last_error: Option<Line>,
    /// The most recent source change, never a choice about enabling it.
    source: Option<(ChangeId, Sha256)>,
    /// No restart inherits an earlier core's inspection of a copy.
    #[serde(skip)]
    pub verified: bool,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct Stamp(u64, Option<Sha256>, Option<Sha256>, bool);
impl Record {
    pub(super) fn new(first: Wall, agent: bool) -> Self {
        Self {
            errors: 0,
            strikes: 0,
            last_error: None,
            approved: None,
            previous: None,
            waiting: None,
            enabled: false,
            agent,
            hold: None,
            archived: false,
            first,
            generation: 0,
            problem: None,
            source: None,
            verified: false,
        }
    }
    pub(super) fn stamp(&self) -> Stamp {
        Stamp(self.generation, self.approved_hash(), self.waiting.as_ref().map(|v| v.hash), self.archived)
    }
    pub(super) fn approved_hash(&self) -> Option<Sha256> {
        self.approved.as_ref().map(|a| a.version.hash)
    }
    pub(super) fn eligible(&self) -> bool {
        self.enabled && self.approved.is_some() && self.hold.is_none() && !self.archived
    }
    pub(super) fn written(&self, hash: Sha256) -> bool {
        self.source.is_some_and(|(_, h)| h == hash)
            || self.approved.as_ref().is_some_and(|a| a.source.is_some() && a.version.hash == hash)
            || self.previous.as_ref().is_some_and(|a| a.source.is_some() && a.version.hash == hash)
    }
    fn base(&self) -> Option<Sha256> {
        self.waiting.as_ref().map(|v| v.hash).or_else(|| self.approved_hash())
    }
}
fn get<'a>(cx: &'a Cx<'_>, id: &PluginId) -> Result<&'a Record, Refusal> {
    cx.model[Plugins].records.get(id).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "Unknown plugin."))
}
fn reply(cx: &Cx<'_>, id: PluginId) -> Outcome<PluginReply> {
    let row = get(cx, &id)?.row(&id, cx.model[Plugins].settings()).ok_or_else(stale)?;
    Ok(PluginReply { plugin: id, package: row.package, state: row.state, why: row.asks_for.map(|_| Line::cleaned("Waiting for review.")), current: row.approved, grant: None, group: None }.into())
}
fn accepts(cx: &Cx<'_>, id: &PluginId, row: &Record) -> bool {
    let level = match cx.caller {
        Caller::Agent { agent, .. } => policy::rights_of(cx.model, agent).map(|rights| rights.level()),
        _ => None,
    };
    let Some(version) = &row.waiting else {
        return false;
    };
    let allows = |level| brakes::admits(level, row.approved.as_ref().map(|a| &a.version), version);
    let switches = cx.model[Plugins].settings();
    switches.on && !switches.paused && row.agent && row.hold.is_none() && level.is_some_and(allows) && allows(cx.model[Policy].everywhere().level) && brakes::room(cx.model, id)
}

impl Handle<Plugins> for PluginApprove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginReply> {
        let row = get(cx, &self.plugin)?;
        let from_source = Some(self.package) != row.approved_hash();
        if row.archived || (from_source && Some(self.package) != row.base()) {
            return Err(stale());
        }
        let job = Publish { data: cx.model.engine.data().clone(), id: self.plugin.clone(), hash: self.package, from_source };
        cx.wait(on::work(job), Promote { id: self.plugin, before: row.stamp(), explicit: true })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Promote {
    id: PluginId,
    before: Stamp,
    explicit: bool,
}
impl Step for Promote {
    type Came = Version;
    type Reply = PluginReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Version, Refusal>) -> Outcome<PluginReply> {
        let version = came?;
        let row = get(cx, &self.id)?;
        if row.stamp() != self.before || row.archived {
            return Err(stale());
        }
        if !self.explicit && !accepts(cx, &self.id, row) {
            return reply(cx, self.id);
        }
        if version.manifest.enabled && row.agent && !brakes::room(cx.model, &self.id) {
            return Err(Refusal::new(ErrorCode::Busy, "Disable an agent plugin before enabling another."));
        }
        let replacing = Some(version.hash) != row.approved_hash();
        if replacing && Some(version.hash) != row.base() {
            return Err(stale());
        }
        if replacing && let Some(from) = row.approved_hash() {
            store::snapshot(cx, &self.id, from)?;
        }
        if version.worker && version.manifest.enabled {
            worker::handoff(cx, &self.id);
        }
        holds::retire(cx, &self.id);
        let at = cx.now().wall;
        let row = cx.model[Plugins].records.change(&self.id).expect("checked");
        row.enabled = version.manifest.enabled;
        if !replacing && row.approved.as_ref().map(|a| &a.version) != Some(&version) {
            return Err(stale());
        }
        row.verified = true;
        row.hold = None;
        row.problem = None;
        if replacing {
            let source = row.source.filter(|(_, hash)| *hash == version.hash).map(|(id, _)| id);
            row.previous = row.approved.replace(Approval { version, source, by: cx.caller.clone(), at });
            row.waiting = None;
        }
        worker::approved(cx, &self.id);
        if self.explicit {
            ledger::chosen_for_good(cx, LedgerKind::Plugin, Line::cleaned("approved"), Line::cleaned(self.id.local.as_str()));
        }
        cx.lasts();
        reply(cx, self.id)
    }
}

/// Checking the entire proposed tree and the on-disk owner happens off the turn, including before the first scan.
#[derive(PartialEq)]
struct Inspect {
    id: PluginId,
    at: Place,
    files: BTreeMap<String, String>,
}
impl fmt::Debug for Inspect {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("Inspect").field(&self.id).finish()
    }
}
struct Edit {
    now: Option<Version>,
    was: Image,
    next: Version,
    folder: New,
}
impl Work for Inspect {
    type Made = Edit;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Edit, Refusal> {
        let proposed = Package::proposed(&self.id, self.files)?;
        let files = outside.files();
        let (now, was) = if package::exists(files, &self.at)? {
            let on_disk = package::read(files, &self.at, &self.id)?;
            (Some(on_disk.version.clone()), Image::of_new(&on_disk.new_folder(false)))
        } else {
            (None, Image::Nothing)
        };
        Ok(Edit { now, was, next: proposed.version.clone(), folder: proposed.new_folder(false) })
    }
}
impl Handle<Plugins> for PluginPropose {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginReply> {
        self.check().map_err(bad)?;
        let at = package::source(cx.model.engine.data(), &self.plugin)?;
        let before = cx.model[Plugins].records.get(&self.plugin).map(Record::stamp);
        let job = Inspect { id: self.plugin.clone(), at, files: self.files };
        cx.wait(on::work(job), Propose { id: self.plugin, before, base: self.instead_of, why: self.why })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Propose {
    id: PluginId,
    before: Option<Stamp>,
    base: Option<Sha256>,
    why: Option<Line>,
}

/// A grant can answer only for edits to the exact approved base, never the first worker or new execution powers.
fn within_grant(cx: &Cx<'_>, item: &ledger::Item, row: Option<&Record>, edit: &Edit, base: Option<Sha256>) -> bool {
    let Some(old) = row.and_then(|r| r.approved.as_ref()).map(|a| &a.version) else {
        return false;
    };
    let caps = &old.manifest.spec.capabilities;
    let next = &edit.next;
    let runs = |cap: &Cap| !matches!(cap, Cap::Display | Cap::ReadState | Cap::Focus);
    base == Some(old.hash)
        && edit.now.as_ref() == Some(old)
        && (old.worker || !next.worker)
        && next.manifest.spec.capabilities.iter().all(|c| caps.contains(c))
        && (!caps.iter().any(runs) || next.hash == old.hash)
        && ledger::covers(cx, item)
}
impl Step for Propose {
    type Came = Edit;
    type Reply = PluginReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Edit, Refusal>) -> Outcome<PluginReply> {
        let edit = came?;
        let row = cx.model[Plugins].records.find(&self.id).transpose().map_err(|_| stale())?;
        let current = edit.now.as_ref().map(|v| v.hash);
        if row.map(Record::stamp) != self.before {
            return Err(stale());
        }
        let agent = !cx.caller.is_user();
        let owned = row.is_some_and(|r| !r.agent) || edit.now.as_ref().is_some_and(|now| row.is_none_or(|r| !r.written(now.hash) && (!now.manifest.agent || r.base() != current)));
        if agent && owned {
            let item = ledger::Item::new(GrantAction::PluginSource, self.id.local.as_str())?;
            let why = if within_grant(cx, &item, row, &edit, self.base) { "Grant needs a library review." } else { "This package belongs to the user. Nothing was written." };
            return Ok(PluginReply { plugin: self.id, package: edit.next.hash, current, state: PluginState::WaitingForReview, why: Some(Line::cleaned(why)), grant: None, group: None }.into());
        }
        if self.base.is_some() && self.base != current {
            return Err(stale());
        }
        if current == Some(edit.next.hash) && row.is_some_and(|r| r.base() == current) {
            return reply(cx, self.id);
        }
        let at = package::source(cx.model.engine.data(), &self.id)?;
        let change = ledger::Change {
            kind: LedgerKind::Plugin,
            action: Line::cleaned("proposed"),
            summary: None,
            why: self.why.as_ref().map(|s| Words::new(s.as_str())),
            parts: vec![ledger::Part::Whole { at, was: edit.was, to: Some(edit.folder) }],
            is_kept: true,
        };
        let on = ledger::change(cx, change)?;
        cx.wait(on, Written { id: self.id, next: edit.next })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Written {
    id: PluginId,
    next: Version,
}
impl Step for Written {
    type Came = ChangeId;
    type Reply = PluginReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<PluginReply> {
        let change = came?;
        let id = self.id;
        brakes::apply(cx);
        let mut row = cx.model[Plugins].records.get(&id).cloned().unwrap_or_else(|| Record::new(cx.now().wall, !cx.caller.is_user()));
        let hash = self.next.hash;
        row.archived = false;
        row.agent &= !cx.caller.is_user();
        row.source = Some((change, hash));
        row.waiting = (Some(hash) != row.approved_hash()).then_some(self.next);
        let admit = accepts(cx, &id, &row);
        let before = row.stamp();
        cx.model[Plugins].records.insert(id.clone(), row);
        if !admit {
            return reply(cx, id);
        }
        let job = Publish { data: cx.model.engine.data().clone(), id: id.clone(), hash, from_source: true };
        cx.wait(on::work(job), Promote { id, before, explicit: false })
    }
}

impl Handle<Plugins> for PluginRevert {
    fn warns(&self, cx: &Cx<'_>) -> Option<crate::engine::Warning> {
        if self.restore_data != Some(true) {
            return None;
        }
        let row = get(cx, &self.plugin).ok()?;
        let data = cx.model[Plugins].data.get(&self.plugin)?;
        let previous = row.previous.as_ref()?.version.hash;
        Some(crate::engine::Warning::new(&(&self.plugin, row.approved_hash()?, previous, data.revision), "Replace the current plugin data with the previous version’s snapshot?"))
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PluginRevertReply> {
        let row = get(cx, &self.plugin)?;
        let Some(previous) = &row.previous else {
            let package = row.approved_hash().or_else(|| row.base()).ok_or_else(stale)?;
            holds::hold(cx, &self.plugin, Hold::User);
            return reverted(cx, self.plugin, package, false);
        };
        let restore = if self.restore_data == Some(true) {
            let data = cx.model[Plugins].data.get(&self.plugin).ok_or_else(stale)?;
            if data.saved.as_ref().map(|(v, _)| *v) != Some(previous.version.hash) {
                return Err(stale());
            }
            Some(data.revision)
        } else {
            None
        };
        let job = Publish { data: cx.model.engine.data().clone(), id: self.plugin.clone(), hash: previous.version.hash, from_source: false };
        cx.wait(on::work(job), Revert { id: self.plugin, before: row.stamp(), restore })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Revert {
    restore: Option<u64>,
    id: PluginId,
    before: Stamp,
}
impl Step for Revert {
    type Came = Version;
    type Reply = PluginRevertReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Version, Refusal>) -> Outcome<PluginRevertReply> {
        let previous = came?;
        let row = get(cx, &self.id)?;
        if self.before != row.stamp() || row.previous.as_ref().map(|a| &a.version) != Some(&previous) {
            return Err(stale());
        }
        if let Some(revision) = self.restore {
            let data = cx.model[Plugins].data.change(&self.id).ok_or_else(stale)?;
            let (version, values) = data.saved.take().ok_or_else(stale)?;
            if version != previous.hash || revision != data.revision {
                return Err(stale());
            }
            data.values = values;
            data.revision += 1;
        }
        reverted(cx, self.id, previous.hash, true)
    }
}
/// The activation pointer and (when present) its data snapshot change here together. Source files stay untouched.
fn reverted(cx: &mut Cx<'_>, plugin: PluginId, package: Sha256, went_back: bool) -> Outcome<PluginRevertReply> {
    let row = get(cx, &plugin)?;
    let source = match &row.approved {
        Some(a) => a.source,
        None => row.source.filter(|(_, hash)| *hash == package).map(|(id, _)| id),
    };
    if went_back {
        back(cx, &plugin);
    }
    let change = ledger::chosen_for_good(cx, LedgerKind::Plugin, Line::cleaned("reverted"), Line::cleaned(plugin.local.as_str()));
    if let Some(source) = source {
        ledger::set_aside(cx, source, change);
        brakes::apply(cx);
    }
    cx.lasts();
    Ok(PluginRevertReply { plugin, package, state: PluginState::Disabled, went_back }.into())
}
fn back(cx: &mut Cx<'_>, id: &PluginId) {
    if let Some(data) = cx.model[Plugins].data.change(id) {
        data.saved = None;
    }
    holds::hold(cx, id, Hold::User);
    let row = cx.model[Plugins].records.change(id).expect("known");
    if let Some(previous) = row.previous.take() {
        row.approved = Some(previous);
    }
    row.waiting = None;
    row.verified = false;
}
/// A source undo never lifts a hold, nor does an unrelated undo affect a run.
pub(super) fn undone(cx: &mut Cx<'_>, change: ChangeId) {
    let found = cx.model[Plugins].records.iter().find_map(|(id, row)| {
        let matches_source = row.source.filter(|(n, _)| *n == change).map(|(_, hash)| hash);
        let matches_approved = row.approved.as_ref().filter(|a| a.source == Some(change)).map(|a| a.version.hash);
        matches_source.or(matches_approved).map(|hash| (id.clone(), hash, matches_source.is_some(), matches_approved.is_some()))
    });
    let Some((id, hash, is_source, is_approved)) = found else {
        return;
    };
    let row = cx.model[Plugins].records.change(&id).expect("known");
    if is_source {
        row.source = None;
    }
    if is_approved || row.approved_hash() == Some(hash) {
        back(cx, &id);
    } else if row.base() == Some(hash) {
        row.waiting = None;
    }
}
