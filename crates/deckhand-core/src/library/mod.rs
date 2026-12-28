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
//! | `document` | checked text reads for the editor, planner and catalog |
//! | `instructions` | editing, adoption and per-harness plans with evidence |
//! | `list::catalog` | resolved tools and the changes to choices, prompts and setup templates |
//! | `adopt` | reviews, moves and restores of harness files, with a receipt in the ledger commit |
//! | `profile` | the starting points and changes to the user's and projects' profiles |
//! | `list` | what somebody is told: first what is theirs at all, then all else |
//! | `skill` | a skill's life (`write`), trust in companion files (`trust`), and per-chat use counts (`uses`) |
//! | `give` | per-session delivery: one `Given` per launch, five pure exporters, verified staging and agent-reported `Loaded` |
//!
//! **What others use** is in this file.
//! - **Whoever keeps the main folder and the accounts** says where all of it is: [`reads_from`], again whenever that changes.
//! - **Whoever starts an agent** has the profiles read first ([`needs`], until [`are_ready`]; `News::Read` comes with each look that is over), and
//!   asks [`profile`] then.
//! - **A search** has its skills from [`for_search`].
//! - **Whoever writes a file of the library's** says so: [`changed`].

mod adopt;
mod document;
mod give;
#[cfg_attr(not(test), expect(dead_code, reason = "whoever changes a profile (C4) writes with it"))]
mod head;
mod instructions;
mod lint;
mod list;
mod profile;
#[cfg(test)]
mod proofs;
mod scan;
mod scope;
mod skill;

use deckhand_holder_wire::{ChildKey, Moment};
use deckhand_protocol::{
    activity::ActivityState,
    command::library::ProfileFields,
    error::{ErrorCode, Refusal},
    id::{AdoptionId, AgentId, ChangeId, ProjectId, SkillId},
    text::{HarnessId, Line, Wall},
};

use crate::{
    activity::{self, Account},
    engine::{Cx, Now, UnitNo},
    launch, ledger,
    model::{self, Domain, Model, place::Place, rows::state},
    workspace,
};
pub use give::{
    ExportFile, ExportPlan, GatherGive, GatheredGive, GiveRequest, GiveScope, Given, GivenInstructions, GivenProfile, GivenPrompt, GivenSkill, HARNESS_DIFFERENCES, HarnessDiffRow, LaunchDelivery,
    LiveMount, LoadedReport, Omission, PendingMount, ProfileOrigin, Reserved, StageGive, StageReservationId, StagedGive, TMP_GRACE_SECS, VerifiedDelivery, VerifyDelivery, export_given,
    forget_session, gather_for_launch, note_loaded, pin_delivery, preview_profile_export, release_stage, resolve_given, stage_for_launch, verify_for_handoff,
};
pub use list::{Searchable, for_search, library};
use profile::{ROLES, role};
use scan::{Root, Stands};
use scope::For;
pub use skill::uses::{SEEN_CHATS_MAX, UsageHistory, brings_usage, stored_usage};
pub use skill::{Trusted, Uses, VerifiedAsset, VerifiedAssets, is_deckhands_own, load_trusted_assets, record_chat_uses};

state! {
    pub struct Library {
        /// Told: where all of it is.
        folders: Live<(), Folders>,
        /// Last instruction previews; a stale or evicted preview never authorizes a write.
        previews: Live<(), Vec<instructions::Preview>>,
        roots: Live<Root, Stands>,
        /// The workers that nobody has heard of yet, by what they read and when they were sent: also of a root that leads elsewhere by now.
        workers: Live<(Root, UnitNo), ()>,
        /// Those that somebody has a view of.
        viewed: Live<(), Vec<Root>>,
        adoptions: Kept<AdoptionId, adopt::Backup> = "adoptions",
        receipts: Live<ChangeId, adopt::Receipt>,
        verified: Live<(SkillId, ProjectId), skill::Verification>,
        /// Trusted companion-file digests for managed skills.
        skill_trust: Kept<SkillId, skill::Trusted> = "skill_trust",
        /// Usage counters for managed skills, never written into `SKILL.md`.
        skill_uses: Kept<SkillId, skill::Uses> = "skill_uses",
        /// Bounded `(chat, skill)` deduplication rows so each skill counts at most once per chat.
        skill_seen_chats: Kept<(String, SkillId), Wall> = "skill_seen_chats",
        /// Monotonic revision bumped on library folder, ledger, and workspace changes to invalidate stale launch snapshots.
        give_revision: Live<(), u64>,
        /// Monotonic reservation sequence binding each staged launch reservation to a single `VerifiedDelivery` handoff.
        give_reservation_seq: Live<(), u64>,
        /// In-flight staged directories reserved between `stage_for_launch` and `pin_delivery`/`release_stage`.
        pending_mounts: Live<give::StageReservationId, give::PendingMount>,
        /// One per child, committed with its launch. An older writer can outlive its agent's replacement.
        live_mounts: Kept<ChildKey, give::LiveMount> = "library_mounts",
        /// Verified agent reports matching a live mount's exact digest (`ToolState::Loaded`).
        loaded_reports: Live<AgentId, give::LoadedReport>,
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
    /// `None` for a harness without accounts. Keep the folder even for its default account.
    pub account: Option<Account>,
    pub is_default: bool,
    /// Discovery only: adoption and removal must never gain a writable root from this.
    pub shared_skills: Option<Place>,
    pub skills: Vec<Place>,
    pub profiles: Vec<Place>,
    /// Deckhand may move what is in there. (Not where the harness wouldn't find it any more, or that others own.)
    pub can_change: bool,
}
impl Own {
    fn discovered_skills(&self) -> impl Iterator<Item = &Place> {
        self.skills.iter().chain(&self.shared_skills)
    }
    fn folder(&self) -> Option<Place> {
        self.account.as_ref().map(|account| account.folder.clone())
    }
    fn home_dir(&self) -> Option<Place> {
        if let Some(account) = &self.account {
            return Some(account.folder.clone());
        }
        // A shared skills directory isn't a second home. The profiles folder still identifies the first.
        let dir = self.skills.first().or_else(|| self.profiles.first())?.folder()?;
        if self.harness.as_str() == "antigravity" && dir.name() == "antigravity" { dir.folder() } else { Some(dir) }
    }
    fn is_of(&self, harness: &HarnessId, account: Option<&Place>) -> bool {
        self.harness == *harness && self.account.as_ref().map(|it| &it.folder) == account
    }
    fn name(&self) -> Option<Line> {
        self.account.as_ref().map(|account| account.name.clone())
    }
}

/// Pi can shadow a managed skill only if the launcher leaves native discovery enabled.
fn pi_native_skills_active(harness: &HarnessId, policy: &deckhand_protocol::command::library::ManagedOnly, is_atlas: bool) -> bool {
    harness.as_str() == "pi" && (is_atlas || !policy.on)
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
    fn start(cx: &mut Cx<'_>) {
        let mounts = &cx.model[Library].live_mounts;
        let gone: Vec<_> = mounts.iter().map(|(child, _)| *child).chain(mounts.unread()).filter(|child| launch::may_run(cx.model, *child) == launch::MayRun::No).collect();
        for child in gone {
            give::gone(cx, child);
        }
    }
    fn hear(cx: &mut Cx<'_>, news: &model::News) {
        if let Some(event) = news.of::<ledger::News>() {
            adopt::hear(cx, event);
        }
        if let Some(crate::ledger::News::Changed(id)) = news.of() {
            give::bump_revision(cx);
            scan::profiles_changed(cx, *id);
        }
        if let Some(ledger::News::Undone { .. }) = news.of::<ledger::News>() {
            give::bump_revision(cx);
            let mut places = Vec::new();
            if let Some(folders) = cx.model[Library].folders.get(&()) {
                places.extend(folders.skills.clone());
                places.extend(folders.own.iter().flat_map(|own| own.discovered_skills().cloned()));
            }
            if !places.is_empty() {
                scan::changed(cx, &places);
            }
        }
        match news.of() {
            Some(workspace::News::OnDisk(folders)) => {
                give::bump_revision(cx);
                scan::changed(cx, folders);
            }
            Some(workspace::News::Stands { .. }) => {
                give::bump_revision(cx);
                scan::stand_otherwise(cx);
            }
            Some(workspace::News::Added(_) | workspace::News::Moved { .. } | workspace::News::Gone(_)) => {
                give::bump_revision(cx);
            }
            _ => {}
        }
        if let Some(launch::News::Gone(child)) = news.of() {
            give::gone(cx, *child);
        }
        match news.of::<activity::News>() {
            Some(activity::News::Gone(agent)) | Some(activity::News::Changed { agent, to: ActivityState::Exited(_), .. }) => {
                give::forget_session(cx, *agent);
            }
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
        instructions::check(model);
        adopt::check(model);
        give::check(model);
    }
}

// ---- what others tell

/// Setup owns Main and publishes Chats to workspace. Each native library belongs to the account folder, not its label.
pub(crate) fn publish_roots(cx: &mut Cx<'_>, main: Option<&Place>, homes: Vec<(HarnessId, Option<Account>, Option<Place>, bool)>) {
    let mut own = Vec::new();
    let private_profiles = cx.model.engine.data().inside("antigravity/profiles");
    let shared = cx.model.engine.home().and_then(|home| home.inside(".agents/skills"));
    for (harness, account, home, is_default) in homes {
        // These profiles contain private account state, not user-editable library roots.
        if home.as_ref().is_some_and(|home| private_profiles.as_ref().is_some_and(|dir| dir.way_to(home).is_some())) {
            continue;
        }
        let (skills, profiles) = match harness.as_str() {
            "antigravity" => ("antigravity/skills", "antigravity/agents"),
            "claude" | "codex" | "copilot" | "pi" => ("skills", "agents"),
            _ => continue,
        };
        let can_change = harness.as_str() != "copilot";
        let shared_skills = shared.clone().filter(|_| matches!(harness.as_str(), "pi" | "codex"));
        let skills = home.as_ref().and_then(|home| home.inside(skills)).filter(|at| Some(at) != shared.as_ref()).into_iter().collect();
        own.push(Own { harness, account, is_default, shared_skills, skills, profiles: home.and_then(|home| home.inside(profiles)).into_iter().collect(), can_change });
    }
    reads_from(cx, Folders { skills: main.and_then(|at| at.inside("skills")), instructions: main.and_then(|at| at.inside("instructions")), own });
}
/// Where all of it is, in place of what was said before. What was read elsewhere is forgotten, and what is still being read there counts no more.
pub fn reads_from(cx: &mut Cx<'_>, folders: Folders) {
    scan::reads_from(cx, folders);
}
/// Something changed right in these folders: whoever did it here says so.
pub fn changed(cx: &mut Cx<'_>, folders: &[Place]) {
    give::bump_revision(cx);
    scan::changed(cx, folders);
}

// ---- what others ask

/// A listed project can supply its own tools even before the user chooses Main.
pub(crate) fn managed(model: &Model, project: Option<ProjectId>, harness: &HarnessId) -> bool {
    list::supported_harness(harness).is_ok() && model[Library].folders.get(&()).is_some_and(|roots| project.is_some() || roots.skills.is_some() || roots.instructions.is_some())
}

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
