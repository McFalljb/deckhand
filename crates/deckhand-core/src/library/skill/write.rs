//! A skill's life: `skill.write`, `skill.graduate`, `skill.scope`, `skill.remove`, `skill.purge`.
//!
//! - Every file mutation runs non-blocking on workers and commits through `ledger::change_item`.
//! - Every edit of `SKILL.md` goes through `Head::with` / `Head::with_body` / `Head::without_prefix`
//!   so untouched keys, comments, quoting, and order stay byte-for-byte.
//! - Lock checks, `memory::is_harmless`, and `lint::problems` hold on `Free` too (including `unarchive`).
//! - On `Balanced` (below `Free`), agent writes become `draft` and ring a `NoticeKind::Agent` notice.

use std::time::Duration;

use deckhand_protocol::{
    authority::Target,
    caller::Caller,
    command::{
        Command, CommandArgs,
        desk::{Done, NoticeKind},
        library::{AdoptReply, AdoptRow, LedgerKind, SkillGraduate, SkillOp, SkillPurge, SkillRemove, SkillReply, SkillScope, SkillStatus, SkillWrite, ToolScope},
    },
    error::{ErrorCode, Refusal},
    id::{ChangeId, ProposalId, SkillId},
    number::Positive,
    policy::Level,
    text::{Line, Sha256},
    which::OrAll,
};

use super::{
    super::{
        Library,
        head::{self, Field, Head, Of, Value},
        lint, list, scan,
        scope::Scope,
    },
    about_skill, caller_level, clear_metadata, home_or_root, is_local_atlas, is_local_user, is_user_or_core, notify_skill_changed, refuse_deckhands_own, skill_item, skills_root,
};
use crate::{
    activity,
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        io::{
            Effect, Outside, Pool, Work,
            files::{Kind, Last, New, NewFile, Reach as ListReach, SignIn},
        },
        on,
    },
    ledger::{self, Change, Image, Part, Proposed, Seen},
    memory,
    model::place::{Place, Words},
    policy,
    workspace::{self, Mains},
};

const SKILL_BYTES_MAX: usize = 32 * 1024;
const SKILL_READ_MAX: usize = 256 * 1024;
const DESCRIPTION_BYTES_MAX: usize = 512;
const EVIDENCE_BYTES_MAX: usize = 1024;

// ---- frontmatter editing helpers

fn set_field(raw: String, field: Field, value: Option<&Value>) -> Result<String, Refusal> {
    let head = Head::read(&raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill head can't be read: {why}")))?;
    Ok(head.with(field, value))
}

fn set_body(raw: String, body: &str) -> Result<String, Refusal> {
    let head = Head::read(&raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill head can't be read: {why}")))?;
    Ok(head.with_body(body))
}

pub(in crate::library) fn apply_scope(mut raw: String, scope: &Scope, clear_unknown: bool) -> Result<String, Refusal> {
    if clear_unknown {
        let head = Head::read(&raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill head can't be read: {why}")))?;
        raw = head.without_prefix("scope_", &[Field::SCOPE_FOLDERS, Field::SCOPE_HARNESSES, Field::SCOPE_MODELS]);
    }
    for (field, value) in scope.in_a_skill() {
        raw = set_field(raw, field, value.as_ref())?;
    }
    Ok(raw)
}

fn status_word(status: SkillStatus) -> &'static str {
    match status {
        SkillStatus::Draft => "draft",
        SkillStatus::Active => "active",
        SkillStatus::Stale => "stale",
        SkillStatus::Archived => "archived",
    }
}

fn check_cas(says: &head::SkillSays, image: Image, version: Option<Positive>, hash: Option<Sha256>) -> Result<(), Refusal> {
    if let Some(expected) = version
        && says.version != expected.get()
    {
        return Err(Refusal::new(ErrorCode::Stale, format!("Skill is at version {}, not {}. Read it again before changing it.", says.version, expected.get())));
    }
    if let Some(expected) = hash
        && image != Image::File(expected)
    {
        return Err(Refusal::new(ErrorCode::Stale, "Skill changed on disk since you read it. Read it again before changing it."));
    }
    Ok(())
}

/// Non-user, non-Atlas agents may only name their own project in `scope`.
pub(in crate::library) fn check_scope_caller(cx: &Cx<'_>, said: &OrAll<ToolScope>) -> Result<(), Refusal> {
    if is_user_or_core(cx.caller) || is_local_atlas(cx.model, cx.caller) {
        return Ok(());
    }
    let OrAll::This(scope) = said else { return Ok(()) };
    if let Some(projects) = &scope.projects {
        let own = list::project_shown(cx.model, cx.caller);
        let own_main = own.and_then(|p| workspace::main_of(cx.model, p));
        for project in projects.as_slice() {
            let main = workspace::main_of(cx.model, *project);
            if Some(*project) != own && (main.is_none() || main != own_main) {
                return Err(Refusal::new(ErrorCode::UserOnly, "You can only scope a skill to your own project."));
            }
        }
    }
    Ok(())
}

fn check_skill_size(raw: &str) -> Result<(), Refusal> {
    if raw.len() > SKILL_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, format!("SKILL.md exceeds {} KiB. Move reference material into files beside it.", SKILL_BYTES_MAX / 1024)));
    }
    Ok(())
}

fn ring_agent_draft_notice(cx: &mut Cx<'_>, summary: &str) {
    let mut notice = activity::Notice::new(NoticeKind::Agent, summary);
    notice.by = Some(cx.caller.clone());
    if let Caller::Agent { agent, .. } = cx.caller {
        if let Some((harness, _)) = activity::harness_of(cx.model, *agent) {
            notice.harness = Some(harness);
        }
        notice.project = policy::origin(cx.model, agent).and_then(|o| o.project);
    }
    activity::ring(cx, notice);
}

// ---- shared worker look for SKILL.md

#[derive(Debug, Clone, PartialEq)]
struct LookSkill {
    root: Place,
    skill: SkillId,
    home: Place,
    mains: Mains,
}

#[derive(Debug, Clone, PartialEq)]
struct LookedSkill {
    dir: Place,
    file: Place,
    seen: Seen,
    /// Parsed `SkillSays` (with `scope.look` already resolved) when `SKILL.md` exists and is UTF-8.
    text: Option<String>,
    says: Option<head::SkillSays>,
}

impl Work for LookSkill {
    type Made = LookedSkill;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(15);

    fn work(self, outside: &mut dyn Outside) -> Result<LookedSkill, Refusal> {
        let files = outside.files();
        let found_root = files.at(&self.root, Last::Followed)?;
        if let Some(root_is) = &found_root.is
            && root_is.kind != Kind::Folder
        {
            return Err(Refusal::new(ErrorCode::WrongKind, "The skills folder isn't a folder."));
        }
        let real_root = found_root.real;
        let dir = real_root.inside(self.skill.local.as_str()).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        let found_dir = files.at(&dir, Last::Itself)?;
        if let Some(dir_is) = &found_dir.is {
            if dir_is.kind == Kind::Link {
                return Err(Refusal::new(ErrorCode::NotReadable, format!("{} is a link, and no skill is changed through one.", self.skill)));
            }
            if dir_is.kind != Kind::Folder {
                return Err(Refusal::new(ErrorCode::WrongKind, format!("{} isn't a folder.", self.skill)));
            }
        }
        let real_dir = found_dir.real;
        let file = real_dir.inside("SKILL.md").expect("SKILL.md inside skill dir");
        let found_file = files.at(&file, Last::Itself)?;
        if let Some(file_is) = &found_file.is {
            if file_is.kind == Kind::Link {
                return Err(Refusal::new(ErrorCode::NotReadable, format!("{}/SKILL.md is a link, and no skill is changed through one.", self.skill)));
            }
            if file_is.kind != Kind::File {
                return Err(Refusal::new(ErrorCode::WrongKind, format!("{}/SKILL.md isn't a file.", self.skill)));
            }
        }
        let seen = ledger::look(files, &file, Last::Itself)?;
        let (text, says) = match &seen.text {
            Some(bytes) => {
                let text = String::from_utf8(bytes.clone()).map_err(|_| Refusal::new(ErrorCode::NotReadable, format!("{}/SKILL.md isn't text.", self.skill)))?;
                let mut says = head::SkillSays::read(&text, &self.home);
                if let Ok(scope) = &mut says.scope {
                    scope.look(files, &self.mains);
                }
                (Some(text), Some(says))
            }
            None => (None, None),
        };
        Ok(LookedSkill { dir: real_dir, file: seen.at.clone(), seen, text, says })
    }
}

// ---- skill.write

#[derive(Debug, Clone, PartialEq)]
struct WriteLookStep {
    cmd: SkillWrite,
}

#[derive(Debug, Clone, PartialEq)]
struct WriteCommitStep {
    skill: SkillId,
    op: SkillOp,
    dir: Place,
    version: u32,
    status: SkillStatus,
    summary: String,
    announce_draft: bool,
}

fn propose_skill(cx: &mut Cx<'_>, skill: &SkillId, summary: String, why: Option<&str>, scope: OrAll<ToolScope>, cmd: Command) -> Result<ProposalId, Refusal> {
    ledger::propose(
        cx,
        Proposed {
            kind: Line::new("skill").unwrap(),
            summary: Words::new(&summary),
            why: why.map(Words::new),
            preview: None,
            target: Some(Words::new(skill.local.as_str())),
            scope,
            command: cmd,
            signature: None,
            similar_to: None,
            room: None,
            locked: false,
            conversation: None,
            plugin: None,
        },
    )
}

impl Handle<Library> for SkillWrite {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_skill(cx, &self.skill)
    }

    fn propose(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        self.check().map_err(|why| Refusal::new(ErrorCode::BadArguments, why))?;
        refuse_deckhands_own(&self.skill)?;
        if self.locked.is_some() && !is_local_user(cx.caller) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user at this machine can lock or unlock a skill."));
        }
        if let Some(scope) = &self.scope {
            check_scope_caller(cx, scope)?;
        }
        let skill = self.skill.clone();
        let version = self.version.map_or(0, |v| v.get());
        let summary = format!("{} {skill}", Self::NAME.about());
        let why = self.why.as_ref().map(|w| w.as_str().to_owned());
        let scope = self.scope.clone().unwrap_or(OrAll::ALL);
        let proposal = propose_skill(cx, &skill, summary, why.as_deref(), scope, self.into())?;
        Ok(SkillReply { skill, version, status: SkillStatus::Draft, change: None, proposal: Some(proposal) }.into())
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        self.check().map_err(|why| Refusal::new(ErrorCode::BadArguments, why))?;
        let name = refuse_deckhands_own(&self.skill)?;
        let local_user = is_local_user(cx.caller);
        if self.locked.is_some() && !local_user {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user at this machine can lock or unlock a skill."));
        }
        if let Some(scope) = &self.scope {
            check_scope_caller(cx, scope)?;
        }
        let root = skills_root(cx.model)?;
        let dir = root.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        if ledger::is_open(cx.model, &dir) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
        }
        let work = LookSkill { root, skill: self.skill.clone(), home: home_or_root(cx.model), mains: workspace::mains_for_a_worker(cx.model) };
        cx.wait(on::work(work), WriteLookStep { cmd: self })
    }
}

impl Step for WriteLookStep {
    type Came = LookedSkill;
    type Reply = SkillReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<LookedSkill, Refusal>) -> Outcome<SkillReply> {
        let looked = came?;
        if ledger::is_open(cx.model, &looked.dir) || ledger::is_open(cx.model, &looked.file) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.cmd.skill)));
        }

        let local_user = is_local_user(cx.caller);
        let is_user = is_user_or_core(cx.caller);
        let level = caller_level(cx.model, cx.caller);
        let home = home_or_root(cx.model);
        let name = self.cmd.skill.to_string();

        let (next_raw, next_version, next_status, action, summary) = match self.cmd.op {
            SkillOp::Add => {
                if looked.seen.is.is_some() {
                    return Err(Refusal::new(ErrorCode::AlreadyExists, format!("Skill {name} already exists. Use op=update to change it.")));
                }
                let desc = self.cmd.description.as_ref().map(|d| d.as_str().trim()).unwrap_or("");
                if desc.is_empty() {
                    return Err(Refusal::new(ErrorCode::BadArguments, "A new skill needs a non-empty `description`."));
                }
                if desc.len() > DESCRIPTION_BYTES_MAX {
                    return Err(Refusal::new(ErrorCode::TooLarge, format!("Description exceeds {DESCRIPTION_BYTES_MAX} bytes.")));
                }
                let body = self.cmd.body.as_ref().map(|b| b.as_str().trim()).unwrap_or("");
                if body.is_empty() {
                    return Err(Refusal::new(ErrorCode::BadArguments, "A new skill needs a non-empty `body`."));
                }
                let evidence = self.cmd.evidence.as_ref().map(|e| e.as_str().trim()).unwrap_or("");
                if evidence.len() > EVIDENCE_BYTES_MAX {
                    return Err(Refusal::new(ErrorCode::TooLarge, format!("Evidence exceeds {EVIDENCE_BYTES_MAX} bytes.")));
                }
                let said_scope = self.cmd.scope.as_ref().ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "A new skill needs a `scope`."))?;
                let scope = Scope::from_command(cx, said_scope, None)?;

                let status = if is_user || level == Level::Free { SkillStatus::Active } else { SkillStatus::Draft };
                let created_by = if is_user { "user" } else { "agent" };
                let atlas_may_change = !is_user;

                let mut raw = String::from("---\n---\n\n");
                raw = set_field(raw, Field::NAME, Some(&Value::Plain(name.clone())))?;
                raw = set_field(raw, Field::DESCRIPTION, Some(&Value::Text(desc.into())))?;
                raw = set_field(raw, Field::VERSION, Some(&Value::Plain("1".into())))?;
                raw = set_field(raw, Field::CREATED_BY, Some(&Value::Plain(created_by.into())))?;
                raw = set_field(raw, Field::STATUS, Some(&Value::Plain(status_word(status).into())))?;
                if local_user && self.cmd.locked == Some(true) {
                    raw = set_field(raw, Field::LOCKED, Some(&Value::Plain("true".into())))?;
                }
                raw = set_field(raw, Field::ATLAS_MAY_CHANGE, Some(&Value::Plain(atlas_may_change.to_string())))?;
                if !evidence.is_empty() {
                    raw = set_field(raw, Field::EVIDENCE, Some(&Value::Text(evidence.into())))?;
                }
                raw = apply_scope(raw, &scope, false)?;
                raw = set_body(raw, body)?;

                let summary = format!("add skill:{name} v1 ({})", status_word(status));
                (raw, 1u32, status, "added", summary)
            }
            SkillOp::Update => {
                let (Some(prev_raw), Some(says)) = (looked.text, looked.says) else {
                    return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {name}.")));
                };
                if !local_user && (head::is_locked(&prev_raw) || says.locked) {
                    return Err(Refusal::new(ErrorCode::Locked, format!("Skill {name} is locked. Only the user at this machine can edit or unlock it.")));
                }
                Head::read(&prev_raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill {name} has an unreadable head: {why}")))?;
                check_cas(&says, looked.seen.image, self.cmd.version, self.cmd.hash)?;
                if !is_user && level < Level::Free && !says.by_agent {
                    return Err(Refusal::new(ErrorCode::UserOnly, format!("Below Free mode, agents can't edit user-owned skill {name}.")));
                }

                // Fail closed if existing scope_* is invalid and caller didn't supply a full replacement scope.
                let new_scope = match (&says.scope, &self.cmd.scope) {
                    (Err(_), None) => {
                        return Err(Refusal::new(ErrorCode::BadArguments, format!("Skill {name} has invalid scope_* frontmatter. Provide a complete `scope` to replace it.")));
                    }
                    (Ok(was), Some(said)) => Some((Scope::from_command(cx, said, Some(was))?, false)),
                    (Err(_), Some(said)) => Some((Scope::from_command(cx, said, None)?, true)),
                    (Ok(_), None) => None,
                };

                let next_version = says.version.saturating_add(1);
                let next_status = if is_user {
                    says.status
                } else if level == Level::Free {
                    SkillStatus::Active
                } else {
                    SkillStatus::Draft
                };

                let mut raw = prev_raw;
                raw = set_field(raw, Field::NAME, Some(&Value::Plain(name.clone())))?;
                raw = set_field(raw, Field::VERSION, Some(&Value::Plain(next_version.to_string())))?;
                if let Some(desc) = &self.cmd.description {
                    let desc = desc.as_str().trim();
                    if desc.is_empty() {
                        return Err(Refusal::new(ErrorCode::BadArguments, "Description can't be empty."));
                    }
                    if desc.len() > DESCRIPTION_BYTES_MAX {
                        return Err(Refusal::new(ErrorCode::TooLarge, format!("Description exceeds {DESCRIPTION_BYTES_MAX} bytes.")));
                    }
                    raw = set_field(raw, Field::DESCRIPTION, Some(&Value::Text(desc.into())))?;
                }
                if let Some(ev) = &self.cmd.evidence {
                    let ev = ev.as_str().trim();
                    if ev.len() > EVIDENCE_BYTES_MAX {
                        return Err(Refusal::new(ErrorCode::TooLarge, format!("Evidence exceeds {EVIDENCE_BYTES_MAX} bytes.")));
                    }
                    let val = (!ev.is_empty()).then(|| Value::Text(ev.into()));
                    raw = set_field(raw, Field::EVIDENCE, val.as_ref())?;
                }
                if let Some((scope, clear_unknown)) = new_scope {
                    raw = apply_scope(raw, &scope, clear_unknown)?;
                }
                if local_user && let Some(locked) = self.cmd.locked {
                    let val = locked.then(|| Value::Plain("true".into()));
                    raw = set_field(raw, Field::LOCKED, val.as_ref())?;
                }
                if !is_user {
                    raw = set_field(raw, Field::STATUS, Some(&Value::Plain(status_word(next_status).into())))?;
                }
                if let Some(body) = &self.cmd.body {
                    let body = body.as_str().trim();
                    if body.is_empty() {
                        return Err(Refusal::new(ErrorCode::BadArguments, "Body can't be empty."));
                    }
                    raw = set_body(raw, body)?;
                }

                let summary = format!("update skill:{name} v{next_version}");
                (raw, next_version, next_status, "saved", summary)
            }
            SkillOp::Archive => {
                let (Some(prev_raw), Some(says)) = (looked.text, looked.says) else {
                    return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {name}.")));
                };
                if !local_user && (head::is_locked(&prev_raw) || says.locked) {
                    return Err(Refusal::new(ErrorCode::Locked, format!("Skill {name} is locked. Only the user at this machine can archive it.")));
                }
                Head::read(&prev_raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill {name} has an unreadable head: {why}")))?;
                check_cas(&says, looked.seen.image, self.cmd.version, self.cmd.hash)?;
                if !is_user && level < Level::Free && !says.by_agent {
                    return Err(Refusal::new(ErrorCode::UserOnly, format!("Below Free mode, agents can't archive user-owned skill {name}.")));
                }

                let next_version = says.version.saturating_add(1);
                let mut raw = prev_raw;
                raw = set_field(raw, Field::VERSION, Some(&Value::Plain(next_version.to_string())))?;
                raw = set_field(raw, Field::STATUS, Some(&Value::Plain("archived".into())))?;
                // An archived skill loses its pin.
                raw = set_field(raw, Field::PINNED, None)?;

                let summary = format!("archive skill:{name} v{next_version}");
                (raw, next_version, SkillStatus::Archived, "archived", summary)
            }
            SkillOp::Unarchive => {
                let (Some(prev_raw), Some(says)) = (looked.text, looked.says) else {
                    return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {name}.")));
                };
                if !local_user && (head::is_locked(&prev_raw) || says.locked) {
                    return Err(Refusal::new(ErrorCode::Locked, format!("Skill {name} is locked. Only the user at this machine can unarchive it.")));
                }
                Head::read(&prev_raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill {name} has an unreadable head: {why}")))?;
                check_cas(&says, looked.seen.image, self.cmd.version, self.cmd.hash)?;
                if says.status != SkillStatus::Archived {
                    return Err(Refusal::new(ErrorCode::NotNow, format!("Skill {name} isn't archived.")));
                }
                if !is_user && level < Level::Free && !says.by_agent {
                    return Err(Refusal::new(ErrorCode::UserOnly, format!("Below Free mode, agents can't unarchive user-owned skill {name}.")));
                }

                let next_version = says.version.saturating_add(1);
                let next_status = if is_user || level == Level::Free { SkillStatus::Active } else { SkillStatus::Draft };
                let mut raw = prev_raw;
                raw = set_field(raw, Field::VERSION, Some(&Value::Plain(next_version.to_string())))?;
                raw = set_field(raw, Field::STATUS, Some(&Value::Plain(status_word(next_status).into())))?;

                let summary = format!("unarchive skill:{name} v{next_version} ({})", status_word(next_status));
                (raw, next_version, next_status, "unarchived", summary)
            }
        };

        // Text & lint safety checks hold on Free too, including Unarchive!
        if matches!(self.cmd.op, SkillOp::Add | SkillOp::Update) || (self.cmd.op == SkillOp::Unarchive && !local_user) {
            check_skill_size(&next_raw)?;
            memory::is_harmless(&next_raw)?;
            if !is_user {
                let problems = lint::problems(&next_raw, &home);
                if !problems.is_empty() {
                    return Err(Refusal::new(ErrorCode::BadArguments, format!("Skill lint failed: {}", problems.join(" "))));
                }
            }
        }

        let why = self.cmd.why.as_ref().map(|w| Words::new(w.as_str()));
        let change = Change {
            kind: LedgerKind::Skill,
            action: Line::cleaned(action),
            summary: Some(Words::new(&summary)),
            why,
            parts: vec![Part::Whole { at: looked.file, was: looked.seen.image, to: Some(New::File(NewFile { text: next_raw.into_bytes().into(), mode: 0o644 })) }],
            is_kept: true,
        };
        let on = ledger::change_item(cx, &skill_item(&self.cmd.skill), change)?;
        let announce_draft = !is_user && level < Level::Free && next_status == SkillStatus::Draft;
        cx.wait(on, WriteCommitStep { skill: self.cmd.skill, op: self.cmd.op, dir: looked.dir, version: next_version, status: next_status, summary, announce_draft })
    }
}

impl Step for WriteCommitStep {
    type Came = ChangeId;
    type Reply = SkillReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<SkillReply> {
        let change = came?;
        if self.op == SkillOp::Add {
            // Clear any stale trust or usage rows left from a previously deleted skill with the same name.
            clear_metadata(cx, &self.skill);
        }
        if self.announce_draft {
            ring_agent_draft_notice(cx, &format!("Agent saved draft skill {}", self.skill));
        }
        notify_skill_changed(cx, &self.dir);
        Ok(SkillReply { skill: self.skill, version: self.version, status: self.status, change: Some(change), proposal: None }.into())
    }
}

// ---- skill.graduate

#[derive(Debug, Clone, PartialEq)]
struct GraduateLookStep {
    cmd: SkillGraduate,
}

#[derive(Debug, Clone, PartialEq)]
struct SimpleSkillCommitStep {
    skill: SkillId,
    dir: Place,
    version: u32,
    status: SkillStatus,
}

impl Handle<Library> for SkillGraduate {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_skill(cx, &self.skill)
    }

    fn propose(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        refuse_deckhands_own(&self.skill)?;
        let skill = self.skill.clone();
        let version = self.version.map_or(0, |v| v.get());
        let summary = format!("{} {skill}", Self::NAME.about());
        let why = self.why.as_ref().map(|w| w.as_str().to_owned());
        let proposal = propose_skill(cx, &skill, summary, why.as_deref(), OrAll::ALL, self.into())?;
        Ok(SkillReply { skill, version, status: SkillStatus::Active, change: None, proposal: Some(proposal) }.into())
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        let name = refuse_deckhands_own(&self.skill)?;
        let root = skills_root(cx.model)?;
        let dir = root.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        if ledger::is_open(cx.model, &dir) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
        }
        let work = LookSkill { root, skill: self.skill.clone(), home: home_or_root(cx.model), mains: workspace::mains_for_a_worker(cx.model) };
        cx.wait(on::work(work), GraduateLookStep { cmd: self })
    }
}

impl Step for GraduateLookStep {
    type Came = LookedSkill;
    type Reply = SkillReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<LookedSkill, Refusal>) -> Outcome<SkillReply> {
        let looked = came?;
        let name = self.cmd.skill.to_string();
        if ledger::is_open(cx.model, &looked.dir) || ledger::is_open(cx.model, &looked.file) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {name} isn't over yet.")));
        }
        let (Some(prev_raw), Some(says)) = (looked.text, looked.says) else {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {name}.")));
        };
        if !is_local_user(cx.caller) && (head::is_locked(&prev_raw) || says.locked) {
            return Err(Refusal::new(ErrorCode::Locked, format!("Skill {name} is locked.")));
        }
        Head::read(&prev_raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill {name} has an unreadable head: {why}")))?;
        check_cas(&says, looked.seen.image, self.cmd.version, self.cmd.hash)?;
        if says.status == SkillStatus::Archived {
            return Err(Refusal::new(ErrorCode::NotNow, format!("Skill {name} is archived and can't be graduated.")));
        }
        if says.scope.is_err() {
            return Err(Refusal::new(ErrorCode::BadArguments, format!("Skill {name} has invalid scope_* frontmatter. Fix its scope before graduating.")));
        }

        let next_version = says.version.saturating_add(1);
        let mut raw = prev_raw;
        raw = set_field(raw, Field::NAME, Some(&Value::Plain(name.clone())))?;
        raw = set_field(raw, Field::VERSION, Some(&Value::Plain(next_version.to_string())))?;
        raw = set_field(raw, Field::STATUS, Some(&Value::Plain("active".into())))?;
        if let Some(pinned) = self.cmd.pinned {
            let val = pinned.then(|| Value::Plain("true".into()));
            raw = set_field(raw, Field::PINNED, val.as_ref())?;
        }

        let summary = format!("graduate skill:{name} v{next_version}");
        let change = Change {
            kind: LedgerKind::Skill,
            action: Line::cleaned("graduated"),
            summary: Some(Words::new(&summary)),
            why: self.cmd.why.as_ref().map(|w| Words::new(w.as_str())),
            parts: vec![Part::Whole { at: looked.file, was: looked.seen.image, to: Some(New::File(NewFile { text: raw.into_bytes().into(), mode: 0o644 })) }],
            is_kept: true,
        };
        let on = ledger::change_item(cx, &skill_item(&self.cmd.skill), change)?;
        cx.wait(on, SimpleSkillCommitStep { skill: self.cmd.skill, dir: looked.dir, version: next_version, status: SkillStatus::Active })
    }
}

impl Step for SimpleSkillCommitStep {
    type Came = ChangeId;
    type Reply = SkillReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<SkillReply> {
        let change = came?;
        notify_skill_changed(cx, &self.dir);
        Ok(SkillReply { skill: self.skill, version: self.version, status: self.status, change: Some(change), proposal: None }.into())
    }
}

// ---- skill.scope

#[derive(Debug, Clone, PartialEq)]
struct ScopeLookStep {
    cmd: SkillScope,
}

impl Handle<Library> for SkillScope {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_skill(cx, &self.skill)
    }

    fn propose(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        refuse_deckhands_own(&self.skill)?;
        if self.atlas_may_change.is_some() && !is_local_user(cx.caller) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user at this machine can change whether Atlas may edit a skill."));
        }
        if let Some(scope) = &self.scope {
            check_scope_caller(cx, scope)?;
        }
        let skill = self.skill.clone();
        let version = self.version.map_or(0, |v| v.get());
        let summary = format!("{} {skill}", Self::NAME.about());
        let scope = self.scope.clone().unwrap_or(OrAll::ALL);
        let proposal = propose_skill(cx, &skill, summary, None, scope, self.into())?;
        Ok(SkillReply { skill, version, status: SkillStatus::Active, change: None, proposal: Some(proposal) }.into())
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        let name = refuse_deckhands_own(&self.skill)?;
        if self.atlas_may_change.is_some() && !is_local_user(cx.caller) {
            return Err(Refusal::new(ErrorCode::UserOnly, "Only the user at this machine can change whether Atlas may edit a skill."));
        }
        if let Some(scope) = &self.scope {
            check_scope_caller(cx, scope)?;
        }
        let root = skills_root(cx.model)?;
        let dir = root.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        if ledger::is_open(cx.model, &dir) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
        }
        let work = LookSkill { root, skill: self.skill.clone(), home: home_or_root(cx.model), mains: workspace::mains_for_a_worker(cx.model) };
        cx.wait(on::work(work), ScopeLookStep { cmd: self })
    }
}

impl Step for ScopeLookStep {
    type Came = LookedSkill;
    type Reply = SkillReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<LookedSkill, Refusal>) -> Outcome<SkillReply> {
        let looked = came?;
        let name = self.cmd.skill.to_string();
        if ledger::is_open(cx.model, &looked.dir) || ledger::is_open(cx.model, &looked.file) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {name} isn't over yet.")));
        }
        let (Some(prev_raw), Some(says)) = (looked.text, looked.says) else {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {name}.")));
        };
        if !is_local_user(cx.caller) && (head::is_locked(&prev_raw) || says.locked) {
            return Err(Refusal::new(ErrorCode::Locked, format!("Skill {name} is locked. Only the user at this machine can change its scope.")));
        }
        Head::read(&prev_raw, Of::Skill).map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill {name} has an unreadable head: {why}")))?;
        check_cas(&says, looked.seen.image, self.cmd.version, self.cmd.hash)?;

        // Fail closed when existing scope is invalid and caller did not provide a full replacement scope.
        let new_scope = match (&says.scope, &self.cmd.scope) {
            (Err(_), None) => {
                return Err(Refusal::new(ErrorCode::BadArguments, format!("Skill {name} has invalid scope_* frontmatter. Provide a complete `scope` to replace it.")));
            }
            (Ok(was), Some(said)) => Some((Scope::from_command(cx, said, Some(was))?, false)),
            (Err(_), Some(said)) => Some((Scope::from_command(cx, said, None)?, true)),
            (Ok(_), None) => None,
        };

        let next_version = says.version.saturating_add(1);
        let mut raw = prev_raw;
        raw = set_field(raw, Field::VERSION, Some(&Value::Plain(next_version.to_string())))?;
        if let Some((scope, clear_unknown)) = new_scope {
            raw = apply_scope(raw, &scope, clear_unknown)?;
        }
        if let Some(atlas) = self.cmd.atlas_may_change {
            raw = set_field(raw, Field::ATLAS_MAY_CHANGE, Some(&Value::Plain(atlas.to_string())))?;
        }

        let summary = format!("scope skill:{name} v{next_version}");
        let change = Change {
            kind: LedgerKind::Skill,
            action: Line::cleaned("scoped"),
            summary: Some(Words::new(&summary)),
            why: None,
            parts: vec![Part::Whole { at: looked.file, was: looked.seen.image, to: Some(New::File(NewFile { text: raw.into_bytes().into(), mode: 0o644 })) }],
            is_kept: true,
        };
        let on = ledger::change_item(cx, &skill_item(&self.cmd.skill), change)?;
        cx.wait(on, SimpleSkillCommitStep { skill: self.cmd.skill, dir: looked.dir, version: next_version, status: says.status })
    }
}

// ---- skill.remove (managed Deckhand skill or native harness skill)

#[derive(Debug, Clone, PartialEq)]
struct LookManagedRemove {
    root: Place,
    skill: SkillId,
    home: Place,
    version: Option<Positive>,
    require_archived: bool,
}

#[derive(Debug, Clone, PartialEq)]
struct LookedRemove {
    dir: Place,
    parts: Vec<(Place, Image)>,
    notify: Vec<Place>,
}

impl Work for LookManagedRemove {
    type Made = LookedRemove;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);

    fn work(self, outside: &mut dyn Outside) -> Result<LookedRemove, Refusal> {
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
            return Err(Refusal::new(ErrorCode::NotReadable, format!("{} is a link, and no skill is removed through one.", self.skill)));
        }
        if dir_is.kind != Kind::Folder {
            return Err(Refusal::new(ErrorCode::NotFound, format!("There is no skill {}.", self.skill)));
        }
        let real_dir = found_dir.real;
        let (image, bytes) = ledger::look_folder_with_file(files, &real_dir, "SKILL.md", SKILL_READ_MAX)?;
        let text = String::from_utf8(bytes).map_err(|_| Refusal::new(ErrorCode::NotReadable, format!("{}/SKILL.md isn't text.", self.skill)))?;

        // Check lock BEFORE parsing frontmatter: corrupt/unclosed/BOM locked skills are ALWAYS refused.
        if head::is_locked(&text) {
            return Err(Refusal::new(ErrorCode::Locked, format!("Skill {} is locked. Unlock it first.", self.skill)));
        }

        let parsed = Head::read(&text, Of::Skill);
        if self.require_archived {
            parsed.map_err(|why| Refusal::new(ErrorCode::NotReadable, format!("Skill {} has an unreadable head and can't be purged: {why}", self.skill)))?;
            let says = head::SkillSays::read(&text, &self.home);
            if says.locked {
                return Err(Refusal::new(ErrorCode::Locked, format!("Skill {} is locked. Unlock it first.", self.skill)));
            }
            if says.status != SkillStatus::Archived {
                return Err(Refusal::new(ErrorCode::NotNow, format!("Skill {} isn't archived. Archive it before purging.", self.skill)));
            }
            check_cas(&says, Image::Nothing, self.version, None)?;
        } else if parsed.is_ok() {
            let says = head::SkillSays::read(&text, &self.home);
            if says.locked {
                return Err(Refusal::new(ErrorCode::Locked, format!("Skill {} is locked. Unlock it first.", self.skill)));
            }
            check_cas(&says, Image::Nothing, self.version, None)?;
        } else if self.version.is_some() {
            return Err(Refusal::new(ErrorCode::NotReadable, format!("Skill {} has an unreadable head.", self.skill)));
        }

        Ok(LookedRemove { dir: real_dir.clone(), parts: vec![(real_dir.clone(), image)], notify: vec![real_dir, self.root] })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct LookNativeRemove {
    target: Place,
    home: Place,
    writable_roots: Vec<Place>,
    protected_roots: Vec<Place>,
    links_too: bool,
}

impl Work for LookNativeRemove {
    type Made = LookedRemove;
    const POOL: Pool = Pool::Files;
    const EFFECT: Effect = Effect::Looks;
    const AT_MOST: Duration = Duration::from_secs(30);

    fn work(self, outside: &mut dyn Outside) -> Result<LookedRemove, Refusal> {
        let files = outside.files();
        if files.class(&self.target) >= SignIn::Private {
            return Err(Refusal::new(ErrorCode::CredentialsFile, "Deckhand leaves credential paths alone."));
        }
        let is_inside = |place: &Place, roots: &[Place]| roots.iter().any(|root| root == place || root.way_to(place).is_some());

        // Resolve protected Deckhand-owned roots (skills, instructions, data).
        let mut real_protected = self.protected_roots.clone();
        for root in &self.protected_roots {
            if let Ok(found) = files.at(root, Last::Followed)
                && !real_protected.contains(&found.real)
            {
                real_protected.push(found.real);
            }
        }
        if is_inside(&self.target, &real_protected) {
            return Err(Refusal::new(ErrorCode::WrongKind, "Nothing in Deckhand's own folders can be removed as a native skill."));
        }

        // Verify target is a direct child of a writable native skill root that isn't behind a symlink.
        let mut matched_root = None;
        let mut real_writable_roots = Vec::new();
        for root in &self.writable_roots {
            let Ok(found_root) = files.at(root, Last::Followed) else { continue };
            if found_root.is.as_ref().is_none_or(|is| is.kind != Kind::Folder) {
                continue;
            }
            let plain = files.at(&self.home, Last::Followed).ok().and_then(|h| h.real.inside(self.home.way_to(root)?));
            let under_link = plain.as_ref().unwrap_or(root) != &found_root.real;
            if under_link {
                continue;
            }
            real_writable_roots.push((root.clone(), found_root.real.clone()));
            if self.target.folder().as_ref() == Some(root) || self.target.folder().as_ref() == Some(&found_root.real) {
                matched_root = Some((root.clone(), found_root.real));
            }
        }
        let Some((configured_parent, real_parent)) = matched_root else {
            return Err(Refusal::new(ErrorCode::WrongKind, "That path isn't a removable native skill in a writable harness folder."));
        };

        let found = files.at(&self.target, Last::Itself)?;
        let Some(is) = found.is else {
            return Err(Refusal::new(ErrorCode::NotFound, "That native skill isn't there."));
        };
        if files.class(&found.real) >= SignIn::Private {
            return Err(Refusal::new(ErrorCode::CredentialsFile, "Deckhand leaves credential paths alone."));
        }
        if is_inside(&found.real, &real_protected) {
            return Err(Refusal::new(ErrorCode::WrongKind, "Nothing in Deckhand's own folders can be removed as a native skill."));
        }
        if !matches!(is.kind, Kind::Folder | Kind::Link) {
            return Err(Refusal::new(ErrorCode::WrongKind, "Native skill target must be a skill folder or symlink."));
        }

        let image = if is.kind == Kind::Folder {
            ledger::look_folder_with_file(files, &found.real, "SKILL.md", SKILL_READ_MAX)?.0
        } else {
            let seen = ledger::look(files, &found.real, Last::Itself)?;
            if !matches!(seen.image, Image::Link(_)) || seen.at != found.real {
                return Err(Refusal::new(ErrorCode::Stale, "The native skill link changed."));
            }
            seen.image
        };
        let mut parts = vec![(found.real.clone(), image)];
        let mut notify = vec![real_parent];
        if !notify.contains(&configured_parent) {
            notify.push(configured_parent);
        }

        // If removing a real directory with `links_too`, also remove alias symlinks in writable native roots.
        if self.links_too && is.kind == Kind::Folder {
            for (configured_root, root) in &real_writable_roots {
                let Ok(list) = files.list(root, &ListReach { entries: 1_000, depth: 0, enters: &|_| false }) else { continue };
                for entry in list.entries.iter().filter(|e| e.is.kind == Kind::Link) {
                    let Some(alias) = entry.way.from(root) else { continue };
                    if alias == found.real {
                        continue;
                    }
                    let Ok(followed) = files.at(&alias, Last::Followed) else { continue };
                    if followed.real == found.real
                        && let Ok(alias_seen) = ledger::look(files, &alias, Last::Itself)
                        && alias_seen.at == alias
                        && matches!(alias_seen.image, Image::Link(_))
                        && !parts.iter().any(|(at, _)| *at == alias_seen.at)
                    {
                        parts.push((alias_seen.at, alias_seen.image));
                        if !notify.contains(root) {
                            notify.push(root.clone());
                        }
                        if !notify.contains(configured_root) {
                            notify.push(configured_root.clone());
                        }
                    }
                }
            }
        }

        Ok(LookedRemove { dir: found.real, parts, notify })
    }
}

#[derive(Debug, Clone, PartialEq)]
struct RemoveLookStep {
    skill: SkillId,
}

#[derive(Debug, Clone, PartialEq)]
struct RemoveCommitStep {
    skill: SkillId,
    source: Place,
    links_removed: Vec<Place>,
    digest: Sha256,
    notify: Vec<Place>,
}

#[derive(Debug, Clone, PartialEq)]
struct PurgeLookStep {
    skill: SkillId,
}

#[derive(Debug, Clone, PartialEq)]
struct PurgeCommitStep {
    skill: SkillId,
    notify: Vec<Place>,
}

impl Handle<Library> for SkillRemove {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_skill(cx, &self.skill)
    }

    fn propose(self, cx: &mut Cx<'_>) -> Outcome<AdoptReply> {
        refuse_deckhands_own(&self.skill)?;
        let skill = self.skill.clone();
        let summary = format!("{} {skill}", Self::NAME.about());
        let proposal = propose_skill(cx, &skill, summary, None, OrAll::ALL, self.into())?;
        Ok(AdoptReply { items: vec![], digest: Sha256([0; 32]), done: false, change: None, proposal: Some(proposal) }.into())
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<AdoptReply> {
        if let Some(native_arg) = &self.native {
            let target = cx.place(native_arg, None)?;
            if ledger::is_open(cx.model, &target) {
                return Err(Refusal::new(ErrorCode::Busy, "A change of that skill isn't over yet."));
            }
            let folders = cx.model[Library].folders.get(&()).cloned().unwrap_or_default();
            let mut protected_roots = vec![cx.model.engine.data().clone()];
            if let Some(skills) = folders.skills {
                protected_roots.push(skills);
            }
            if let Some(instructions) = folders.instructions {
                protected_roots.push(instructions);
            }
            let writable_roots: Vec<Place> = folders.own.into_iter().filter(|own| own.can_change).flat_map(|own| own.skills).collect();
            let work = LookNativeRemove { target, home: home_or_root(cx.model), writable_roots, protected_roots, links_too: self.links_too == Some(true) };
            return cx.wait(on::work(work), RemoveLookStep { skill: self.skill });
        }

        let name = refuse_deckhands_own(&self.skill)?;
        let root = skills_root(cx.model)?;
        let dir = root.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        if ledger::is_open(cx.model, &dir) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
        }
        let work = LookManagedRemove { root, skill: self.skill.clone(), home: home_or_root(cx.model), version: self.version, require_archived: false };
        cx.wait(on::work(work), RemoveLookStep { skill: self.skill })
    }
}

impl Handle<Library> for SkillPurge {
    fn about(&self, cx: &Cx<'_>) -> Result<Target, Refusal> {
        about_skill(cx, &self.skill)
    }

    fn warns(&self, _: &Cx<'_>) -> Option<Warning> {
        Some(Warning::new(&self.skill, format!("Permanently delete archived skill {} and its backups? This can't be undone.", self.skill)))
    }

    fn propose(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        refuse_deckhands_own(&self.skill)?;
        let skill = self.skill.clone();
        let summary = format!("{} {skill}", Self::NAME.about());
        propose_skill(cx, &skill, summary, None, OrAll::ALL, self.into())?;
        Ok(Done {}.into())
    }

    fn run(self, cx: &mut Cx<'_>) -> Outcome<Done> {
        let name = refuse_deckhands_own(&self.skill)?;
        let root = skills_root(cx.model)?;
        let dir = root.inside(name).ok_or_else(|| Refusal::new(ErrorCode::BadArguments, "Invalid skill name."))?;
        if ledger::is_open(cx.model, &dir) {
            return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
        }
        let work = LookManagedRemove { root, skill: self.skill.clone(), home: home_or_root(cx.model), version: self.version, require_archived: true };
        cx.wait(on::work(work), PurgeLookStep { skill: self.skill })
    }
}

impl Step for RemoveLookStep {
    type Came = LookedRemove;
    type Reply = AdoptReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<LookedRemove, Refusal>) -> Outcome<AdoptReply> {
        let looked = came?;
        for (at, _) in &looked.parts {
            if ledger::is_open(cx.model, at) {
                return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
            }
        }
        let digest = looked.parts.first().map_or(Sha256([0; 32]), |(_, img)| img.hash());
        let links_removed: Vec<Place> = looked.parts.iter().skip(1).map(|(at, _)| at.clone()).collect();
        let summary = format!("removed skill:{}", self.skill);
        let parts = looked.parts.into_iter().map(|(at, was)| Part::Whole { at, was, to: None }).collect();
        let change = Change { kind: LedgerKind::Skill, action: Line::cleaned("removed"), summary: Some(Words::new(&summary)), why: None, parts, is_kept: true };
        let on = ledger::change_item(cx, &skill_item(&self.skill), change)?;
        cx.wait(on, RemoveCommitStep { skill: self.skill, source: looked.dir, links_removed, digest, notify: looked.notify })
    }
}

impl Step for RemoveCommitStep {
    type Came = ChangeId;
    type Reply = AdoptReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<AdoptReply> {
        let change = came?;
        notify_all_changed(cx, &self.notify);
        let see = cx.see();
        let items = see
            .host(&self.source)
            .map(|source| {
                let links: Vec<_> = self.links_removed.iter().filter_map(|p| see.host(p)).collect();
                vec![AdoptRow {
                    name: Line::cleaned(self.skill.local.as_str()),
                    source: source.clone(),
                    to: source,
                    can_archive: true,
                    archived: true,
                    harness: None,
                    account: None,
                    description: None,
                    bytes: None,
                    files: None,
                    files_trusted: None,
                    under_link: None,
                    skipped: None,
                    failed: None,
                    backup: None,
                    links_removed: (!links.is_empty()).then_some(links),
                    links_kept: None,
                }]
            })
            .unwrap_or_default();
        Ok(AdoptReply { items, digest: self.digest, done: true, change: Some(change), proposal: None }.into())
    }
}

impl Step for PurgeLookStep {
    type Came = LookedRemove;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<LookedRemove, Refusal>) -> Outcome<Done> {
        let looked = came?;
        for (at, _) in &looked.parts {
            if ledger::is_open(cx.model, at) {
                return Err(Refusal::new(ErrorCode::Busy, format!("A change of {} isn't over yet.", self.skill)));
            }
        }
        let summary = format!("purged skill:{}", self.skill);
        let parts = looked.parts.into_iter().map(|(at, was)| Part::Whole { at, was, to: None }).collect();
        let change = Change { kind: LedgerKind::Skill, action: Line::cleaned("purged"), summary: Some(Words::new(&summary)), why: None, parts, is_kept: false };
        let on = ledger::change_item(cx, &skill_item(&self.skill), change)?;
        cx.wait(on, PurgeCommitStep { skill: self.skill, notify: looked.notify })
    }
}

impl Step for PurgeCommitStep {
    type Came = ChangeId;
    type Reply = Done;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<Done> {
        let _change = came?;
        clear_metadata(cx, &self.skill);
        notify_all_changed(cx, &self.notify);
        Ok(Done {}.into())
    }
}

fn notify_all_changed(cx: &mut Cx<'_>, notify: &[Place]) {
    let mut places = Vec::new();
    for dir in notify {
        places.push(dir.clone());
        if let Some(parent) = dir.folder()
            && !places.contains(&parent)
        {
            places.push(parent);
        }
    }
    scan::changed(cx, &places);
}
