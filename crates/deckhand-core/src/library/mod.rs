//! Skills, subagents and instructions: trust, export to each agent, adoption.
//!
//! **The files are the truth, and nothing of them is stored here.** What a worker read last is known to all, and nobody waits for a disk.
//!
//! | Part | |
//! |---|---|
//! | `head` | what a file says of itself, and how one thing in it is changed so that all else stays byte for byte |
//! | `scope` | where something is offered. [`Scope::holds`] is the one rule: harness, project or folder, and model |
//! | `lint` | whether a skill is good enough to be given to an agent |
//! | `scan` | reads the folders, each by itself, and only those that somebody looks at or needs |
//! | `list` | what somebody is told: first what is theirs at all, then all else |
//! | `skill` | a skill's life (`write`), trust in companion files (`trust`), and per-chat use counts (`uses`) |
//!
//! **What others use** is in this file.
//! - **Whoever keeps the main folder and the accounts** says where all of it is: [`reads_from`], again whenever that changes.
//! - **Whoever starts an agent** has the profiles read first ([`needs`], until [`are_ready`]; `News::Read` comes with each look that is over), and
//!   asks [`profile`] then.
//! - **A search** has its skills from [`for_search`].
//! - **Whoever writes a file of the library's** says so: [`changed`].

#[cfg_attr(not(test), expect(dead_code, reason = "whoever changes a profile (C4) writes with it"))]
mod head;
mod lint;
mod list;
#[cfg(test)]
mod proofs;
mod scan;
mod scope;
mod skill;

use deckhand_holder_wire::Moment;
use deckhand_protocol::{
    command::library::ProfileFields,
    error::{ErrorCode, Refusal},
    id::{ProjectId, SkillId},
    text::{HarnessId, Line, Wall},
};

use crate::{
    activity::Account,
    engine::{Cx, Now, UnitNo, command::stubs},
    ledger,
    model::{self, Domain, Model, place::Place, rows::state},
    workspace,
};
pub use list::{Searchable, for_search, library};
use scan::{Root, Stands};
use scope::For;
pub use skill::{Trusted, Uses, VerifiedAsset, VerifiedAssets, load_trusted_assets, record_chat_uses};

state! {
    pub struct Library {
        /// Told: where all of it is.
        folders: Live<(), Folders>,
        roots: Live<Root, Stands>,
        /// The workers that nobody has heard of yet, by what they read and when they were sent: also of a root that leads elsewhere by now.
        workers: Live<(Root, UnitNo), ()>,
        /// Those that somebody has a view of.
        viewed: Live<(), Vec<Root>>,
        /// Trusted companion-file digests for managed skills.
        skill_trust: Kept<SkillId, skill::Trusted> = "skill_trust",
        /// Usage counters for managed skills, never written into `SKILL.md`.
        skill_uses: Kept<SkillId, skill::Uses> = "skill_uses",
        /// Bounded `(chat, skill)` deduplication rows so each skill counts at most once per chat.
        skill_seen_chats: Kept<(String, SkillId), Wall> = "skill_seen_chats",
    }
}
/// Where the library is.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Folders {
    /// The user's skills, each in a folder of its own. `None`: the user has no main folder yet.
    pub skills: Option<Place>,
    /// The user's instructions, with the profiles in `agents`.
    pub instructions: Option<Place>,
    /// What each harness keeps itself, for each of its accounts.
    pub own: Vec<Own>,
}
#[derive(Debug, Clone, PartialEq)]
pub struct Own {
    pub harness: HarnessId,
    /// `None`: the harness's own, and the only one that some have.
    pub account: Option<Account>,
    pub skills: Vec<Place>,
    pub profiles: Vec<Place>,
    /// Deckhand may move what is in there. (Not where the harness wouldn't find it any more, or that others own.)
    pub can_change: bool,
}
impl Own {
    fn folder(&self) -> Option<Place> {
        self.account.as_ref().map(|account| account.folder.clone())
    }
    fn is_of(&self, harness: &HarnessId, account: Option<&Place>) -> bool {
        self.harness == *harness && self.account.as_ref().map(|it| &it.folder) == account
    }
    fn name(&self) -> Option<Line> {
        self.account.as_ref().map(|account| account.name.clone())
    }
}

/// A role that Deckhand comes with. It is where the user begins: they switch it off, edit it, and set it back.
struct Role {
    name: &'static str,
    /// If the user hasn't said anything else.
    is_on: bool,
    only_reads: bool,
}
const ROLES: [Role; 5] = [
    Role { name: "worker", is_on: true, only_reads: false },
    Role { name: "reviewer", is_on: true, only_reads: true },
    Role { name: "researcher", is_on: true, only_reads: true },
    Role { name: "simplifier", is_on: true, only_reads: true },
    Role { name: "explorer", is_on: false, only_reads: true },
];
fn role(name: &str) -> Option<&'static Role> {
    ROLES.iter().find(|it| it.name == name)
}
/// The same among skills.
const STARTING_SKILLS: [&str; 5] = ["delegate", "adversarial-review", "research", "simplify", "worktree-discipline"];
/// These are Deckhand's own: they come with each version as they are, and a file of the user's by such a name is offered to nobody.
const DECKHANDS_OWN: [&str; 3] = ["deckhand", "deckhand-atlas", "peer"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum News {
    /// A look at some of it is over: it can be another now.
    Read,
}
impl Domain for Library {
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(ledger::News::Undone { .. }) = news.of::<ledger::News>() {
            let mut places = Vec::new();
            if let Some(folders) = cx.model[Library].folders.get(&()) {
                places.extend(folders.skills.clone());
                places.extend(folders.own.iter().flat_map(|own| own.skills.iter().cloned()));
            }
            if !places.is_empty() {
                scan::changed(cx, &places);
            }
        }
        match news.of() {
            Some(workspace::News::OnDisk(folders)) => scan::changed(cx, folders),
            Some(workspace::News::Stands { .. }) => scan::stand_otherwise(cx),
            _ => {}
        }
    }
    fn next(model: &Model, _: Now) -> Option<Moment> {
        scan::next(model)
    }
    fn due(cx: &mut Cx<'_>) {
        scan::due(cx);
    }
    fn check(model: &Model) {
        scan::check(model);
        skill::check(model);
    }
}

// ---- what others tell

/// Where all of it is, in place of what was said before. What was read elsewhere is forgotten, and what is still being read there counts no more.
pub fn reads_from(cx: &mut Cx<'_>, folders: Folders) {
    scan::reads_from(cx, folders);
}
/// Something changed right in these folders: whoever did it here says so.
pub fn changed(cx: &mut Cx<'_>, folders: &[Place]) {
    scan::changed(cx, folders);
}

// ---- what others ask

/// Has read what a start in this project goes by, unless somebody is at it already.
pub fn needs(cx: &mut Cx<'_>, project: Option<ProjectId>) {
    let roots = for_a_start(cx.model, project).unwrap_or_else(|| vec![Root::Instructions]);
    let new: Vec<_> = roots.into_iter().filter(|root| cx.model[Library].roots.get(root).is_none_or(|it| !it.is_being_read())).collect();
    scan::want(cx, &new);
}
/// Whether that is over, as far as anybody can read it. As long as nobody can tell what stands for the project (`workspace::main_of`), it
/// isn't: ask [`needs`] again after `workspace::News::Stands`.
pub fn are_ready(model: &Model, project: Option<ProjectId>) -> bool {
    for_a_start(model, project).is_some_and(|roots| roots.iter().all(|root| model[Library].roots.get(root).is_some_and(|it| !it.is_being_read())))
}
/// `None`: nobody can tell yet what the project says for itself.
fn for_a_start(model: &Model, project: Option<ProjectId>) -> Option<Vec<Root>> {
    let own = project.map(|project| workspace::main_of(model, project).cloned().map(Root::Project).ok_or(())).transpose().ok()?;
    Some([Root::Instructions].into_iter().chain(own).filter(|root| scan::is_there(model, root)).collect())
}

/// A profile, as it counts for this harness in this project.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub role: Line,
    /// One of Deckhand's own, changed or not.
    pub builtin: bool,
    pub fields: ProfileFields,
}
/// The one that an agent starts with. It is one that this harness is offered in this project, or none. `runs_on`: the model that it will have,
/// as far as somebody has said, since Pi on one of Antigravity's is offered what that is. **`not_now`, as long as anything can change the
/// answer** that somebody has yet to read: [`needs`].
pub fn profile(model: &Model, harness: &HarnessId, project: Option<ProjectId>, runs_on: Option<&Line>, role: &Line) -> Result<Profile, Refusal> {
    if project.is_some_and(|project| workspace::main_of(model, project).is_none()) {
        return Err(Refusal::new(ErrorCode::NotNow, "Nobody can tell yet which profiles this project has. Try it again."));
    }
    list::for_a_start(model, &For::new(model, Some(harness), project, None, runs_on), role)
}

stubs! {
    Library;
    library: SkillVerify SkillAdopt
        AgentProfileSet AgentProfileCreate AgentProfileClone AgentProfileRemove AgentProfileArchive AgentProfilePurge AgentProfileAdopt LibraryInstructions
        LibraryInstructionsSet LibraryInstructionsAdopt LibraryInstructionPlan LibraryInstructionApply LibraryTools LibraryToolActivate LibraryToolPolicy
        LibraryPromptCreate LibraryTemplateSave LibraryTemplateApply LibraryTemplateSync LibraryTemplateUnlink LibraryAdoptions LibraryAdoptionRestore
        LibraryAdoptionPurge;
}
