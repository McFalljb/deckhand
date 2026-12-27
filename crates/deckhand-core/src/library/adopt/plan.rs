//! Inventory the harness roots, not paths supplied by the caller. Hash both the review and the exact bytes to be installed.
use super::*;
use crate::{
    engine::io::files::{Inside, Reach as Depth},
    memory,
};
use deckhand_protocol::{caller::Caller, number::Count};
use sha2::Digest;
use std::collections::{BTreeMap, BTreeSet};

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Inspect {
    pub request: Request,
    pub inventory: ledger::AdoptionInventory,
    folders: Folders,
    source: Option<Place>,
    destination: Place,
    data: Place,
    home: Place,
    scope: Option<Scope>,
    replacement: Option<Scope>,
}
impl Inspect {
    pub fn new(cx: &Cx<'_>, request: Request) -> Result<Self, Refusal> {
        let mut folders = cx.model[Library].folders.get(&()).cloned().ok_or_else(|| bad("Choose a main folder first."))?;
        if cx.see().is_elsewhere() {
            return Err(Refusal::new(ErrorCode::UserOnly, "Adoption requires a local caller."));
        }
        let (inventory, original) = if let Some((inventory, scope)) = ledger::adoption_review(cx)? {
            (inventory, Some(scope))
        } else if let Caller::Agent { agent, .. } = cx.caller
            && !skill::is_local_atlas(cx.model, cx.caller)
        {
            let (harness, account) = crate::activity::harness_of(cx.model, *agent).ok_or_else(stale)?;
            (ledger::AdoptionInventory::Account { harness, folder: account.map(|it| it.folder) }, None)
        } else {
            (ledger::AdoptionInventory::All, None)
        };
        if let ledger::AdoptionInventory::Account { harness, folder } = &inventory {
            folders.own.retain(|root| root.is_of(harness, folder.as_ref()));
            if folders.own.len() != 1 {
                return Err(stale());
            }
        }
        let mut replacement = None;
        let source = request.source(cx)?;
        if request.name().is_some_and(|n| !head::is_name(n) || source.is_none()) {
            return Err(bad("Choose a valid new name for one item only."));
        }
        let (destination, scope) = match &request {
            Request::Skill(c) => {
                if source.is_some() && c.except.is_some() || c.links_too == Some(true) && !request.archive() {
                    return Err(bad("Only a batch can have exceptions, and only archived originals can have links removed."));
                }
                skill::check_scope_caller(cx, &c.scope)?;
                let requested = ledger::canonicalize_scope(cx, c.scope.clone())?;
                let reviewed = original.as_ref().unwrap_or(&requested);
                if reviewed != &requested {
                    replacement = Some(Scope::from_command(cx, &requested, None)?);
                }
                (skill::skills_root(cx.model)?, Some(Scope::from_command(cx, reviewed, None)?))
            }
            Request::Profile(c) => {
                let dir = match &c.scope {
                    ProfileScope::Everywhere(_) => folders.instructions.as_ref().and_then(|it| it.inside("agents")),
                    ProfileScope::Project(p) => {
                        list::can_see_project(cx, p.project)?;
                        workspace::is_listed(cx.model, p.project)?;
                        workspace::folder_of(cx.model, p.project)?;
                        workspace::main_of(cx.model, p.project).and_then(|it| it.inside(".deckhand/agents"))
                    }
                };
                (dir.ok_or_else(|| bad("No profile folder here."))?, None)
            }
        };
        Ok(Self { request, inventory, replacement, folders, source, destination, data: cx.model.engine.data().clone(), home: skill::home_or_root(cx.model), scope })
    }
    fn owned(&self, at: &Place) -> bool {
        at.path().iter().any(|it| it.eq_ignore_ascii_case(".deckhand"))
            || [Some(&self.data), self.folders.skills.as_ref(), self.folders.instructions.as_ref()].into_iter().flatten().any(|base| base.way_to(at).is_some() || at.way_to(base).is_some())
    }
    fn inventory(&self, files: &mut dyn Files) -> Result<BTreeMap<Place, Source<'_>>, Refusal> {
        let mut all = BTreeMap::new();
        for own in &self.folders.own {
            let roots = if self.request.skills() { &own.skills } else { &own.profiles };
            for root in roots {
                if self.owned(root) {
                    if self.source.as_ref().is_some_and(|at| root.way_to(at).is_some()) {
                        return Err(bad("This is Deckhand's own folder."));
                    }
                    continue;
                }
                let found = files.at(root, Last::Itself)?;
                if found.real != *root || found.is.as_ref().is_some_and(|it| it.kind == Kind::Link) {
                    if self.source.as_ref().is_some_and(|at| root.way_to(at).is_some()) {
                        return Err(Refusal::new(ErrorCode::NoAccess, "Deckhand never adopts through a link."));
                    }
                    continue;
                }
                let Some(parent) = found.is else { continue };
                let list = files.list(root, &Depth { entries: 1024, depth: 0, enters: &|_| false })?;
                if list.item.at != *root || list.item.is.id != parent.id {
                    return Err(stale());
                }
                if list.inside != Inside::All {
                    return Err(too_large());
                }
                for entry in list.entries {
                    let at = entry.way.from(root).ok_or_else(|| bad("A source name cannot be read."))?;
                    if at.name().starts_with('.') || self.request.skills() && entry.is.kind == Kind::File || !self.request.skills() && !at.name().ends_with(".md") && !at.name().ends_with(".toml") {
                        continue;
                    }
                    if self.owned(&at) {
                        continue;
                    }
                    let source = Source { thing: entry.is, owner: own, parent: parent.id };
                    all.entry(at).or_insert(source);
                    if all.len() > 1024 {
                        return Err(too_large());
                    }
                }
            }
        }
        Ok(all)
    }
}
struct Source<'a> {
    thing: Thing,
    owner: &'a super::super::Own,
    parent: Id,
}
pub(super) fn name(file: &str, skill: bool) -> &str {
    if skill {
        return file;
    }
    let bare = file.rsplit_once('.').map_or(file, |it| it.0);
    bare.strip_suffix(".agent").unwrap_or(bare)
}
/// Only links themselves are touched. Resolve their text within this inventory, never open their targets through them.
fn leads(at: &Place, all: &BTreeMap<Place, Source<'_>>) -> Option<Place> {
    let mut here = at.clone();
    for _ in 0..40 {
        let Some(link) = &all.get(&here)?.thing.link else { return Some(here) };
        here = Place::new(here.path().parent()?.join(link).to_str()?).ok()?;
    }
    None
}
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Ready {
    pub index: usize,
    pub source: Place,
    pub to: Place,
    pub thing: Thing,
    pub image: Image,
    pub links: Vec<backup::Link>,
    pub text: Arc<[u8]>,
    pub assets: Option<Arc<VerifiedAssets>>,
}
impl Ready {
    pub fn places(&self) -> impl Iterator<Item = &Place> {
        [&self.source, &self.to].into_iter().chain(self.links.iter().map(|it| &it.at))
    }
    pub fn copy(&self) -> New {
        let marker = NewFile { text: self.text.clone(), mode: 0o600 };
        if self.thing.kind == Kind::File {
            return New::File(marker);
        }
        let mut files = vec![(Way::new("SKILL.md").unwrap(), marker)];
        for asset in self.assets.iter().flat_map(|set| &set.files) {
            files.push((Way::new(&asset.way).unwrap(), NewFile { text: asset.bytes.clone(), mode: if asset.executable { 0o700 } else { 0o600 } }))
        }
        New::Folder(NewFolder { mode: 0o700, files })
    }
}
pub(super) struct Plan {
    pub reply: AdoptReply,
    pub ready: VecDeque<Ready>,
}
impl Work for Inspect {
    type Made = Plan;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(60);
    fn work(self, outside: &mut dyn Outside) -> Result<Plan, Refusal> {
        let files = outside.files();
        let all = self.inventory(files)?;
        let mut aliases: BTreeMap<Place, Vec<&Place>> = BTreeMap::new();
        for (at, it) in &all {
            if it.thing.kind == Kind::Link
                && let Some(real) = leads(at, &all)
            {
                aliases.entry(real).or_default().push(at);
            }
        }
        let mut items = vec![];
        let mut ready = VecDeque::new();
        let mut names = BTreeSet::new();
        let mut size = 0;
        let mut hash = sha2::Sha256::new();
        let mut pin = |bytes: Vec<u8>| {
            hash.update((bytes.len() as u64).to_be_bytes());
            hash.update(bytes)
        };
        let root = direct(files, &self.destination)?;
        if root.as_ref().is_some_and(|it| it.kind != Kind::Folder) {
            return Err(bad("The destination isn't a folder."));
        }
        if self.request.archive() {
            direct(files, &self.data.inside("v2/adoptions").ok_or_else(stale)?)?;
        }
        let parent = direct(files, &self.destination.folder().ok_or_else(stale)?)?;
        pin(serde_json::to_vec(&(&self.inventory, self.request.skills(), self.request.archive(), root.map(|it| it.id), parent.map(|it| it.id))).unwrap());
        for (at, entry) in &all {
            if self.source.as_ref().is_some_and(|it| it != at) {
                continue;
            }
            if items.len() >= 512 {
                return Err(too_large());
            }
            let is_skill = self.request.skills();
            let name = self.request.name().unwrap_or_else(|| name(at.name(), is_skill));
            let filename = if is_skill { name.into() } else { format!("{name}.md") };
            let to = self.destination.inside(&filename).ok_or_else(stale)?;
            let mut row = AdoptRow {
                name: Line::cleaned(name),
                source: at.told(),
                to: to.told(),
                can_archive: entry.owner.can_change,
                archived: false,
                harness: Some(entry.owner.harness.clone()),
                account: entry.owner.name(),
                description: None,
                bytes: None,
                files: None,
                files_trusted: None,
                under_link: None,
                skipped: None,
                failed: None,
                backup: None,
                links_removed: None,
                links_kept: None,
            };
            let mut links = vec![];
            for &link in aliases.get(at).into_iter().flatten() {
                let alias = &all[link];
                if matches!(&self.request, Request::Skill(c) if c.links_too == Some(true)) && alias.owner.can_change {
                    let target = alias.thing.link.as_ref().and_then(|it| it.to_str()).ok_or_else(stale)?;
                    links.push(backup::Link { at: link.clone(), target: target.into() });
                    row.links_removed.get_or_insert_default().push(link.told());
                } else {
                    row.links_kept.get_or_insert_default().push(link.told());
                }
                pin(serde_json::to_vec(&(alias.thing.id, alias.parent, &alias.thing.link)).unwrap());
            }
            pin(serde_json::to_vec(&(entry.thing.id, entry.parent, entry.thing.mode, &entry.thing.link)).unwrap());
            let except = matches!(&self.request, Request::Skill(c) if c.except.iter().flatten().any(|id| id.local.as_str() == name));
            if entry.thing.kind == Kind::Link {
                row.can_archive = false;
                row.under_link = Some(true);
                row.skipped = Some(Line::cleaned("A link is not an adoption source."));
            } else if except {
                row.skipped = Some(Line::cleaned("Excluded."));
            } else if !head::is_name(name) || is_skill && super::super::DECKHANDS_OWN.contains(&name) || !is_skill && profile::role(name).is_some() {
                row.skipped = Some(Line::cleaned("This name is invalid or reserved."));
            } else if let Some(occupied) = files.at(&to, Last::Itself)?.is {
                pin(serde_json::to_vec(&occupied.id).unwrap());
                row.skipped = Some(Line::cleaned("Already in Deckhand."));
            } else if !is_skill && direct(files, &self.destination.inside(&format!(".archived/{name}.md")).ok_or_else(stale)?)?.is_some() {
                row.skipped = Some(Line::cleaned("This profile is archived in Deckhand."));
            } else if !names.insert(to.clone()) {
                row.failed = Some(Line::cleaned("Several sources have the same destination."));
            } else if self.request.archive() && !row.can_archive || links.len() > 62 {
                row.failed = Some(Line::cleaned("The original and its links cannot be archived together."));
            } else {
                let mut next = Ready { index: items.len(), source: at.clone(), to, thing: entry.thing.clone(), image: Image::Nothing, links, text: Arc::from([]), assets: None };
                match self.read(files, &mut next, &mut row) {
                    Ok(marker) => {
                        let bytes = next.text.len() + next.assets.as_ref().map_or(0, |it| it.bytes as usize);
                        size += bytes;
                        if size > 32 << 20 {
                            return Err(too_large());
                        }
                        row.bytes = Count::new(bytes as u64);
                        pin(serde_json::to_vec(&(marker, next.image, Image::of_new(&next.copy()), &next.links)).unwrap());
                        ready.push_back(next);
                    }
                    Err(why) => row.failed = Some(Line::cleaned(why.message())),
                }
            }
            if (row.failed.is_some() || row.skipped.is_some())
                && let Some(links) = row.links_removed.take()
            {
                row.links_kept.get_or_insert_default().extend(links);
            }
            pin(serde_json::to_vec(&row).unwrap());
            items.push(row);
        }
        if self.source.is_some() && items.is_empty() {
            return Err(Refusal::new(ErrorCode::NotFound, "No such source in a harness folder."));
        }
        let digest = Sha256(hash.finalize().into());
        // Only an approval may change scope. First match the original review in full, then rewrite
        // only the pinned bytes, never the files on disk. Recheck the limits before the first change.
        if let Some(scope) = &self.replacement {
            if self.request.digest() != Some(digest) {
                return Err(stale());
            }
            size = 0;
            for item in &mut ready {
                let approved = skill::apply_scope(String::from_utf8(item.text.to_vec()).map_err(|_| stale())?, scope, true)?;
                size += approved.len() + item.assets.as_ref().map_or(0, |it| it.bytes as usize);
                if approved.len() > 32 << 10 || size > 32 << 20 {
                    return Err(too_large());
                }
                memory::is_harmless(&approved)?;
                item.text = approved.into_bytes().into();
            }
        }
        Ok(Plan { reply: AdoptReply { items, digest, done: false, change: None, proposal: None }, ready })
    }
}
impl Inspect {
    fn read(&self, files: &mut dyn Files, next: &mut Ready, row: &mut AdoptRow) -> Result<Id, Refusal> {
        let at = &next.source;
        let marker = if self.request.skills() { at.inside("SKILL.md").ok_or_else(stale)? } else { at.clone() };
        let thing = direct(files, &marker)?.filter(|it| it.kind == Kind::File && it.names == 1).ok_or_else(stale)?;
        let read = files.read_to_remember(&marker, marker.folder().as_ref(), 256 << 10)?;
        if read.cut || read.is.at != marker || read.is.is.id != thing.id {
            return Err(stale());
        }
        let raw = String::from_utf8(read.bytes).map_err(|_| bad("This isn't text."))?;
        let text = if let Some(scope) = &self.scope {
            next.assets = skill::trust::scan_assets(files, at, at)?.map(Arc::new);
            if let Some(set) = &next.assets {
                row.files = Some(set.files.iter().map(|it| it.way.clone()).collect());
                row.files_trusted = Some(true);
            }
            let (image, bytes) = ledger::look_folder_with_file(files, at, "SKILL.md", 256 << 10)?;
            if bytes != raw.as_bytes() {
                return Err(stale());
            }
            next.image = image;
            let named = Head::read(&raw, Of::Skill).map_err(bad)?.with(Field::NAME, Some(&Value::Text(row.name.to_string())));
            let text = skill::apply_scope(named, scope, true)?;
            if text.len() > 32 << 10 {
                return Err(too_large());
            }
            row.description = Some(Line::cleaned(&head::SkillSays::read(&text, &self.home).description));
            text
        } else {
            next.image = Image::of_text(raw.as_bytes());
            let text = profile_text(&raw, at, row)?;
            let says = head::ProfileSays::read(&text, row.name.as_str(), &self.home);
            if says.scope.is_err() {
                return Err(bad("The profile's tools or scope cannot be read."));
            }
            row.description = says.fields.description;
            text
        };
        memory::is_harmless(&text)?;
        next.text = text.into_bytes().into();
        Ok(thing.id)
    }
}
fn profile_text(raw: &str, at: &Place, row: &AdoptRow) -> Result<String, Refusal> {
    let mut text = raw.to_owned();
    if at.name().ends_with(".toml") {
        let doc = raw.parse::<toml_edit::DocumentMut>().map_err(|_| bad("Unreadable agent definition."))?;
        let body = doc.get("developer_instructions").and_then(|it| it.as_str()).ok_or_else(|| bad("Missing agent instructions."))?;
        text = Head::read("", Of::Profile).map_err(bad)?.with(Field::MODE, Some(&Value::Plain(head::READS.into()))) + body;
        for (key, field) in [("description", Field::DESCRIPTION), ("model", Field::MODEL)] {
            if let Some(word) = doc.get(key).and_then(|it| it.as_str()) {
                text = Head::read(&text, Of::Profile).map_err(bad)?.with(field, Some(&Value::Text(word.into())));
            }
        }
    }
    let read = |raw: &str, field| Head::read(raw, Of::Profile).map_err(bad)?.list(field).map_err(|_| bad("Unreadable tools."));
    if let Some(denied) = read(&text, Field(&["disallowedTools"]))? {
        let mut tools = read(&text, Field::WITHOUT_TOOLS)?.unwrap_or_default();
        tools.extend(denied.iter().flat_map(|word| word.split(',')).map(|s| s.trim().to_owned()));
        text = Head::read(&text, Of::Profile).map_err(bad)?.with(Field::WITHOUT_TOOLS, Some(&Value::List(tools)));
    }
    let header = Head::read(&text, Of::Profile).map_err(bad)?;
    if let Some(effort) = header.one_line(Field(&["effort"])).map_err(|_| bad("Unreadable effort."))? {
        text = header.with(Field::THINKING, Some(&Value::Plain(effort)));
    }
    Ok(Head::read(&text, Of::Profile).map_err(bad)?.with(Field::NAME, Some(&Value::Text(row.name.to_string()))))
}
