//! The original stays at a private, unique place until a checked restore or an irreversible purge commits.
use super::*;
use crate::engine::Warning;
use deckhand_protocol::{
    command::library::{AdoptionRow, AdoptionsReply, LibraryAdoptionPurge, LibraryAdoptionRestore, LibraryAdoptions, LinkRow},
    text::{HarnessId, Wall},
};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(super) struct Link {
    pub at: Place,
    pub target: String,
}
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(in crate::library) struct Backup {
    item: ledger::Item,
    kind: LedgerKind,
    source: Place,
    to: Place,
    identity: Id,
    image: Image,
    copy: Image,
    links: Vec<Link>,
    harness: Option<HarnessId>,
    account: Option<Line>,
    at: Wall,
    change: Option<ChangeId>,
    restored: Option<Wall>,
    purged: bool,
}
#[derive(Clone, Debug, PartialEq)]
pub(in crate::library) enum Receipt {
    Install { batch: bool, first: Option<ChangeId>, item: ledger::Item, backup: Option<(AdoptionId, Box<Backup>)>, skill: Option<(SkillId, Option<Trusted>)> },
    Finish { backup: AdoptionId, purge: bool },
}
fn storage(model: &Model, id: &AdoptionId) -> Place {
    model.engine.data().inside(&format!("v2/adoptions/{id}")).expect("a short backup id")
}
impl plan::Ready {
    pub(super) fn install(&self, cx: &mut Cx<'_>, row: &mut AdoptRow, request: &Request, item: ledger::Item, batch: bool, first: Option<ChangeId>) -> Result<(Change, Receipt), Refusal> {
        let kind = if request.skills() { LedgerKind::Skill } else { LedgerKind::Prompt };
        let copy = self.copy();
        let image = Image::of_new(&copy);
        let mut parts = vec![Part::Direct { at: self.to.clone(), was: Image::Nothing, to: Some(copy) }];
        let at = cx.now().wall;
        let backup = if request.archive() {
            let id: AdoptionId = format!("adopt_{}", cx.nonce()).parse().expect("a backup id");
            if cx.model[Library].adoptions.find(&id).is_some() {
                return Err(stale());
            }
            for link in &self.links {
                parts.push(Part::Direct { at: link.at.clone(), was: Image::Link(Image::of_text(link.target.as_bytes()).hash()), to: None });
            }
            parts.push(Part::DirectMove { item: Item { at: self.source.clone(), is: self.thing.clone() }, to: storage(cx.model, &id), image: self.image });
            row.backup = Some(id.clone());
            Some((
                id,
                Box::new(Backup {
                    item: item.clone(),
                    kind,
                    source: self.source.clone(),
                    to: self.to.clone(),
                    identity: self.thing.id,
                    image: self.image,
                    copy: image,
                    links: self.links.clone(),
                    harness: row.harness.clone(),
                    account: row.account.clone(),
                    at,
                    change: None,
                    restored: None,
                    purged: false,
                }),
            ))
        } else {
            None
        };
        let skill = if request.skills() {
            let trusted = self.assets.as_ref().map(|set| Trusted { hash: set.hash, count: set.count, bytes: set.bytes, at });
            Some((row.name.as_str().parse().map_err(|_| stale())?, trusted))
        } else {
            None
        };
        let change = Change { kind, action: Line::cleaned("adopted"), summary: None, why: None, parts, is_kept: true };
        Ok((change, Receipt::Install { batch, first, item, backup, skill }))
    }
}
/// A failed change never publishes `Changed`. Retire those receipts before reserving the next one.
pub(super) fn remember(cx: &mut Cx<'_>, receipt: Receipt) {
    let pending = ledger::pending_changes(cx.model).collect::<std::collections::BTreeSet<_>>();
    let id = ledger::pending_change(cx).expect("a library request");
    let receipts = &mut cx.model[Library].receipts;
    receipts.remove_each(|id, _| !pending.contains(id));
    assert!(receipts.insert(id, receipt).is_none());
}
pub(in crate::library) fn check(model: &Model) {
    for (_, backup) in model[Library].adoptions.iter() {
        assert!(backup.change.is_some() && !(backup.purged && backup.restored.is_some()));
        assert!(backup.source != backup.to && backup.links.len() <= 62);
    }
}
/// The user's request can disappear while a change is away. The ledger's commit, not the command's reply, owns this receipt.
pub(in crate::library) fn hear(cx: &mut Cx<'_>, news: &ledger::News) {
    let now = cx.now().wall;
    match news {
        ledger::News::Changed(change) => match cx.model[Library].receipts.remove(change) {
            Some(Receipt::Install { batch, first, item, backup, skill }) => {
                if batch {
                    ledger::join_batch(cx, first.unwrap_or(*change), *change, item);
                }
                if let Some((id, mut record)) = backup {
                    record.change = Some(*change);
                    cx.model[Library].adoptions.insert(id, *record);
                }
                if let Some((id, trust)) = skill {
                    skill::clear_metadata(cx, &id);
                    if let Some(trust) = trust {
                        cx.model[Library].skill_trust.insert(id, trust);
                    }
                }
            }
            Some(Receipt::Finish { backup, purge }) => {
                let row = cx.model[Library].adoptions.change(&backup).expect("the change holds it");
                row.change = Some(*change);
                row.purged = purge;
                row.restored = (!purge).then_some(now);
            }
            None => {}
        },
        ledger::News::Undone { change, by: Some(by) } => {
            let id = cx.model[Library].adoptions.iter().find(|(_, row)| row.change == Some(*change) && !row.purged).map(|(id, _)| id.clone());
            if let Some(row) = id.and_then(|id| cx.model[Library].adoptions.change(&id)) {
                row.change = Some(*by);
                row.restored = row.restored.is_none().then_some(now);
            }
        }
        _ => {}
    }
}
fn get<'a>(model: &'a Model, id: &AdoptionId) -> Result<&'a Backup, Refusal> {
    model[Library].adoptions.get(id).filter(|it| !it.purged && it.restored.is_none()).ok_or_else(|| Refusal::new(ErrorCode::NotFound, "There is no such backup to restore or purge."))
}
impl Handle<Library> for LibraryAdoptions {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AdoptionsReply> {
        let see = cx.see();
        let mut backups = vec![];
        for (id, it) in cx.model[Library].adoptions.iter() {
            if it.purged || !skill::is_user_or_core(cx.caller) && !skill::is_local_atlas(cx.model, cx.caller) {
                continue;
            }
            let links = it.links.iter().filter_map(|link| Some(LinkRow { link: see.host(&link.at)?, to: see.host(&it.source)? })).collect();
            backups.push(AdoptionRow {
                backup: id.clone(),
                name: Line::cleaned(it.source.name()),
                kind: Line::cleaned(if it.kind == LedgerKind::Skill { "skill" } else { "agent_profile" }),
                at: it.at,
                archived: it.restored.is_none(),
                source: see.host(&it.source),
                to: see.host(&it.to),
                harness: it.harness.clone(),
                account: it.account.clone(),
                restored: it.restored,
                links: Some(links),
            });
        }
        backups.sort_by_key(|it| std::cmp::Reverse(it.at));
        Ok(AdoptionsReply { backups }.into())
    }
}
macro_rules! handles {
    ($command:ident,$purge:expr,$remove:expr) => {
        impl Handle<Library> for $command {
            fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
                let item = cx.model[Library].adoptions.get(&self.backup).map(|it| it.item.clone());
                Ok(grant(cx, item))
            }
            fn warns(&self, _: &Cx<'_>) -> Option<Warning> {
                $purge.then(|| Warning::new(&self.backup, format!("Delete backup {} permanently? This can't be undone.", self.backup)))
            }
            fn propose(self, cx: &mut Cx<'_>) -> Outcome<Done> {
                get(cx.model, &self.backup)?;
                let target = Some(Words::new(&self.backup.to_string()));
                ledger::propose(cx, proposal(self.into(), OrAll::ALL, target))?;
                Ok(Done {}.into())
            }
            fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
                let record = get(cx.model, &self.backup)?.clone();
                let kept = storage(cx.model, &self.backup);
                if ledger::is_open(cx.model, &kept) {
                    return Err(busy());
                }
                let work = InspectBackup { record, kept, purge: $purge, remove: $remove(&self) };
                cx.wait(on::work(work.clone()), Looked { backup: self.backup, work })
            }
        }
    };
}
handles!(LibraryAdoptionRestore, false, |c: &LibraryAdoptionRestore| c.remove_copy == Some(true));
handles!(LibraryAdoptionPurge, true, |_: &LibraryAdoptionPurge| false);
#[derive(Debug, Clone, PartialEq)]
struct InspectBackup {
    record: Backup,
    kept: Place,
    purge: bool,
    remove: bool,
}
impl Work for InspectBackup {
    type Made = Change;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Change, Refusal> {
        let Self { record: it, kept, purge, remove } = self;
        let files = outside.files();
        let is = direct(files, &kept)?.filter(|is| is.id == it.identity).ok_or_else(stale)?;
        let mut parts = vec![];
        if purge {
            parts.push(Part::Direct { at: kept, was: it.image, to: None })
        } else {
            if direct(files, &it.source)?.is_some() {
                return Err(Refusal::new(ErrorCode::Conflict, "The original's place is occupied. Move it aside before restoring."));
            }
            parts.push(Part::DirectMove { item: Item { at: kept, is }, to: it.source, image: it.image });
            for link in it.links {
                parts.push(Part::Direct { at: link.at, was: Image::Nothing, to: Some(New::Link(Words::new(&link.target))) });
            }
            if remove {
                direct(files, &it.to)?;
                if it.kind == LedgerKind::Skill {
                    let (image, bytes) = ledger::look_folder_with_file(files, &it.to, "SKILL.md", 256 << 10)?;
                    let raw = std::str::from_utf8(&bytes).map_err(|_| stale())?;
                    if image != it.copy || head::is_locked(raw) || Head::read(raw, Of::Skill).is_err() {
                        return Err(stale());
                    }
                }
                parts.push(Part::Direct { at: it.to, was: it.copy, to: None });
            }
        }
        Ok(Change { kind: it.kind, action: Line::cleaned(if purge { "purged backup" } else { "restored backup" }), summary: None, why: None, parts, is_kept: !purge })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Looked {
    backup: AdoptionId,
    work: InspectBackup,
}
impl Step for Looked {
    type Came = Change;
    type Reply = Done;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Change, Refusal>) -> Outcome<Done> {
        if get(cx.model, &self.backup)? != &self.work.record {
            return Err(stale());
        }
        let on = ledger::change_item(cx, &self.work.record.item, came?)?;
        remember(cx, Receipt::Finish { backup: self.backup, purge: self.work.purge });
        cx.wait(on, Finished)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Finished;
impl Step for Finished {
    type Came = ChangeId;
    type Reply = Done;
    fn go_on(self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<Done> {
        came?;
        Ok(Done {}.into())
    }
}
