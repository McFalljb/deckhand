//! One catalog per reader and place. Trace, comparison and setup changes use the very same resolution.
mod prompts;
mod resolve;
mod templates;
use super::super::{Library, Root, document::*, head, scan, scope::For};
use super::{Asked, Reader, Theirs, held, natives, owns, profiles, skills};
use crate::{
    engine::{Cx, Handle, Outcome, Step, UnitNo, on},
    ledger::{self, Part, Proposed},
    model::place::{Place, Words},
    workspace,
};
use deckhand_protocol::{
    activity::NonEmpty,
    authority::{Is, Target},
    command::{CommandArgs, library::*},
    error::{ErrorCode, Refusal},
    id::{ChangeId, ProjectId, TemplateId},
    policy::Reach,
    text::{HarnessId, Line, Sha256},
    which::{OrAll, Place as Where, TemplatePlace, ToolPlace, Yes},
};
pub(in crate::library) use prompts::BUNDLED as BUNDLED_PROMPTS;
use prompts::{Execution, Prompt, Prompts};
pub(in crate::library) use resolve::{ToolDef, resolve_tool, selection_digest};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;
use templates::Templates;

pub(in crate::library) const DEFAULT: ToolPlace = ToolPlace::Default(Yes);
fn project(at: &ToolPlace) -> Option<ProjectId> {
    if let ToolPlace::Project(p) = at { Some(*p) } else { None }
}
fn tool_place(at: &TemplatePlace) -> ToolPlace {
    match at {
        TemplatePlace::Project(p) => ToolPlace::Project(*p),
        TemplatePlace::Chats(_) => ToolPlace::Chats(Yes),
    }
}
fn listed(cx: &Cx<'_>, at: &ToolPlace) -> Result<(), Refusal> {
    if let Some(p) = project(at) {
        super::can_see_project(cx, p)?;
        workspace::is_listed(cx.model, p)?;
        workspace::folder_of(cx.model, p)?;
    }
    Ok(())
}
fn library_item() -> Target {
    Target::new(Reach::OwnSession, Is::LibraryItem { granted: false })
}
fn unknown() -> Refusal {
    Refusal::new(ErrorCode::NotFound, "No such tool or template here.")
}
fn line(text: &str) -> Line {
    Line::cleaned(text)
}
fn valid_id(id: &Line) -> bool {
    let s = id.as_str();
    (1..=128).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.:/@".contains(&b)) && deckhand_files::secrets::found(s).is_empty()
}
pub(in crate::library) fn supported(h: &HarnessId) -> Result<HarnessId, Refusal> {
    head::harness(h.as_str()).filter(|h| matches!(h.as_str(), "pi" | "claude" | "codex" | "antigravity" | "copilot")).ok_or_else(|| bad("Unknown harness."))
}

/// A local choice and the template choice underneath it are independent. Inherit uncovers the latter.
#[derive(Default, Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(in crate::library) struct Catalog {
    pub(in crate::library) choices: Vec<PlacedChoice>,
    pub(in crate::library) assigned: Vec<PlacedChoice>,
    pub(in crate::library) managed_only: bool,
    pub(in crate::library) policies: Vec<(ProjectId, Inherited)>,
}
pub(in crate::library) fn choice(all: &[PlacedChoice], place: &ToolPlace, tool: &Line) -> Inherited {
    all.iter().find(|c| c.place == *place && c.tool == *tool).map_or(Inherited::Inherit, |c| c.set)
}
fn put(all: &mut Vec<PlacedChoice>, new: PlacedChoice) {
    all.retain(|c| c.place != new.place || c.tool != new.tool);
    if new.set != Inherited::Inherit {
        all.push(new);
    }
}
impl Catalog {
    pub(in crate::library) fn policy(&self, place: &ToolPlace, h: Option<&HarnessId>) -> ManagedOnly {
        let here = self.policies.iter().find(|(p, _)| Some(*p) == project(place)).map_or(Inherited::Inherit, |(_, set)| *set);
        let on = if here == Inherited::Inherit || h.is_some_and(|h| h.as_str() == "antigravity") { self.managed_only } else { here == Inherited::On };
        ManagedOnly { everywhere: self.managed_only, here, on }
    }
    pub(in crate::library) fn check(&self) -> Result<(), Refusal> {
        for choices in [&self.choices, &self.assigned] {
            let mut seen = std::collections::BTreeSet::new();
            if choices.len() > 8192 || choices.iter().any(|c| c.set == Inherited::Inherit || !valid_id(&c.tool) || !seen.insert((project(&c.place), c.place == DEFAULT, &c.tool))) {
                return Err(bad("Invalid or oversized tool catalog."));
            }
        }
        let mut seen = std::collections::BTreeSet::new();
        if self.policies.len() > 512 || self.policies.iter().any(|(p, mode)| *mode == Inherited::Inherit || !seen.insert(*p)) {
            return Err(bad("Invalid managed-only settings."));
        }
        Ok(())
    }
}
struct Setup {
    catalog: Catalog,
    templates: Templates,
    docs: Documents,
    prompts: Vec<Prompt>,
    execution: Option<Place>,
}
pub(in crate::library) fn catalog_paths(model: &crate::model::Model) -> Result<[Place; 2], Refusal> {
    let data = model.engine.data();
    Ok([inside(data, "v2/tool-catalog.json")?, inside(data, "v2/setup-templates.json")?])
}
fn paths(cx: &Cx<'_>) -> Result<[Place; 2], Refusal> {
    catalog_paths(cx.model)
}
fn encode(value: &impl Serialize) -> Result<String, Refusal> {
    serde_json::to_string(value).ok().filter(|s| s.len() <= 1024 * 1024).ok_or_else(|| Refusal::new(ErrorCode::TooLarge, "This setup is too large."))
}
impl Setup {
    fn parts(&self, cx: &Cx<'_>, catalog: bool, templates: bool) -> Result<Vec<Part>, Refusal> {
        self.catalog.check()?;
        self.templates.check()?;
        let [tools, links] = paths(cx)?;
        let mut parts = vec![];
        if catalog {
            parts.push(self.docs[&tools].part(Some(&encode(&self.catalog)?)));
        }
        if templates {
            parts.push(self.docs[&links].part(Some(&encode(&self.templates)?)));
        }
        Ok(parts)
    }
    fn changed(&self, cx: &mut Cx<'_>, action: &str, both: bool) -> Outcome<ChangeReply> {
        let on = ledger::change(cx, change(LedgerKind::Tools, action, self.parts(cx, true, both)?))?;
        cx.wait(on, Changed)
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Changed;
impl Step for Changed {
    type Came = ChangeId;
    type Reply = ChangeReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<ChangeReply> {
        Ok(ChangeReply { change: Some(came?), proposal: None }.into())
    }
}

/// Read the choices first. Only then do we know which linked projects need a fresh inventory.
trait Action: CommandArgs + Clone + PartialEq + std::fmt::Debug + 'static {
    fn places(&self, _: &Cx<'_>, _: &Templates) -> Result<Vec<ToolPlace>, Refusal> {
        Ok(vec![])
    }
    fn finish(self, cx: &mut Cx<'_>, setup: Setup) -> Outcome<Self::Reply>;
}
#[derive(Clone, Debug, PartialEq)]
struct Load<C>(C);
fn load<C: Action>(cx: &mut Cx<'_>, cmd: C) -> Outcome<C::Reply> {
    cx.wait(on::work(Read::managed(paths(cx)?.into())), Load(cmd))
}
impl<C: Action> Step for Load<C> {
    type Came = Documents;
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Documents, Refusal>) -> Outcome<C::Reply> {
        let docs = came?;
        unheld(cx, &docs)?;
        let [tools, links] = paths(cx)?;
        let catalog: Catalog = docs[&tools].json()?;
        catalog.check()?;
        let templates: Templates = docs[&links].json()?;
        templates.check()?;
        let places = self.0.places(cx, &templates)?;
        if places.is_empty() {
            return self.0.finish(cx, Setup { catalog, templates, docs, prompts: vec![], execution: None });
        }
        let inventory = Inventory::new(cx, &places)?;
        scan::want(cx, &inventory.roots);
        let revision = docs.values().map(|doc| doc.hash).collect();
        let waiting = Gather { cmd: self.0, inventory, since: cx.unit(), revision };
        if waiting.ready(cx) {
            return waiting.go_on(cx, Ok(()));
        }
        cx.wait(on::word(scan::ANSWERS_IN), waiting)
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Inventory {
    roots: Vec<Root>,
    prompts: Prompts,
    execution: Option<Execution>,
}
impl Inventory {
    fn new(cx: &Cx<'_>, places: &[ToolPlace]) -> Result<Self, Refusal> {
        if places.len() > 514 {
            return Err(bad("Too many places in this setup."));
        }
        let mut roots = std::collections::BTreeSet::new();
        let mut prompts = Prompts::default();
        let mut execution = None;
        for at in places {
            listed(cx, at)?;
            let mut reader = Reader::new(cx.see(), project(at))?;
            reader.project = project(at);
            roots.extend(reader.roots());
            prompts.add(cx, &reader)?;
            if reader.only().is_some()
                && let Some(p) = reader.project
            {
                execution = Execution::of(cx, p)?;
            }
        }
        Ok(Self { roots: roots.into_iter().collect(), prompts, execution })
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Gather<C> {
    cmd: C,
    inventory: Inventory,
    since: UnitNo,
    revision: Vec<Option<Sha256>>,
}
impl<C> Gather<C> {
    fn ready(&self, cx: &Cx<'_>) -> bool {
        scan::are_read_since(cx.model, &self.inventory.roots, self.since)
    }
}
impl<C: Action> Step for Gather<C> {
    type Came = ();
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<(), Refusal>) -> Outcome<C::Reply> {
        came?;
        cx.wait(on::work(prompts::Check(self.inventory.prompts.clone(), Read::managed(paths(cx)?.into()), self.inventory.execution.clone())), Found(self))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Found<C>(Gather<C>);
impl<C: Action> Step for Found<C> {
    type Came = (Vec<Prompt>, Documents);
    type Reply = C::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<C::Reply> {
        let Gather { cmd, inventory, revision, .. } = self.0;
        let (prompts, docs) = came?;
        if docs.values().map(|doc| doc.hash).ne(revision) {
            return Err(stale());
        }
        unheld(cx, &docs)?;
        let [tools, links] = paths(cx)?;
        let templates = docs[&links].json()?;
        if inventory != Inventory::new(cx, &cmd.places(cx, &templates)?)? || inventory.roots.iter().any(|r| cx.model[Library].roots.get(r).is_none_or(|s| !s.is_fresh() || s.missed)) {
            return Err(stale());
        }
        cmd.finish(cx, Setup { catalog: docs[&tools].json()?, templates, docs, prompts, execution: inventory.execution.map(|e| e.main) })
    }
}
pub(super) fn answers(cx: &mut Cx<'_>) {
    fn wake<C: Action>(cx: &mut Cx<'_>) {
        let ready: Vec<_> = cx.waiting::<Gather<C>>().filter(|it| it.ready(cx)).map(|it| it.since).collect();
        cx.end::<Gather<C>>(&(), |it| ready.contains(&it.since));
    }
    wake::<LibraryTools>(cx);
    wake::<LibraryToolActivate>(cx);
    wake::<LibraryTemplateApply>(cx);
    wake::<LibraryTemplateSync>(cx);
}
impl Handle<Library> for LibraryToolPolicy {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        load(cx, self)
    }
}
impl Action for LibraryToolPolicy {
    fn finish(self, cx: &mut Cx<'_>, mut setup: Setup) -> Outcome<ChangeReply> {
        let c = &mut setup.catalog;
        match self.place {
            Where::Default(_) => {
                if self.managed_only == Inherited::Inherit {
                    return Err(bad("The default policy must be on or off."));
                }
                c.managed_only = self.managed_only == Inherited::On;
            }
            Where::Project(p) => {
                listed(cx, &ToolPlace::Project(p))?;
                c.policies.retain(|(id, _)| *id != p);
                if self.managed_only != Inherited::Inherit {
                    c.policies.push((p, self.managed_only));
                }
            }
        }
        setup.changed(cx, "changed managed-only policy", false)
    }
}
impl Handle<Library> for LibraryToolActivate {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(library_item())
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        let mut projects = BTreeSet::new();
        let mut broad = false;
        for choice in self.choices.as_slice() {
            match choice.place {
                ToolPlace::Project(project) => {
                    listed(cx, &ToolPlace::Project(project))?;
                    projects.insert(project);
                }
                ToolPlace::Default(_) | ToolPlace::Chats(_) => broad = true,
            }
        }
        let scope = if broad { OrAll::ALL } else { OrAll::This(ToolScope { projects: NonEmpty::new(projects.into_iter().collect()), folders: None, harnesses: None, models: None }) };
        let proposal = ledger::propose(
            cx,
            Proposed {
                kind: Line::new("tools").unwrap(),
                summary: Words::new(Self::NAME.about()),
                why: None,
                preview: None,
                target: None,
                scope,
                command: self.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )?;
        Ok(ChangeReply { change: None, proposal: Some(proposal) }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ChangeReply> {
        load(cx, self)
    }
}
impl Action for LibraryToolActivate {
    fn places(&self, _: &Cx<'_>, _: &Templates) -> Result<Vec<ToolPlace>, Refusal> {
        Ok(self.choices.as_slice().iter().map(|c| c.place.clone()).collect())
    }
    fn finish(self, cx: &mut Cx<'_>, mut setup: Setup) -> Outcome<ChangeReply> {
        let mut choices: Vec<PlacedChoice> = self.choices.into();
        choices.sort_by_key(|c| c.place != DEFAULT);
        for mut new in choices {
            let row = setup.rows(cx, &new.place, None, None)?.into_iter().find(|r| r.tool == new.tool).ok_or_else(unknown)?;
            if !row.managed || row.locked && new.place != DEFAULT {
                return Err(Refusal::new(ErrorCode::Locked, "This tool cannot be changed here."));
            }
            let c = &mut setup.catalog;
            if new.place == DEFAULT {
                let on = new.set != Inherited::Off;
                c.choices.retain(|old| old.place == DEFAULT || old.tool != new.tool || (old.set == Inherited::On) != on || choice(&c.assigned, &old.place, &old.tool) != Inherited::Inherit);
            } else if choice(&c.assigned, &new.place, &new.tool) == Inherited::Inherit && (new.set == Inherited::On) == (row.everywhere != Inherited::Off) {
                new.set = Inherited::Inherit;
            }
            put(&mut c.choices, new);
        }
        setup.changed(cx, "changed tool choices", false)
    }
}
