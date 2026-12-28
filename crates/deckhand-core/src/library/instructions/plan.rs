//! Each preview binds every source (including absent ones), the destination and its receipt.
//! Each harness commits separately. The receipt and delivered bytes always go back together.
use super::*;
use crate::model::Model;
use deckhand_protocol::{
    command::agents::Applies,
    which::{OrAll, Place as Where},
};

const BUDGET: usize = 16 * 1024;
/// Give each layer an equal share, redistributing the unused space of short ones.
pub(super) fn deliver(texts: &[&str]) -> (String, bool) {
    let layers: Vec<_> = texts.iter().filter(|t| !t.trim().is_empty()).map(|t| secrets::hidden_with_addresses(t)).collect();
    let mut order: Vec<_> = (0..layers.len()).collect();
    order.sort_by_key(|i| layers[*i].len());
    let mut left = BUDGET - layers.len().saturating_sub(1);
    let mut parts = vec![""; layers.len()];
    let mut cut = false;
    for (n, i) in order.into_iter().enumerate() {
        let t = &layers[i];
        let end = t.floor_char_boundary(left / (layers.len() - n));
        cut |= end < t.len();
        parts[i] = &t[..end];
        left -= end;
    }
    (parts.join("\n"), cut)
}
/// Pure instruction layer resolution shared by `LibraryInstructionPlan` and C7 session delivery (`give`).
pub(in crate::library) struct SessionInstructions {
    pub text: String,
    pub digest: Sha256,
    pub cut: bool,
}
/// Resolve ordered instruction layers using the single redaction, deduplication and 16 KiB fair-share budget.
pub(in crate::library) fn resolve_layers(h: &HarnessId, mode: InstructionMode, layers: &[(LayerKind, Place)], docs: &Documents) -> SessionInstructions {
    let mut texts = vec![];
    let mut seen = vec![];
    for (kind, at) in layers {
        let doc = &docs[at];
        let native = is_native(*kind, h);
        if doc.text.trim().is_empty()
            || (*kind == LayerKind::Shared && mode == InstructionMode::Replace)
            || (*kind == LayerKind::Harness && mode == InstructionMode::Inherit)
            || seen.contains(&doc.hash)
        {
            // Excluded (empty, replaced, inherited, or duplicate of an earlier layer).
        } else {
            seen.push(doc.hash);
            if !native {
                texts.push(doc.text.as_str());
            }
        }
    }
    let (text, cut) = deliver(&texts);
    let digest = Image::of_text(text.as_bytes()).hash();
    SessionInstructions { text, digest, cut }
}
const PREVIEWS: usize = 128;
#[derive(Clone, Debug, PartialEq)]
pub(crate) struct Preview {
    caller: Caller,
    project: Option<ProjectId>,
    harness: HarnessId,
    digest: Sha256,
}
impl Preview {
    fn same(&self, other: &Self) -> bool {
        self.caller == other.caller && self.project == other.project && self.harness == other.harness
    }
    fn remember(self, cx: &mut Cx<'_>) {
        let previews = &mut cx.model[Library].previews;
        if let Some(all) = previews.change(&()) {
            all.retain(|p| !self.same(p));
            if all.len() == PREVIEWS {
                all.remove(0);
            }
            all.push(self);
        } else {
            previews.insert((), vec![self]);
        }
    }
}
pub(crate) fn check(model: &Model) {
    if let Some(all) = model[Library].previews.get(&()) {
        assert!(all.len() <= PREVIEWS);
        for (i, p) in all.iter().enumerate() {
            assert!(!all[..i].iter().any(|it| it.same(p)));
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Sources {
    layers: Vec<(LayerKind, Place)>,
    modes: Place,
    to: Place,
    receipt: Place,
}
fn is_native(kind: LayerKind, h: &HarnessId) -> bool {
    kind == LayerKind::Native || kind == LayerKind::Project && matches!(key(h), "pi" | "codex")
}
impl Sources {
    fn new(cx: &Cx<'_>, project: Option<ProjectId>, h: &HarnessId) -> Result<Self, Refusal> {
        let mut layers = vec![];
        for n in natives(cx)?.into_iter().filter(|n| n.harness == *h && n.account.is_none()) {
            layers.push((LayerKind::Native, n.at));
        }
        let shared = (LayerKind::Shared, file(cx, None)?);
        let reads_project = is_native(LayerKind::Project, h);
        if let Some(project) = project {
            let root = workspace::folder_of(cx.model, project)?;
            let names: &[&str] = match key(h) {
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
        layers.push((LayerKind::Harness, file(cx, Some(h))?));
        let name = project.map_or_else(|| "global".to_owned(), |p| p.to_string());
        let base = inside(cx.model.engine.data(), &format!("v2/instruction-plans/{h}"))?;
        Ok(Self { layers, modes: overrides(cx)?, to: inside(&base, &format!("{name}.md"))?, receipt: inside(&base, &format!("{name}.sha256"))? })
    }
    fn read(&self) -> Read {
        let mut managed = vec![self.modes.clone(), self.to.clone(), self.receipt.clone()];
        let mut native = vec![];
        let mut project = None;
        for (kind, at) in &self.layers {
            if *kind == LayerKind::Project {
                project = at.folder();
            }
            if matches!(*kind, LayerKind::Native | LayerKind::Project) {
                native.push(at.clone());
            } else {
                managed.push(at.clone());
            }
        }
        Read(managed, native, project)
    }
    fn resolve(&self, cx: &Cx<'_>, docs: &Documents, h: &HarnessId) -> Result<(InstructionPlanRow, String), Refusal> {
        let mode = mode(&docs[&self.modes], h, &docs[&file(cx, Some(h))?].text)?;
        let mut layers = vec![];
        let mut conflicts = vec![];
        let mut texts = vec![];
        let mut seen = vec![];
        for (kind, at) in &self.layers {
            let doc = &docs[at];
            let mut delivery = Delivery::Excluded;
            let native = is_native(*kind, h);
            let reason = if doc.text.trim().is_empty() {
                if *kind == LayerKind::Harness && mode == InstructionMode::Replace {
                    conflicts.push(Line::cleaned("Replace has no addition."));
                }
                "Missing or empty"
            } else if *kind == LayerKind::Shared && mode == InstructionMode::Replace {
                "Replaced by harness instructions"
            } else if *kind == LayerKind::Harness && mode == InstructionMode::Inherit {
                "Inherit"
            } else if seen.contains(&doc.hash) {
                conflicts.push(Line::cleaned("Duplicate instructions are delivered only once."));
                "Already delivered"
            } else {
                seen.push(doc.hash);
                if native {
                    delivery = Delivery::Native;
                    "Read by the harness"
                } else {
                    delivery = Delivery::Managed;
                    texts.push(doc.text.as_str());
                    "Delivered by Deckhand"
                }
            };
            layers.push(InstructionLayer { kind: *kind, delivery, bytes: count(doc.text.len()), path: cx.see().host(at), hash: doc.hash, reason: Some(Line::cleaned(reason)) });
        }
        if mode == InstructionMode::Replace && layers.iter().any(|layer| layer.delivery == Delivery::Native) {
            conflicts.push(Line::cleaned("Replace does not disable native instructions."));
        }
        let (text, cut) = deliver(&texts);
        if cut {
            conflicts.push(Line::cleaned("The managed instructions were cut to 16 KiB."));
        }
        let digest = Image::of_text(text.as_bytes()).hash();
        let dest = &docs[&self.to];
        let receipt = &docs[&self.receipt];
        let stamp = evidence(self.layers.iter().map(|(_, at)| &docs[at]).chain([&docs[&self.modes]])).to_string();
        let up_to_date = dest.hash == Some(digest) && receipt.text == stamp;
        let stale = (!up_to_date && (dest.hash.is_some() || receipt.hash.is_some())).then(|| Line::cleaned("The inputs or delivered text changed."));
        let row = InstructionPlanRow {
            harness: h.clone(),
            layers,
            conflicts,
            applies: Applies::NextStart,
            text: Text::new(text).map_err(|_| bad("Invalid instruction text."))?,
            digest,
            up_to_date,
            to: cx.see().host(&self.to),
            written: dest.written,
            change: None,
            stale,
            failed: None,
        };
        Ok((row, stamp))
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Plans {
    project: Option<ProjectId>,
    remaining: Vec<HarnessId>,
    apply: bool,
    rows: Vec<InstructionPlanRow>,
}
impl Plans {
    fn start(cx: &mut Cx<'_>, project: Option<ProjectId>, one: Option<HarnessId>, apply: bool) -> Outcome<InstructionPlanReply> {
        if let Some(p) = project {
            list::can_see_project(cx, p)?;
            workspace::is_listed(cx.model, p)?;
        }
        let remaining = match one {
            Some(h) => vec![harness(h.as_str())?],
            None => HARNESSES.into_iter().rev().map(harness).collect::<Result<_, _>>()?,
        };
        Self { project, remaining, apply, rows: vec![] }.next(cx)
    }
    fn next(mut self, cx: &mut Cx<'_>) -> Outcome<InstructionPlanReply> {
        let Some(h) = self.remaining.pop() else { return Ok(InstructionPlanReply { plans: self.rows }.into()) };
        let sources = Sources::new(cx, self.project, &h)?;
        cx.wait(on::work(sources.read()), Looking(self, h, sources))
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Looking(Plans, HarnessId, Sources);
impl Step for Looking {
    type Came = Documents;
    type Reply = InstructionPlanReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Documents, Refusal>) -> Outcome<InstructionPlanReply> {
        let Self(mut plans, h, src) = self;
        let result = came.and_then(|docs| {
            if Sources::new(cx, plans.project, &h)? != src {
                return Err(stale());
            }
            unheld(cx, &docs)?;
            let (row, stamp) = src.resolve(cx, &docs, &h)?;
            let preview = Preview { caller: cx.caller.clone(), project: plans.project, harness: h.clone(), digest: evidence(docs.values()) };
            if !plans.apply {
                preview.remember(cx);
                plans.rows.push(row);
                return Ok(None);
            }
            if !cx.model[Library].previews.get(&()).is_some_and(|all| all.contains(&preview)) {
                return Err(stale());
            }
            let parts = vec![docs[&src.to].part(Some(row.text.as_str())), docs[&src.receipt].part(Some(&stamp))];
            let pending = (!row.up_to_date).then(|| ledger::change(cx, change(LedgerKind::Prompt, "applied instructions", parts))).transpose()?;
            plans.rows.push(row);
            Ok(pending)
        });
        match result {
            Ok(Some(on)) => cx.wait(on, Applied(plans, src)),
            Ok(None) => plans.next(cx),
            Err(e) if plans.remaining.is_empty() && plans.rows.is_empty() => Err(e),
            Err(e) => {
                plans.rows.push(InstructionPlanRow {
                    harness: h,
                    layers: vec![],
                    conflicts: vec![],
                    applies: Applies::Never,
                    text: Text::new("").expect("empty"),
                    digest: Image::of_text(&[]).hash(),
                    up_to_date: false,
                    to: cx.see().host(&src.to),
                    written: None,
                    change: None,
                    stale: None,
                    failed: Some(Line::cleaned(e.message())),
                });
                plans.next(cx)
            }
        }
    }
}
#[derive(Clone, Debug, PartialEq)]
struct Applied(Plans, Sources);
impl Step for Applied {
    type Came = ChangeId;
    type Reply = InstructionPlanReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<InstructionPlanReply> {
        let row = self.0.rows.last_mut().expect("the pending harness");
        match came {
            Ok(id) => {
                row.change = Some(id);
                row.written = Some(cx.now().wall);
                return cx.wait(on::work(self.1.read()), Verified(self.0, self.1));
            }
            Err(why) => row.failed = Some(Line::cleaned(why.message())),
        }
        self.0.next(cx)
    }
}
/// The ledger guards the two writes, not the read-only inputs. If those changed during the
/// install, report the committed change but never tell the user the installed copy is current.
#[derive(Clone, Debug, PartialEq)]
struct Verified(Plans, Sources);
impl Step for Verified {
    type Came = Documents;
    type Reply = InstructionPlanReply;
    fn go_on(mut self, cx: &mut Cx<'_>, came: Result<Documents, Refusal>) -> Outcome<InstructionPlanReply> {
        let row = self.0.rows.last_mut().expect("the installed harness");
        let check = came.and_then(|docs| {
            if Sources::new(cx, self.0.project, &row.harness)? != self.1 {
                return Err(stale());
            }
            unheld(cx, &docs)?;
            let (now, _) = self.1.resolve(cx, &docs, &row.harness)?;
            if !now.up_to_date || now.digest != row.digest {
                return Err(stale());
            }
            Ok(())
        });
        row.up_to_date = check.is_ok();
        row.stale = check.err().map(|why| Line::cleaned(why.message()));
        self.0.next(cx)
    }
}
impl Handle<Library> for LibraryInstructionPlan {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<InstructionPlanReply> {
        Plans::start(cx, self.project, self.harness, false)
    }
}
impl Handle<Library> for LibraryInstructionApply {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<InstructionPlanReply> {
        let project = match self.place {
            Where::Project(p) => Some(p),
            Where::Default(_) => None,
        };
        let h = match self.which {
            OrAll::This(it) => Some(it.harness),
            OrAll::All(_) => None,
        };
        Plans::start(cx, project, h, true)
    }
}

#[test]
fn the_core_and_window_plan_from_the_same_native_files() {
    let (mut desk, _) = crate::library::proofs::a_desk();
    let user = desk.window();
    let sources = |cx: &mut Cx<'_>| Sources::new(cx, None, &harness("claude").unwrap());
    let core = desk.tries(sources).unwrap();
    desk.does_as(&user, |cx| assert_eq!(sources(cx).unwrap(), core));
}
