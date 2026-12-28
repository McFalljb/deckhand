//! The editor reads the original bytes. Only delivery redacts and budgets text.
mod plan;
use super::{Library, document::*, head, list, skill};
use crate::{
    activity,
    engine::{Cx, Handle, Outcome, Step, on},
    ledger::{self, Image, Part, Proposed},
    model::place::{Place, Words},
    workspace,
};
use deckhand_files::secrets;
use deckhand_protocol::{
    activity::NonEmpty,
    authority::{Is, Target},
    caller::Caller,
    command::{CommandArgs, library::*},
    error::{ErrorCode, Refusal},
    id::{ChangeId, ProjectId},
    policy::Reach,
    text::{HarnessId, Line, Sha256, Text},
    which::{ForOneHarness, OrAll},
};
pub(super) use plan::{Preview, SessionInstructions, check};
use serde_json::{Map, Value};
use sha2::{Digest as _, Sha256 as Digest};

/// Ordered instruction file sources for one specific `(harness, account, project_folder)` launch.
#[derive(Debug, Clone, PartialEq)]
pub(in crate::library) struct SessionSources {
    pub layers: Vec<(LayerKind, Place)>,
    pub modes: Place,
    pub harness_file: Place,
    pub managed_paths: Vec<Place>,
    pub native_paths: Vec<Place>,
    pub project_root: Option<Place>,
}
/// Build instruction sources strictly for one session's harness, account dirs and verified project folder.
pub(in crate::library) fn session_sources_for(inst_dir: &Place, h: &HarnessId, project_folder: Option<&Place>, own_dirs: &[Place]) -> Result<SessionSources, Refusal> {
    let h = harness(h.as_str())?;
    let mut layers = vec![];
    // Native user-level instruction files for THIS harness and THIS account ONLY.
    for dir in own_dirs {
        let names: &[&str] = match key(&h) {
            "claude" => &["CLAUDE.md"],
            "codex" => &["AGENTS.md", "AGENTS.override.md"],
            "agy" => &["AGENTS.md", "GEMINI.md"],
            "copilot" => &["copilot-instructions.md"],
            _ => &["AGENTS.md"],
        };
        for name in names {
            layers.push((LayerKind::Native, inside(dir, name)?));
        }
    }
    let shared_file = inside(inst_dir, "AGENTS.md")?;
    let shared = (LayerKind::Shared, shared_file);
    let reads_project = matches!(key(&h), "pi" | "codex");
    if let Some(root) = project_folder {
        let names: &[&str] = match key(&h) {
            "claude" => &["CLAUDE.md", "CLAUDE.local.md", ".claude/CLAUDE.md"],
            "codex" => &["AGENTS.override.md"],
            "agy" => &["GEMINI.md"],
            "copilot" => &[".github/copilot-instructions.md"],
            _ => &[],
        };
        for name in names {
            layers.push((LayerKind::Native, inside(root, name)?));
        }
        let local = (LayerKind::Project, inside(root, "AGENTS.md")?);
        layers.extend(if reads_project { [local, shared] } else { [shared, local] });
    } else {
        layers.push(shared);
    }
    let h_name = match key(&h) {
        "claude" => "CLAUDE.md".into(),
        name => format!("{name}.md"),
    };
    let harness_file = inside(inst_dir, &h_name)?;
    layers.push((LayerKind::Harness, harness_file.clone()));
    let modes = inside(inst_dir, "overrides.json")?;
    let mut managed_paths = vec![modes.clone()];
    let mut native_paths = vec![];
    for (kind, at) in &layers {
        if matches!(*kind, LayerKind::Native | LayerKind::Project) {
            native_paths.push(at.clone());
        } else {
            managed_paths.push(at.clone());
        }
    }
    Ok(SessionSources { layers, modes, harness_file, managed_paths, native_paths, project_root: project_folder.cloned() })
}
/// Resolve a session's managed instructions from the already-read checked `Documents`.
pub(in crate::library) fn resolve_session(sources: &SessionSources, docs: &Documents, h: &HarnessId) -> Result<SessionInstructions, Refusal> {
    let m = mode(&docs[&sources.modes], h, &docs[&sources.harness_file].text)?;
    Ok(plan::resolve_layers(h, m, &sources.layers, docs))
}

const HARNESSES: [&str; 5] = ["pi", "claude", "codex", "antigravity", "copilot"];
fn harness(name: &str) -> Result<HarnessId, Refusal> {
    head::harness(name).filter(|h| HARNESSES.contains(&h.as_str())).ok_or_else(|| bad("Unknown instruction harness."))
}
fn target(which: &InstructionTarget) -> Result<Option<HarnessId>, Refusal> {
    match which {
        InstructionTarget::Everyone(_) => Ok(None),
        InstructionTarget::Harness(one) => harness(one.harness.as_str()).map(Some),
    }
}
fn key(h: &HarnessId) -> &str {
    match h.as_str() {
        "antigravity" => "agy",
        name => name,
    }
}
fn file(cx: &Cx<'_>, h: Option<&HarnessId>) -> Result<Place, Refusal> {
    let name = match h.map(key) {
        None => "AGENTS.md".into(),
        Some("claude") => "CLAUDE.md".into(),
        Some(name) => format!("{name}.md"),
    };
    inside(&folder(cx)?, &name)
}
fn overrides(cx: &Cx<'_>) -> Result<Place, Refusal> {
    inside(&folder(cx)?, "overrides.json")
}
fn mode(doc: &Document, h: &HarnessId, text: &str) -> Result<InstructionMode, Refusal> {
    match doc.json::<Map<String, Value>>()?.get(key(h)) {
        Some(value) => serde_json::from_value(value.clone()).map_err(|_| bad("Invalid instruction override mode.")),
        None if !text.trim().is_empty() => Ok(InstructionMode::Append),
        None => Ok(InstructionMode::Inherit),
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Native {
    at: Place,
    harness: HarnessId,
    account: Option<Line>,
    for_preview: bool,
    can_archive: bool,
}
/// Derive candidates only from registered accounts. Only a caller with full access can enumerate other accounts.
fn natives(cx: &Cx<'_>) -> Result<Vec<Native>, Refusal> {
    let mut all = vec![];
    let all_accounts = skill::is_user_or_core(cx.caller) || skill::is_local_atlas(cx.model, cx.caller);
    let own = if let Caller::Agent { agent, .. } = cx.caller { activity::harness_of(cx.model, *agent) } else { None };
    for root in cx.model[Library].folders.iter().flat_map(|(_, f)| &f.own) {
        if !all_accounts && !own.as_ref().is_some_and(|(h, a)| h == &root.harness && a == &root.account) {
            continue;
        }
        let Ok(h) = harness(root.harness.as_str()) else { continue };
        let names: &[&str] = match key(&h) {
            "claude" => &["CLAUDE.md"],
            "codex" => &["AGENTS.md", "AGENTS.override.md"],
            "agy" => &["AGENTS.md", "GEMINI.md"],
            "copilot" => &["copilot-instructions.md"],
            _ => &["AGENTS.md"],
        };
        let Some(dir) = root.folder().or_else(|| root.skills.first().and_then(Place::folder).and_then(|p| if key(&h) == "agy" && p.name() == "antigravity" { p.folder() } else { Some(p) })) else {
            continue;
        };
        for name in names {
            all.push(Native { at: inside(&dir, name)?, harness: h.clone(), account: root.name(), for_preview: !all_accounts || root.is_default, can_archive: root.can_change && key(&h) != "copilot" });
        }
    }
    Ok(all)
}
/// Paths and absence are part of consent, not just the digest of the resulting text.
fn evidence<'a>(docs: impl IntoIterator<Item = &'a Document>) -> Sha256 {
    let mut hash = Digest::new();
    for doc in docs {
        let path = doc.at.path().as_os_str().as_encoded_bytes();
        hash.update((path.len() as u64).to_be_bytes());
        hash.update(path);
        hash.update([u8::from(doc.hash.is_some())]);
        if let Some(digest) = doc.hash {
            hash.update(digest.0)
        }
    }
    Sha256(hash.finalize().into())
}
#[derive(Clone, Debug, PartialEq)]
struct Editor {
    files: Vec<Place>,
    native: Vec<Native>,
}
impl Editor {
    fn new(cx: &Cx<'_>) -> Result<Self, Refusal> {
        let mut files = vec![file(cx, None)?, overrides(cx)?];
        for name in HARNESSES {
            files.push(file(cx, Some(&harness(name)?))?);
        }
        Ok(Self { files, native: natives(cx)? })
    }
}
impl Handle<Library> for LibraryInstructions {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<InstructionsReply> {
        let edit = Editor::new(cx)?;
        cx.wait(on::work(Read(edit.files.clone(), edit.native.iter().map(|n| n.at.clone()).collect(), None)), edit)
    }
}
impl Step for Editor {
    type Came = Documents;
    type Reply = InstructionsReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Documents, Refusal>) -> Outcome<InstructionsReply> {
        let docs = came?;
        unheld(cx, &docs)?;
        if self != Self::new(cx)? {
            return Err(stale());
        }
        let see = cx.see();
        let mut files = vec![];
        let mut native = vec![];
        let shared = &docs[&file(cx, None)?];
        for h in [None].into_iter().chain(HARNESSES.iter().map(|name| head::harness(name))) {
            let doc = &docs[&file(cx, h.as_ref())?];
            let mut warnings = vec![];
            let (target, mode, received) = if let Some(h) = h {
                let mode = mode(&docs[&overrides(cx)?], &h, &doc.text)?;
                let native: Vec<_> = self.native.iter().filter(|n| n.harness == h && n.for_preview).map(|n| &docs[&n.at]).filter(|d| !d.text.trim().is_empty()).collect();
                if !native.is_empty() {
                    warnings.push(InstructionWarning::SaidTwice);
                }
                let mut layers = vec![];
                if mode != InstructionMode::Replace && !native.iter().any(|n| n.hash == shared.hash) {
                    layers.push(shared.text.as_str());
                }
                if mode != InstructionMode::Inherit && !native.iter().any(|n| n.hash == doc.hash) && !layers.contains(&doc.text.as_str()) {
                    layers.push(&doc.text);
                }
                (InstructionTarget::Harness(ForOneHarness { harness: h }), mode, plan::deliver(&layers))
            } else {
                (InstructionTarget::Everyone(ForEveryHarness {}), InstructionMode::Inherit, plan::deliver(&[&doc.text]))
            };
            if received.1 {
                warnings.push(InstructionWarning::CutOff);
            }
            let local = matches!(cx.caller, Caller::UserHere {} | Caller::Core {});
            let raw = if local { doc.text.clone() } else { secrets::hidden_with_addresses(&doc.text).into_owned() };
            files.push(InstructionRow {
                target,
                mode,
                text: Text::new(raw).map_err(|_| bad("Instructions cannot be shown as text."))?,
                tokens: count(received.0.len().div_ceil(4)),
                read_only: !local,
                warnings,
                path: see.host(&doc.at),
                hash: doc.hash,
                note: None,
            });
        }
        for n in self.native {
            let doc = &docs[&n.at];
            if doc.hash.is_none() {
                continue;
            }
            native.push(NativeRow {
                kind: NativeKind::Instructions,
                name: Line::cleaned(n.at.name()),
                harness: n.harness.clone(),
                in_deckhand: [shared.hash, docs[&file(cx, Some(&n.harness))?].hash].contains(&doc.hash),
                can_archive: n.can_archive && !doc.linked(),
                path: see.host(&n.at),
                description: None,
                account: n.account,
                is_link: Some(doc.is_link),
                under_link: Some(doc.under_link),
                can_remove: None,
                also: None,
                files: None,
                links: None,
                format: None,
                project: None,
                shadows: None,
                tokens: Some(count(doc.text.len().div_ceil(4))),
                on: None,
                transport: None,
            });
        }
        Ok(InstructionsReply { files, native }.into())
    }
}
fn item(which: &InstructionTarget) -> Result<ledger::Item, Refusal> {
    ledger::Item::new(GrantAction::Instructions, target(which)?.as_ref().map_or("global", key))
}
fn about(cx: &Cx<'_>, which: &InstructionTarget) -> Result<Target, Refusal> {
    Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: ledger::covers(cx, &item(which)?) }))
}
#[derive(Debug, Clone, PartialEq)]
struct Edit {
    at: Place,
    modes: Place,
    h: Option<HarnessId>,
    mode: Option<InstructionMode>,
}
impl Edit {
    fn new(cx: &Cx<'_>, which: &InstructionTarget, mode: Option<InstructionMode>) -> Result<Self, Refusal> {
        let h = target(which)?;
        if h.is_none() && mode.is_some() {
            return Err(bad("Only a harness addition has a mode."));
        }
        Ok(Self { at: file(cx, h.as_ref())?, modes: overrides(cx)?, h, mode })
    }
    fn parts(&self, cx: &Cx<'_>, docs: &Documents, text: Option<&str>) -> Result<Vec<Part>, Refusal> {
        unheld(cx, docs)?;
        if file(cx, self.h.as_ref())? != self.at {
            return Err(stale());
        }
        let mut parts = vec![];
        if let Some(text) = text {
            if text.len() > 256 * 1024 || text.contains('\0') || !secrets::found(text).is_empty() || !secrets::found(&secrets::plain(text)).is_empty() {
                return Err(bad("Keep instructions below 256 KiB and remove credentials and NUL bytes."));
            }
            parts.push(docs[&self.at].part(Some(text)));
        }
        if let (Some(h), Some(mode)) = (&self.h, self.mode) {
            let doc = &docs[&self.modes];
            let mut map = doc.json::<Map<String, Value>>()?;
            map.insert(key(h).into(), serde_json::json!(mode));
            parts.push(doc.part(Some(&Value::Object(map).to_string())));
        }
        Ok(parts)
    }
}
fn instruction_scope(which: &InstructionTarget) -> (OrAll<ToolScope>, &str) {
    match which {
        InstructionTarget::Everyone(_) => (OrAll::ALL, "everyone"),
        InstructionTarget::Harness(one) => (OrAll::This(ToolScope { projects: None, folders: None, harnesses: NonEmpty::new(vec![one.harness.clone()]), models: None }), one.harness.as_str()),
    }
}
impl Handle<Library> for LibraryInstructionsSet {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about(cx, &self.harness)
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<InstructionReply> {
        if self.mode.is_none() && self.text.is_none() {
            return Err(bad("Give text or a mode."));
        }
        let edit = Edit::new(cx, &self.harness, self.mode)?;
        let (scope, target_name) = instruction_scope(&self.harness);
        let target_name = target_name.to_owned();
        let proposal = ledger::propose(
            cx,
            Proposed {
                kind: Line::new("instructions").unwrap(),
                summary: Words::new(&format!("{} {target_name}", Self::NAME.about())),
                why: None,
                preview: None,
                target: Some(Words::new(&target_name)),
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
        Ok(InstructionReply { path: edit.at.told(), bytes: count(0), hash: None, mode: edit.mode, change: None, proposal: Some(proposal), backup: None }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<InstructionReply> {
        if self.mode.is_none() && self.text.is_none() {
            return Err(bad("Give text or a mode."));
        }
        let edit = Edit::new(cx, &self.harness, self.mode)?;
        cx.wait(on::work(Read::managed(vec![edit.at.clone(), edit.modes.clone()])), Setting(edit, self))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Setting(Edit, LibraryInstructionsSet);
impl Step for Setting {
    type Came = Documents;
    type Reply = InstructionReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Documents, Refusal>) -> Outcome<InstructionReply> {
        let Self(edit, cmd) = self;
        let docs = came?;
        let old = &docs[&edit.at];
        if cmd.hash.is_some_and(|hash| hash != old.hash.unwrap_or(Image::Nothing.hash())) {
            return Err(stale());
        }
        let text = cmd.text.as_ref().map(Text::as_str);
        let parts = edit.parts(cx, &docs, text)?;
        let hash = text.map(|t| Image::of_text(t.as_bytes()).hash()).or(old.hash);
        let text = text.unwrap_or(&old.text);
        let mode = match (edit.mode, &edit.h) {
            (None, Some(h)) => Some(mode(&docs[&edit.modes], h, text)?),
            _ => edit.mode,
        };
        let reply = InstructionReply { path: edit.at.told(), bytes: count(text.len()), hash, mode, change: None, proposal: None, backup: None };
        let on = ledger::change_item(cx, &item(&cmd.harness)?, change(LedgerKind::Prompt, "edited instructions", parts))?;
        cx.wait(on, Saved(reply))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Saved(InstructionReply);
impl Step for Saved {
    type Came = ChangeId;
    type Reply = InstructionReply;
    fn go_on(mut self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<InstructionReply> {
        self.0.change = Some(came?);
        Ok(self.0.into())
    }
}
fn native(cx: &Cx<'_>, cmd: &LibraryInstructionsAdopt) -> Result<Native, Refusal> {
    let source = cx.place(&cmd.source, None)?;
    natives(cx)?.into_iter().find(|n| n.at == source).ok_or_else(|| bad("Choose a native instruction file from the inventory."))
}
impl Handle<Library> for LibraryInstructionsAdopt {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        let mut result = about(cx, &self.harness)?;
        result.harmless = self.digest.is_none();
        Ok(result)
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<AdoptReply> {
        let edit = Edit::new(cx, &self.harness, self.mode)?;
        let src = native(cx, &self)?;
        if self.links_too == Some(true) || [edit.at.clone(), edit.modes.clone()].contains(&src.at) {
            return Err(bad("This source cannot be moved or changed."));
        }
        let (scope, target_name) = instruction_scope(&self.harness);
        let target_name = target_name.to_owned();
        let proposal = ledger::propose(
            cx,
            Proposed {
                kind: Line::new("instructions").unwrap(),
                summary: Words::new(&format!("{} {target_name}", Self::NAME.about())),
                why: None,
                preview: None,
                target: Some(Words::new(&target_name)),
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
        Ok(AdoptReply { items: vec![], digest: Sha256([0; 32]), done: false, change: None, proposal: Some(proposal) }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<AdoptReply> {
        let edit = Edit::new(cx, &self.harness, self.mode)?;
        let src = native(cx, &self)?;
        if self.links_too == Some(true) || [edit.at.clone(), edit.modes.clone()].contains(&src.at) {
            return Err(bad("This source cannot be moved or changed."));
        }
        cx.wait(on::work(Read(vec![edit.at.clone(), edit.modes.clone()], vec![src.at.clone()], None)), Adopting(edit, src, self))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Adopting(Edit, Native, LibraryInstructionsAdopt);
impl Step for Adopting {
    type Came = Documents;
    type Reply = AdoptReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Documents, Refusal>) -> Outcome<AdoptReply> {
        let Self(edit, src, cmd) = self;
        let docs = came?;
        let from = &docs[&src.at];
        if native(cx, &cmd)? != src || from.hash.is_none() || from.text.trim().is_empty() {
            return Err(stale());
        }
        let archive = cmd.archive_source == Some(true);
        let can_archive = src.can_archive && !from.linked();
        if archive && !can_archive {
            return Err(bad("This source cannot be moved or changed."));
        }
        let digest = Image::of_text(format!("{}:{:?}:{archive}", evidence([from, &docs[&edit.at], &docs[&edit.modes]]), edit.mode).as_bytes()).hash();
        if cmd.digest.is_some_and(|old| old != digest) {
            return Err(stale());
        }
        let mut parts = edit.parts(cx, &docs, Some(&from.text))?;
        let occupied = !docs[&edit.at].text.trim().is_empty();
        let row = AdoptRow {
            name: Line::cleaned(src.at.name()),
            source: src.at.told(),
            to: edit.at.told(),
            can_archive,
            archived: false,
            harness: Some(src.harness),
            account: src.account,
            bytes: Some(count(from.text.len())),
            description: None,
            files: None,
            files_trusted: None,
            under_link: Some(from.under_link),
            skipped: occupied.then(|| Line::cleaned("The destination already has instructions.")),
            failed: None,
            backup: None,
            links_removed: None,
            links_kept: None,
        };
        let reply = AdoptReply { items: vec![row], digest, done: false, change: None, proposal: None };
        if cmd.digest.is_none() {
            return Ok(reply.into());
        }
        if occupied {
            return Err(Refusal::new(ErrorCode::AlreadyExists, "The destination already has instructions."));
        }
        if archive {
            parts.push(from.part(None));
        }
        let on = ledger::change_item(cx, &item(&cmd.harness)?, change(LedgerKind::Prompt, "adopted instructions", parts))?;
        cx.wait(on, Adopted(reply, archive))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Adopted(AdoptReply, bool);
impl Step for Adopted {
    type Came = ChangeId;
    type Reply = AdoptReply;
    fn go_on(mut self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<AdoptReply> {
        self.0.change = Some(came?);
        self.0.done = true;
        self.0.items[0].archived = self.1;
        Ok(self.0.into())
    }
}
