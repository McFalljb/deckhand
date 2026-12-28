//! Skill usage counters, stored in the core's store and never written into `SKILL.md`.
//!
//! - Counted at most once per chat per skill (`skill_seen_chats`, bounded and evicted oldest-first).
//! - Never edits `SKILL.md` and never auto-graduates a `draft` skill (§3.16 E).
//! - An agent or remote caller cannot claim the user asked for it (`asked_by_user: true`).
//! - Transcript readers and hooks can record observed managed-skill uses through [`record_chat_uses`].

use std::time::Duration;

use deckhand_protocol::{
    caller::Caller,
    command::{
        desk::Done,
        library::{SkillRecordUse, SkillStatus},
    },
    error::{ErrorCode, Refusal},
    id::SkillId,
    number::Count,
    text::Wall,
};
use serde::{Deserialize, Serialize};

use super::{
    super::{
        Library,
        head::{self, Head, Of},
        scan::Root,
    },
    home_or_root, is_deckhands_own, is_local_user, refuse_deckhands_own, skills_root,
};
use crate::{
    activity,
    engine::{
        Cx, Handle, Outcome, Step,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, Last},
        },
        on,
    },
    ledger,
    model::{Model, place::Place},
    views::See,
};

/// Upper bound on `(chat, skill)` deduplication rows kept in the store.
pub const SEEN_CHATS_MAX: usize = 4_096;
const SKILL_READ_MAX: usize = 256 * 1024;

/// Usage summary for one managed skill, stored in `Library::skill_uses`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Uses {
    pub count: u64,
    pub last_used: Wall,
}

/// What `list.rs` reads for one skill row.
pub fn uses_of(model: &Model, skill: &SkillId) -> (Count, Option<Wall>) {
    match model[Library].skill_uses.get(skill) {
        Some(uses) => (Count::new(uses.count).unwrap_or(Count::MAX), Some(uses.last_used)),
        None => (Count::default(), None),
    }
}

/// Remove stored usage and chat-deduplication rows for one skill.
pub(super) fn clear_for_skill(cx: &mut Cx<'_>, skill: &SkillId) {
    cx.model[Library].skill_uses.remove(skill);
    cx.model[Library].skill_seen_chats.remove_each(|(_, seen_skill), _| seen_skill == skill);
}

/// Public seam for transcript readers and hooks to record managed-skill uses observed in a chat.
///
/// Deduplicates at most once per `(chat, skill)` pair, skips Deckhand's own skills, unknown/archived
/// skills, and skills with an open ledger change. Never touches `SKILL.md` and never auto-graduates drafts.
/// Returns the number of skills whose usage count incremented.
pub fn record_chat_uses(cx: &mut Cx<'_>, chat: &str, skills: &[SkillId]) -> usize {
    let chat = chat.trim();
    if chat.is_empty() || skills.is_empty() {
        return 0;
    }
    let root = cx.model[Library].folders.get(&()).and_then(|folders| folders.skills.clone());
    let mut recorded = 0;
    for skill in skills {
        if is_deckhands_own(skill) {
            continue;
        }
        let Some(known) = cx.model[Library].roots.get(&Root::Skills).and_then(|stands| stands.holds.skills.get(&skill.to_string())) else {
            continue;
        };
        let Some(file) = known.file.as_deref() else { continue };
        if file.says.status == SkillStatus::Archived {
            continue;
        }
        let skill_dir = root.as_ref().and_then(|root| root.inside(&skill.to_string()));
        if ledger::is_open(cx.model, &file.at) || skill_dir.as_ref().is_some_and(|dir| ledger::is_open(cx.model, dir)) {
            continue;
        }
        if record_once(cx, Some(chat), skill) {
            recorded += 1;
        }
    }
    recorded
}

/// Record one use of `skill`, deduplicating by `chat` when present.
/// Returns `true` if the counter incremented, `false` if this `(chat, skill)` was already counted.
fn record_once(cx: &mut Cx<'_>, chat: Option<&str>, skill: &SkillId) -> bool {
    let now = cx.now().wall;
    if let Some(chat) = chat {
        let key = (chat.to_string(), skill.clone());
        if cx.model[Library].skill_seen_chats.get(&key).is_some() {
            return false;
        }
        cx.model[Library].skill_seen_chats.insert(key, now);
        evict_oldest_seen(cx);
    }
    let next = match cx.model[Library].skill_uses.get(skill) {
        Some(prev) => Uses { count: prev.count.saturating_add(1), last_used: now },
        None => Uses { count: 1, last_used: now },
    };
    cx.model[Library].skill_uses.insert(skill.clone(), next);
    true
}

fn evict_oldest_seen(cx: &mut Cx<'_>) {
    while cx.model[Library].skill_seen_chats.len() > SEEN_CHATS_MAX {
        let oldest = cx.model[Library].skill_seen_chats.iter().min_by_key(|(key, at)| (**at, key.0.as_str(), key.1.to_string())).map(|(key, _)| key.clone());
        match oldest {
            Some(key) => {
                cx.model[Library].skill_seen_chats.remove(&key);
            }
            None => break,
        }
    }
}

/// Derive a stable per-chat deduplication key for an agent caller (or `None` for explicit local-user calls).
fn chat_key_for_caller(model: &Model, caller: &Caller) -> Option<String> {
    let Caller::Agent { agent, .. } = caller else { return None };
    let see = See { model, who: &Caller::Core {}, client: None };
    let conv = activity::agents(&see).and_then(|table| table.0.get(agent).and_then(|row| row.conversation.clone()));
    Some(match conv {
        Some(conv) => format!("conv:{conv}"),
        None => format!("agent:{agent}"),
    })
}

#[derive(Debug, Clone, PartialEq)]
struct LookForUse {
    root: Place,
    skill: SkillId,
    home: Place,
}

#[derive(Debug, Clone, PartialEq)]
struct LookedUse {
    dir: Place,
    file: Place,
    status: SkillStatus,
}

impl Work for LookForUse {
    type Made = LookedUse;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(15);

    fn work(self, outside: &mut dyn Outside) -> Result<LookedUse, Refusal> {
        let files = outside.files();
        let found_root = files.at(&self.root, Last::Followed)?;
        let Some(root_is) = found_root.is else {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {}.", self.skill)));
        };
        if root_is.kind != Kind::Folder {
            return Err(Refusal::new(ErrorCode::WrongKind, "The skills folder isn't a folder."));
        }
        let dir = found_root.real.inside(self.skill.local.as_str()).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        let found_dir = files.at(&dir, Last::Itself)?;
        let Some(dir_is) = found_dir.is else {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {}.", self.skill)));
        };
        if dir_is.kind == Kind::Link {
            return Err(Refusal::new(ErrorCode::NotReadable, format!("{} is a link, and no skill is read through one.", self.skill)));
        }
        if dir_is.kind != Kind::Folder {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {}.", self.skill)));
        }
        let file = found_dir.real.inside("SKILL.md").expect("SKILL.md inside dir");
        let found_file = files.at(&file, Last::Itself)?;
        let Some(file_is) = found_file.is else {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {}.", self.skill)));
        };
        if file_is.kind == Kind::Link {
            return Err(Refusal::new(ErrorCode::NotReadable, format!("{}/SKILL.md is a link, and no skill is read through one.", self.skill)));
        }
        let read = files.read_to_remember(&file, Some(&found_dir.real), SKILL_READ_MAX)?;
        let text = String::from_utf8(read.bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, format!("{} is no text.", file.name())))?;
        Head::read(&text, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("{} has an unreadable head: {why}", self.skill)))?;
        let says = head::SkillSays::read(&text, &self.home);
        Ok(LookedUse { dir: found_dir.real, file: read.is.at, status: says.status })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RecordUseStep {
    skill: SkillId,
    chat: Option<String>,
}

impl Handle<Library> for SkillRecordUse {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let name = refuse_deckhands_own(&self.skill)?;
        if self.asked_by_user == Some(true) && !is_local_user(cx.caller) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user at this machine can record a skill use as asked by the user."));
        }
        let root = skills_root(cx.model)?;
        let dir = root.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        if ledger::is_open(cx.model, &dir) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
        }
        let work = LookForUse { root, skill: self.skill.clone(), home: home_or_root(cx.model) };
        let chat = chat_key_for_caller(cx.model, cx.caller);
        cx.wait(on::work(work), RecordUseStep { skill: self.skill, chat })
    }
}

impl Step for RecordUseStep {
    type Came = LookedUse;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<LookedUse, Refusal>) -> Outcome<Done> {
        let looked = came?;
        if ledger::is_open(cx.model, &looked.dir) || ledger::is_open(cx.model, &looked.file) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
        }
        if looked.status == SkillStatus::Archived {
            return Err(Refusal::new(ErrorCode::NotNow, format!("Skill {} is archived and its uses aren't counted.", self.skill)));
        }
        record_once(cx, self.chat.as_deref(), &self.skill);
        Ok(Done {}.into())
    }
}

pub(super) fn check(model: &Model) {
    let lib = &model[Library];
    assert!(lib.skill_seen_chats.len() <= SEEN_CHATS_MAX, "skill_seen_chats exceeded bound: {}", lib.skill_seen_chats.len());
    for (skill, uses) in lib.skill_uses.iter() {
        assert!(!is_deckhands_own(skill), "Deckhand's own skill {skill} must not have stored uses");
        assert!(uses.count > 0, "stored uses for {skill} must be positive");
    }
}

/// Previously counted uses, separate from trust and activation. Never replay them as new activity.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct UsageHistory {
    pub counts: std::collections::BTreeMap<SkillId, Uses>,
    pub seen: std::collections::BTreeMap<(String, SkillId), Wall>,
}
pub fn brings_usage(cx: &mut Cx<'_>, history: UsageHistory) -> Result<(), Refusal> {
    let lib = &mut cx.model[Library];
    if !lib.skill_uses.is_empty() || !lib.skill_seen_chats.is_empty() || lib.skill_uses.has_unread() || lib.skill_seen_chats.has_unread() {
        return Err(Refusal::new(ErrorCode::AlreadyExists, "Skill usage already exists."));
    }
    if history.seen.len() > SEEN_CHATS_MAX
        || history.counts.iter().any(|(id, row)| row.count == 0 || is_deckhands_own(id))
        || history.seen.keys().any(|(chat, id)| chat.trim().is_empty() || is_deckhands_own(id))
    {
        return Err(Refusal::new(ErrorCode::BadArguments, "Invalid skill usage history."));
    }
    for (id, uses) in history.counts {
        lib.skill_uses.insert(id, uses);
    }
    for (key, at) in history.seen {
        lib.skill_seen_chats.insert(key, at);
    }
    check(cx.model);
    Ok(())
}
pub fn stored_usage(model: &Model) -> UsageHistory {
    let lib = &model[Library];
    UsageHistory { counts: lib.skill_uses.iter().map(|(k, v)| (k.clone(), v.clone())).collect(), seen: lib.skill_seen_chats.iter().map(|(k, v)| (k.clone(), *v)).collect() }
}
