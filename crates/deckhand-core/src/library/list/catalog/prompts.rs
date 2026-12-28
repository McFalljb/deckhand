//! Prompt sources are fixed by the owning project and account, never by a caller-supplied path.
use super::*;
use crate::activity;
use crate::engine::io::{
    Effect, Outside, Pool, Work,
    files::{Inside, Kind, Last, Reach as Depth},
};
use deckhand_protocol::caller::Caller;
use sha2::Digest as _;
use std::{collections::BTreeSet, time::Duration};

pub(in crate::library) const BUNDLED: [(&str, &str); 4] = [
    ("delegate", include_str!("../../../../../../schema/v2/agent/pi/prompts/delegate.md")),
    ("research", include_str!("../../../../../../schema/v2/agent/pi/prompts/research.md")),
    ("review", include_str!("../../../../../../schema/v2/agent/pi/prompts/review.md")),
    ("simplify", include_str!("../../../../../../schema/v2/agent/pi/prompts/simplify.md")),
];
fn directory(cx: &Cx<'_>, p: Option<ProjectId>) -> Result<Place, Refusal> {
    match p {
        Some(p) => {
            listed(cx, &ToolPlace::Project(p))?;
            inside(workspace::folder_of(cx.model, p)?, ".deckhand/prompts")
        }
        None => inside(&folder(cx)?, "prompts"),
    }
}
#[derive(Default, Clone, Debug, PartialEq)]
pub(super) struct Prompts(BTreeSet<(Option<ProjectId>, Option<HarnessId>, Place)>);
impl Prompts {
    pub fn add(&mut self, cx: &Cx<'_>, reader: &Reader<'_>) -> Result<(), Refusal> {
        self.0.insert((None, None, directory(cx, None)?));
        if let Some(p) = reader.project {
            self.0.insert((Some(p), None, directory(cx, Some(p))?));
        }
        for own in owns(cx.model).filter(|o| reader.has_own(o) && (reader.only().is_some() || o.account.is_none())) {
            let name = match own.harness.as_str() {
                "pi" => "prompts",
                "claude" => "commands",
                _ => continue,
            };
            if let Some(dir) = own.folder().or_else(|| own.skills.first().and_then(Place::folder)) {
                self.0.insert((None, Some(own.harness.clone()), inside(&dir, name)?));
            }
            if let Some(p) = reader.project {
                self.0.insert((Some(p), Some(own.harness.clone()), inside(workspace::folder_of(cx.model, p)?, &format!(".{}/{name}", own.harness))?));
            }
        }
        Ok(())
    }
}
pub(super) struct Prompt {
    pub name: String,
    pub at: Place,
    pub project: Option<ProjectId>,
    pub native: Option<HarnessId>,
    pub hash: Sha256,
}
/// The worktree-relative subfolder is only usable after the worker verifies the checkout and physical path.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Execution {
    owner: Place,
    folder: Place,
    pub main: Place,
}
impl Execution {
    pub fn of(cx: &Cx<'_>, project: ProjectId) -> Result<Option<Self>, Refusal> {
        let Caller::Agent { agent, .. } = cx.caller else { return Ok(None) };
        let owner = workspace::folder_of(cx.model, project)?;
        let Some(folder) = activity::agents(&cx.see()).and_then(|rows| rows.0.get(agent)?.folder.clone()).and_then(|f| Place::new(f.as_str()).ok()) else { return Ok(None) };
        if owner == &folder {
            return Ok(None);
        }
        let way = owner.way_to(&folder).ok_or_else(stale)?;
        let main = inside(workspace::main_of(cx.model, project).ok_or_else(stale)?, way)?;
        Ok(Some(Self { owner: owner.clone(), folder, main }))
    }
}
/// A change (including Undo) while roots were scanned invalidates their choices.
#[derive(Debug, PartialEq)]
pub(super) struct Check(pub Prompts, pub Read, pub Option<Execution>);
impl Work for Check {
    type Made = (Vec<Prompt>, Documents);
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);
    fn work(self, outside: &mut dyn Outside) -> Result<Self::Made, Refusal> {
        let files = outside.files();
        let mut all = vec![];
        let Check(Prompts(dirs), read, execution) = self;
        if let Some(exec) = execution {
            let found = files.at(&exec.folder, Last::Followed)?;
            if found.real != exec.folder || found.is.is_none_or(|it| it.kind != Kind::Folder) || !workspace::WorksIn::look(files, &exec.owner).is_same(&workspace::WorksIn::look(files, &exec.folder)) {
                return Err(stale());
            }
        }
        for (project, native, dir) in dirs {
            let found = files.at(&dir, Last::Itself)?;
            let Some(item) = found.is else { continue };
            if native.is_some() && (found.real != dir || item.kind == Kind::Link) {
                continue;
            }
            if found.real != dir || item.kind != Kind::Folder {
                return Err(bad("Unsafe prompt folder."));
            }
            let listed = files.list(&dir, &Depth { entries: 1024, depth: 0, enters: &|_| false })?;
            if listed.item.at != dir || listed.inside != Inside::All {
                return Err(bad("Cannot list this prompt folder completely."));
            }
            for e in listed.entries {
                let Some(name) = e.way.text().and_then(|n| n.strip_suffix(".md")).filter(|n| head::is_name(n)) else { continue };
                let at = inside(&dir, &format!("{name}.md"))?;
                if e.is.kind != Kind::File || e.is.names != 1 || e.is.size > 256 * 1024 || files.is_secret(&at) {
                    continue;
                }
                let Ok(read) = files.read_to_remember(&at, Some(&dir), 256 * 1024) else { continue };
                if read.cut || read.is.is.names != 1 {
                    continue;
                }
                let hash = Sha256(sha2::Sha256::digest(&read.bytes).into());
                if all.len() >= 4096 {
                    return Err(bad("Too many prompts."));
                }
                all.push(Prompt { name: name.into(), at, project, native: native.clone(), hash });
            }
        }
        Ok((all, read.work(outside)?))
    }
}
fn destination(cx: &Cx<'_>, cmd: &LibraryPromptCreate) -> Result<Place, Refusal> {
    if !head::is_name(cmd.name.as_str()) || !matches!(cmd.harness.as_str(), "pi" | "claude") {
        return Err(bad("Choose a lowercase prompt slug for Pi or Claude."));
    }
    let p = match &cmd.scope {
        ProfileScope::Everywhere(_) => None,
        ProfileScope::Project(it) => Some(it.project),
    };
    inside(&directory(cx, p)?, &format!("{}.md", cmd.name))
}
impl Handle<Library> for LibraryPromptCreate {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        destination(cx, self)?;
        Ok(library_item())
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<PromptReply> {
        let at = destination(cx, &self)?;
        let scope = match &self.scope {
            ProfileScope::Everywhere(_) => OrAll::ALL,
            ProfileScope::Project(it) => OrAll::This(ToolScope { projects: NonEmpty::new(vec![it.project]), folders: None, harnesses: None, models: None }),
        };
        let name = self.name.clone();
        let proposal = ledger::propose(
            cx,
            Proposed {
                kind: Line::new("prompt").unwrap(),
                summary: Words::new(&format!("{} {name}", Self::NAME.about())),
                why: None,
                preview: None,
                target: Some(Words::new(name.as_str())),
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
        Ok(PromptReply { path: at.told(), change: None, proposal: Some(proposal) }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<PromptReply> {
        let at = destination(cx, &self)?;
        cx.wait(on::work(Read::managed(vec![at])), Create(self))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Create(LibraryPromptCreate);
impl Step for Create {
    type Came = Documents;
    type Reply = PromptReply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Documents, Refusal>) -> Outcome<PromptReply> {
        let cmd = self.0;
        let at = destination(cx, &cmd)?;
        let docs = came?;
        let doc = docs.get(&at).ok_or_else(stale)?;
        if doc.hash.is_some() {
            return Err(Refusal::new(ErrorCode::AlreadyExists, "A prompt of this name already exists."));
        }
        let text = if let Some(from) = cmd.from {
            if !matches!(cmd.scope, ProfileScope::Everywhere(_)) || cmd.harness.as_str() != "pi" || from.as_str() != format!("prompt:pi:{}", cmd.name) {
                return Err(bad("Only a bundled Pi prompt of the same name can be copied."));
            }
            BUNDLED.iter().find(|(name, _)| *name == cmd.name.as_str()).ok_or_else(unknown)?.1
        } else {
            ""
        };
        let on = ledger::change(cx, change(LedgerKind::Prompt, "created prompt", vec![doc.part(Some(text))]))?;
        cx.wait(on, Created(at))
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Created(Place);
impl Step for Created {
    type Came = ChangeId;
    type Reply = PromptReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<PromptReply> {
        Ok(PromptReply { path: self.0.told(), change: Some(came?), proposal: None }.into())
    }
}
