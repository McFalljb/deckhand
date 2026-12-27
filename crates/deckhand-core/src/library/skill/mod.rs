//! A skill's life, trust in the files beside it, and how often it is used.
//!
//! | Part | |
//! |---|---|
//! | `write` | `skill.write`, `skill.graduate`, `skill.scope`, `skill.remove`, `skill.purge`: every change through `ledger`, keeping all untouched bytes of `SKILL.md` |
//! | `trust` | `skill.trust`, and the one-read check of companion files beside `SKILL.md` ([`load_trusted_assets`]) |
//! | `verify` | inert preview, and reviewed commands in a detached checkout |
//! | `uses` | `skill.record_use`, and [`record_chat_uses`]: counted in the store, once per chat, never written into `SKILL.md` |

pub mod trust;
pub mod uses;
mod verify;
mod write;
pub(super) use verify::Verification;
pub(super) use write::{apply_scope, check_scope_caller};

use deckhand_protocol::{
    authority::{Is, Target},
    caller::{AgentRole, Caller},
    command::library::GrantAction,
    error::{ErrorCode, Refusal},
    id::SkillId,
    policy::{Level, Reach},
};

use super::{DECKHANDS_OWN, Library, head, scan};
use crate::{
    engine::Cx,
    ledger, memory,
    model::{Model, place::Place},
    policy::{self, Policy},
};

pub use trust::{Trusted, VerifiedAsset, VerifiedAssets, load_trusted_assets};
pub use uses::{Uses, record_chat_uses};

/// Validate a `SkillId`'s local name against `head::is_name` (`[a-z0-9][a-z0-9_-]{0,63}`).
pub(super) fn skill_name(skill: &SkillId) -> Result<&str, Refusal> {
    let name = skill.local.as_str();
    if head::is_name(name) { Ok(name) } else { Err(Refusal::new(ErrorCode::BadArguments, format!("`{name}` isn't a valid skill name (use lowercase a-z, 0-9, _ and -, at most 64 characters)."))) }
}

/// The grant item for one skill: `skill:<name>`.
pub(super) fn skill_item(skill: &SkillId) -> ledger::Item {
    let name = skill.local.as_str();
    ledger::Item::new(GrantAction::Skill, name).unwrap_or_else(|_| ledger::Item::new(GrantAction::Skill, "invalid").expect("fallback item"))
}

/// What every command about one skill tells `authority`: whether a saved grant covers it.
pub(super) fn about_skill(cx: &Cx<'_>, skill: &SkillId) -> Result<Target, Refusal> {
    let granted = head::is_name(skill.local.as_str()) && ledger::covers(cx, &skill_item(skill));
    Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted }))
}

/// The folder that holds the user's managed skills.
pub(super) fn skills_root(model: &Model) -> Result<Place, Refusal> {
    model[Library].folders.get(&()).and_then(|folders| folders.skills.clone()).ok_or_else(|| Refusal::new(ErrorCode::NotNow, "Deckhand has no main folder yet, so there is nowhere to keep skills."))
}

pub(super) fn home_or_root(model: &Model) -> Place {
    model.engine.home().cloned().unwrap_or_else(|| Place::new("/").expect("a place"))
}

/// Whether the caller is the local user (or the core acting for them).
pub(super) fn is_local_user(caller: &Caller) -> bool {
    matches!(caller, Caller::UserHere {} | Caller::Core {})
}

/// Whether the caller is any user (local, browser, elsewhere) or core.
pub(super) fn is_user_or_core(caller: &Caller) -> bool {
    caller.is_user() || matches!(caller, Caller::Core {})
}

/// Whether this skill is one of Deckhand's own read-only skills (`deckhand`, `deckhand-atlas`, `peer`).
pub(super) fn is_deckhands_own(skill: &SkillId) -> bool {
    DECKHANDS_OWN.contains(&skill.local.as_str())
}

pub(super) fn refuse_deckhands_own(skill: &SkillId) -> Result<&str, Refusal> {
    let name = skill_name(skill)?;
    if DECKHANDS_OWN.contains(&name) {
        return Err(Refusal::new(ErrorCode::Locked, format!("{name} is one of Deckhand's own skills and can't be changed.")));
    }
    Ok(name)
}

/// The effective permission level that decides whether an agent's skill write is `active` (`Free`) or `draft` (below `Free`).
pub(super) fn caller_level(model: &Model, caller: &Caller) -> Level {
    match caller {
        Caller::UserHere {} | Caller::UserInBrowser { .. } | Caller::UserElsewhere { .. } | Caller::Core {} => Level::Free,
        Caller::Agent { agent, .. } => policy::rights_of(model, agent).filter(|_| agent.machine.is_none()).map_or(Level::Strict, |its| its.level()),
        Caller::Script {} => model[Policy].everywhere().level,
        _ => Level::Strict,
    }
}

/// Whether the caller is Atlas running on this machine with access across projects.
pub(super) fn is_local_atlas(model: &Model, caller: &Caller) -> bool {
    matches!(caller, Caller::Agent { agent, role: AgentRole::Atlas } if agent.machine.is_none() && policy::rights_of(model, agent).is_some_and(memory::looks_after_all))
}

/// Tell the scanner that a skill folder (and its parent `skills/` directory) changed.
pub(super) fn notify_skill_changed(cx: &mut Cx<'_>, skill_dir: &Place) {
    let mut places = vec![skill_dir.clone()];
    if let Some(parent) = skill_dir.folder() {
        places.push(parent);
    }
    // Scanner roots keep the configured path even when the main folder is a link.
    places.extend(skills_root(cx.model).ok());
    scan::changed(cx, &places);
}

/// Clear all stored trust and usage metadata for a skill (on purge or fresh `op=add`, never an undoable removal).
pub(super) fn clear_metadata(cx: &mut Cx<'_>, skill: &SkillId) {
    cx.model[Library].skill_trust.remove(skill);
    uses::clear_for_skill(cx, skill);
}

pub fn check(model: &Model) {
    trust::check(model);
    uses::check(model);
}
