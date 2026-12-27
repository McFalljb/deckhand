//! Proposals: an agent's *ask* about a library item that lasts in the user's Inbox until approved or dismissed.
//!
//! What is stored is the whole pinned command (revision, hash, digest of files, sorted lists). Approving runs it via
//! `on::command` as the user's own, replacing its `scope` if requested, and removes the card in the very unit in which
//! the resulting change finishes.

use std::{cmp::Reverse, collections::BTreeSet};

use deckhand_files::secrets::hidden;
use deckhand_protocol::{
    activity::NonEmpty,
    caller::Caller,
    command::{
        Command, CommandName,
        library::{InstructionTarget, ProfileScope, ProposalApprove, ProposalDismiss, ProposalList, ProposalReply, ProposalRow, ProposalsReply, SkillOp, ToolScope},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ChangeId, ConversationId, PluginId, ProjectId, ProposalId, RejectionId, SessionId, machine_of},
    json::Typed,
    limits::TEXT_BYTES_MAX,
    text::{FileArg, FileKind, HarnessId, Line, Sha256, Text, Wall},
    version::OrNew,
    view::AttentionView,
    which::{OrAll, TemplatePlace},
};
use serde::{Deserialize, Serialize};

use super::{
    Ledger, News,
    image::hash,
    rejected::{self, CachedBytes, json_bytes},
};
use crate::{
    engine::{Cx, GivenUp, Handle, Outcome, Step, command::proposes, on},
    limits::{PROPOSAL_COMMAND_BYTES_MAX, PROPOSALS_BYTES_MAX, PROPOSALS_MAX},
    model::{
        Model,
        place::{Place, Words},
    },
    views::See,
};

/// Who proposed a change that the user later approved.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ProposedBy {
    pub caller: Caller,
    pub at: Wall,
}
impl ProposedBy {
    pub fn agent(&self) -> Option<AgentId> {
        match self.caller {
            Caller::Agent { agent, .. } => Some(agent),
            _ => None,
        }
    }
}

/// What came of a waiting proposal, told to domains (W2-H) via [`News::Decided`].
#[derive(Debug, Clone, PartialEq)]
pub enum ProposalDecision {
    Approved { change: Option<ChangeId> },
    Dismissed { rejection: Option<RejectionId>, reason: Option<Line> },
}

/// What a library handler passes to [`propose`] when an agent's ask becomes a proposal.
#[derive(Debug, Clone)]
pub struct Proposed {
    /// Short category label, e.g. `"skill"`, `"instructions"`, `"agent_profile"`, `"tools"`.
    pub kind: Line,
    /// What the user reads on the card.
    pub summary: Words,
    /// Why the agent wants this, if it said so.
    pub why: Option<Words>,
    /// What would change, for the user to inspect before approving.
    pub preview: Option<Words>,
    /// What it changes (file name, skill id, profile role, etc.).
    pub target: Option<Words>,
    /// Where the proposal would apply.
    pub scope: OrAll<ToolScope>,
    /// The whole pinned command that approving runs.
    pub command: Command,
    /// Stable identity of the proposed change for deduplication and remembered dismissals.
    /// When `None`, derived from the pinned command without its scope.
    pub signature: Option<Sha256>,
    /// Another waiting proposal this resembles, if known.
    pub similar_to: Option<ProposalId>,
    /// Optional context label.
    pub room: Option<Words>,
    /// Whether the item is locked.
    pub locked: bool,
    /// Conversation that produced this proposal, if known.
    pub conversation: Option<ConversationId>,
    /// Plugin that produced this proposal, if any (W4-I).
    pub plugin: Option<PluginId>,
}

/// A stored command guaranteed on deserialize to be a pinned `LibraryItem` proposal command.
/// Tampered, non-library, `skill.verify`, unpinned, or unknown future commands fail deserialization
/// and stay inert in `Kept::unread`.
#[derive(Debug, Clone, PartialEq, Serialize)]
#[serde(transparent)]
pub(super) struct LibraryCommand(pub Command);

impl<'de> Deserialize<'de> for LibraryCommand {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let command = Command::deserialize(deserializer)?;
        if !proposes(command.name()) {
            return Err(serde::de::Error::custom("stored proposal command is not a library proposal"));
        }
        if !is_pinned(&command) {
            return Err(serde::de::Error::custom("stored proposal command is not pinned"));
        }
        if has_remote_machine(&command) {
            return Err(serde::de::Error::custom("stored proposal command names another machine"));
        }
        Ok(Self(command))
    }
}

/// A waiting proposal, as stored in `"proposals"`.
/// Deserialization verifies all invariants (pinned local library command, size bound, canonical local scope,
/// matching `scope_key`, and displayed `scope` bound to the executable command) so tampered/mismatched rows
/// stay inert in `Kept::unread`.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "RawProposal")]
pub(super) struct Proposal {
    pub kind: Line,
    pub signature: Sha256,
    pub scope_key: String,
    pub summary: Words,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub why: Option<Words>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub preview: Option<Words>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub target: Option<Words>,
    pub scope: OrAll<ToolScope>,
    pub command: LibraryCommand,
    pub proposed_by: ProposedBy,
    pub sessions: u32,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub seen_sessions: BTreeSet<SessionId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub similar_to: Option<ProposalId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conflict: Option<Words>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub room: Option<Words>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub locked: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub conversation: Option<ConversationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plugin: Option<PluginId>,
    #[serde(skip)]
    bytes: CachedBytes,
}

#[derive(Deserialize)]
struct RawProposal {
    kind: Line,
    signature: Sha256,
    scope_key: String,
    summary: Words,
    #[serde(default)]
    why: Option<Words>,
    #[serde(default)]
    preview: Option<Words>,
    #[serde(default)]
    target: Option<Words>,
    scope: OrAll<ToolScope>,
    command: LibraryCommand,
    proposed_by: ProposedBy,
    sessions: u32,
    #[serde(default)]
    seen_sessions: Vec<SessionId>,
    #[serde(default)]
    similar_to: Option<ProposalId>,
    #[serde(default)]
    conflict: Option<Words>,
    #[serde(default)]
    room: Option<Words>,
    #[serde(default)]
    locked: bool,
    #[serde(default)]
    conversation: Option<ConversationId>,
    #[serde(default)]
    plugin: Option<PluginId>,
}

impl TryFrom<RawProposal> for Proposal {
    type Error = String;

    fn try_from(raw: RawProposal) -> Result<Self, Self::Error> {
        if json_bytes(&raw.command.0) > PROPOSAL_COMMAND_BYTES_MAX {
            return Err("stored proposal command exceeds byte limit".into());
        }
        if matches!(raw.proposed_by.caller, Caller::Agent { agent, .. } if agent.machine.is_some()) {
            return Err("stored proposal was proposed by a visiting remote agent".into());
        }
        let expected_scope = canonical_scope(raw.scope.clone()).map_err(|e| e.message().to_string())?;
        if raw.scope != expected_scope {
            return Err("stored proposal scope is not canonical".into());
        }
        if raw.scope_key != canonical_scope_key(&raw.scope) {
            return Err("stored proposal scope_key does not match scope".into());
        }
        if let Some(cmd_scope) = command_scope(&raw.command.0) {
            let cmd_scope = canonical_scope(cmd_scope).map_err(|e| e.message().to_string())?;
            if raw.scope != cmd_scope {
                return Err("stored proposal scope does not match executable command scope".into());
            }
        }
        if raw.sessions == 0 {
            return Err("stored proposal has zero sessions".into());
        }
        let raw_seen_len = raw.seen_sessions.len();
        let seen_sessions: BTreeSet<SessionId> = raw.seen_sessions.into_iter().collect();
        if seen_sessions.len() != raw_seen_len || seen_sessions.len() > raw.sessions as usize {
            return Err("stored proposal has invalid seen_sessions".into());
        }
        Ok(Self {
            kind: raw.kind,
            signature: raw.signature,
            scope_key: raw.scope_key,
            summary: raw.summary,
            why: raw.why,
            preview: raw.preview,
            target: raw.target,
            scope: raw.scope,
            command: raw.command,
            proposed_by: raw.proposed_by,
            sessions: raw.sessions,
            seen_sessions,
            similar_to: raw.similar_to,
            conflict: raw.conflict,
            room: raw.room,
            locked: raw.locked,
            conversation: raw.conversation,
            plugin: raw.plugin,
            bytes: CachedBytes::default(),
        })
    }
}

impl Proposal {
    pub(super) fn byte_len(&self) -> usize {
        self.bytes.get_or(|| json_bytes(self))
    }
}

/// Step waiting for `on::command` during `proposal.approve`.
/// Its presence in `cx.waiting::<Approving>()` keeps concurrent approvals/dismissals out (`Busy`),
/// and `cx.done_for::<Approving>()` tells `ledger::change`/`chosen` who proposed it.
#[derive(Debug, Clone, PartialEq)]
pub(super) struct Approving {
    pub proposal: ProposalId,
    pub proposed_by: ProposedBy,
    pub command: CommandName,
}

/// Records a proposal in the user's Inbox, or returns the existing card if the same one already waits.
pub fn propose(cx: &mut Cx<'_>, what: Proposed) -> Result<ProposalId, Refusal> {
    if !proposes(what.command.name()) {
        return Err(Refusal::new(ErrorCode::WrongKind, "Only library changes can be proposed."));
    }
    if matches!(cx.caller, Caller::Agent { agent, .. } if agent.machine.is_some()) {
        return Err(Refusal::new(ErrorCode::BadArguments, "Only an agent on this machine can stage a proposal."));
    }
    let scope = canonical_scope(what.scope)?;
    let mut command = what.command;
    canonicalize_command(&mut command)?;
    if !is_pinned(&command) {
        return Err(Refusal::new(ErrorCode::BadArguments, "A proposal has to name the exact revision, hash, or digest it was made from."));
    }
    if has_remote_machine(&command) {
        return Err(Refusal::new(ErrorCode::BadArguments, "A proposal can only change items on this machine."));
    }
    if let Some(cmd_scope) = command_scope(&command) {
        let cmd_scope = canonical_scope(cmd_scope)?;
        if scope != cmd_scope {
            return Err(Refusal::new(ErrorCode::BadArguments, "The proposal's displayed scope must match its command's scope."));
        }
    }
    if json_bytes(&command) > PROPOSAL_COMMAND_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "This proposed command is too large for the Inbox."));
    }

    let scope_key = canonical_scope_key(&scope);
    let signature = what.signature.unwrap_or_else(|| command_signature(&command));
    rejected::check_allowed(cx.model, &signature, &what.kind, &scope_key)?;

    let (_, session) = cx.at();
    // Deduplicate by `(signature, kind, scope_key)`.
    let existing = cx.model[Ledger].proposals.iter().find(|(_, row)| row.signature == signature && row.kind == what.kind && row.scope_key == scope_key).map(|(id, _)| id.clone());
    if let Some(existing) = existing {
        if let Some(session) = session {
            let current_total = total_bytes(cx.model);
            let before_bytes = cx.model[Ledger].proposals.get(&existing).expect("just found").byte_len();
            let mut updated = cx.model[Ledger].proposals.get(&existing).expect("just found").clone();
            if updated.seen_sessions.insert(session) {
                updated.sessions = updated.sessions.saturating_add(1);
                updated.bytes.clear();
                let after_bytes = updated.byte_len();
                if current_total.saturating_sub(before_bytes).saturating_add(after_bytes) <= PROPOSALS_BYTES_MAX {
                    cx.model[Ledger].proposals.insert(existing.clone(), updated);
                    cx.lasts();
                }
            }
        }
        return Ok(existing);
    }

    let clean_line = |words: Words| Words::new(Line::cleaned(&hidden(words.told())).as_str());
    let clean_preview = |words: Words| Words::new(clean_text(&hidden(words.told())).as_str());
    let seen_sessions = session.into_iter().collect();
    let entry = Proposal {
        kind: what.kind,
        signature,
        scope_key,
        summary: clean_line(what.summary),
        why: what.why.map(clean_line),
        preview: what.preview.map(clean_preview),
        target: what.target.map(clean_line),
        scope,
        command: LibraryCommand(command),
        proposed_by: ProposedBy { caller: cx.caller.clone(), at: cx.now().wall },
        sessions: 1,
        seen_sessions,
        similar_to: what.similar_to,
        conflict: None,
        room: what.room.map(clean_line),
        locked: what.locked,
        conversation: what.conversation,
        plugin: what.plugin,
        bytes: CachedBytes::default(),
    };

    let entry_bytes = entry.byte_len();
    if cx.model[Ledger].proposals.len() >= PROPOSALS_MAX || total_bytes(cx.model).saturating_add(entry_bytes) > PROPOSALS_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::NoRoom, "The Inbox is full. Approve or dismiss waiting proposals first."));
    }

    let id = loop {
        let candidate = ProposalId::named(&cx.nonce()).expect("a short name");
        if cx.model[Ledger].proposals.find(&candidate).is_none() {
            break candidate;
        }
    };
    cx.model[Ledger].proposals.insert(id.clone(), entry);
    cx.lasts();
    Ok(id)
}

/// Called in the very unit in which a change approved from `proposal` finishes (`change::is_over` or `change::chooses`).
/// Removes the card atomically with the change, records the `ChangeId` for `ProposalApprove`'s reply, and emits `News::Decided`.
pub(super) fn is_done(cx: &mut Cx<'_>, proposal: ProposalId, change: ChangeId, by: Caller, proposed_by: ProposedBy) {
    cx.lasts();
    let command = cx.model[Ledger].proposals.remove(&proposal).map(|card| card.command.0.name());
    cx.model[Ledger].approved.insert(proposal.clone(), change);
    if let Some(command) = command {
        cx.tell(News::Decided { proposal, command, proposed_by, by, decision: ProposalDecision::Approved { change: Some(change) } });
    }
}

/// How many waiting proposals there are, for `AttentionView`.
pub fn in_attention(see: &See<'_>, into: &mut AttentionView) {
    into.proposals = see.model[Ledger].proposals.len() as u32;
}

/// Waiting proposals and any readability problem, for `AtlasView`.
pub fn proposals(see: &See<'_>) -> (Vec<ProposalRow>, Option<Line>) {
    let table = &see.model[Ledger].proposals;
    let mut rows: Vec<_> = table.iter().collect();
    rows.sort_by(|(id_a, a), (id_b, b)| Reverse(a.proposed_by.at).cmp(&Reverse(b.proposed_by.at)).then_with(|| id_a.cmp(id_b)));
    let list = rows.into_iter().map(|(id, card)| listed(see, id, card)).collect();
    let problem = table.has_unread().then(|| Line::cleaned("A newer Deckhand wrote some proposals that this one can't read. They are kept, and can't be acted on here."));
    (list, problem)
}

fn listed(see: &See<'_>, id: &ProposalId, card: &Proposal) -> ProposalRow {
    ProposalRow {
        proposal: id.clone(),
        kind: card.kind.clone(),
        summary: see.line(&card.summary),
        at: card.proposed_by.at,
        scope: sanitize_scope(see, &card.scope),
        why: card.why.as_ref().map(|w| see.line(w)),
        preview: card.preview.as_ref().map(|w| clean_text(&see.words(w))),
        target: card.target.as_ref().map(|w| see.line(w)),
        command: Some(OrNew::Known(card.command.0.name())),
        sessions: Some(card.sessions),
        similar_to: card.similar_to.clone(),
        conflict: card.conflict.as_ref().map(|w| see.line(w)),
        room: card.room.as_ref().map(|w| see.line(w)),
        locked: card.locked.then_some(true),
        conversation: card.conversation.clone(),
        agent: card.proposed_by.agent(),
        plugin: card.plugin.clone(),
    }
}

fn sanitize_scope(see: &See<'_>, scope: &OrAll<ToolScope>) -> OrAll<ToolScope> {
    match scope {
        OrAll::All(all) => OrAll::All(all.clone()),
        OrAll::This(ts) => {
            let folders = if see.is_elsewhere() {
                ts.folders.as_ref().map(|folders| {
                    let mapped: Vec<FileArg> = folders.as_slice().iter().map(|arg| sanitize_folder(see, arg)).collect();
                    NonEmpty::new(mapped).expect("still non-empty")
                })
            } else {
                ts.folders.clone()
            };
            let models = ts.models.as_ref().map(|models| {
                let mapped: Vec<Line> = models.as_slice().iter().map(|m| see.line(&Words::new(&hidden(m.as_str())))).collect();
                NonEmpty::new(mapped).expect("still non-empty")
            });
            OrAll::This(ToolScope { projects: ts.projects.clone(), folders, harnesses: ts.harnesses.clone(), models })
        }
    }
}

fn sanitize_folder(see: &See<'_>, arg: &FileArg) -> FileArg {
    if let Ok(place) = Place::new(arg.as_str()) {
        return see.file_of(&place).unwrap_or_else(|| opaque_folder(place.path().as_os_str().as_encoded_bytes(), place.name()));
    }
    let cleaned = see.line(&Words::new(&hidden(arg.as_str())));
    FileArg::new(cleaned.as_str()).or_else(|_| FileArg::new(format!("./{}", cleaned.as_str()))).unwrap_or_else(|_| opaque_folder(arg.as_str().as_bytes(), ""))
}

fn opaque_folder(key: &[u8], name: &str) -> FileArg {
    let digest = hash(key);
    let which: String = digest.0[..16].iter().map(|b| format!("{b:02x}")).collect();
    let safe = hidden(name);
    let with_name = (!safe.is_empty()).then(|| FileArg::new(format!("@{which}/{safe}")).ok()).flatten();
    with_name.unwrap_or_else(|| FileArg::new(format!("@{which}")).expect("32 hex digits are a handle"))
}

impl Handle<Ledger> for ProposalList {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ProposalsReply> {
        let see = cx.see();
        let (mut proposals, _) = proposals(&see);
        if let Some(limit) = self.limit {
            proposals.truncate(limit.get() as usize);
        }
        Ok(ProposalsReply { proposals }.into())
    }
}

impl Handle<Ledger> for ProposalApprove {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ProposalReply> {
        let card = match cx.model[Ledger].proposals.find(&self.proposal) {
            None => return Err(Refusal::new(ErrorCode::NotFound, format!("There is no proposal {}.", self.proposal))),
            Some(Err(_)) => return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote this proposal, so this one can't be approved here.")),
            Some(Ok(card)) => card.clone(),
        };
        if cx.waiting::<Approving>().any(|step| step.proposal == self.proposal) {
            return Err(Refusal::new(ErrorCode::Busy, format!("Proposal {} is already being approved.", self.proposal)));
        }
        let mut command = card.command.0;
        let command_name = command.name();
        if let Some(scope) = self.scope {
            replace_scope(&mut command, scope)?;
        }
        cx.wait(on::command(command), Approving { proposal: self.proposal, proposed_by: card.proposed_by, command: command_name })
    }
}

impl Step for Approving {
    type Came = Typed;
    type Reply = ProposalReply;

    fn go_on(self, cx: &mut Cx<'_>, came: Result<Typed, Refusal>) -> Outcome<ProposalReply> {
        let _reply = came?;
        let change = cx.model[Ledger].approved.remove(&self.proposal);
        // If the approved command succeeded without writing a ledger change row, remove the card now.
        if change.is_none() && cx.model[Ledger].proposals.remove(&self.proposal).is_some() {
            cx.lasts();
            cx.tell(News::Decided {
                proposal: self.proposal.clone(),
                command: self.command,
                proposed_by: self.proposed_by,
                by: cx.caller.clone(),
                decision: ProposalDecision::Approved { change: None },
            });
        }
        Ok(ProposalReply { proposal: self.proposal, change, rejection: None, warning: None }.into())
    }

    fn given_up(self, cx: &mut Cx<'_>, _why: GivenUp, said: &Refusal) {
        cx.model[Ledger].approved.remove(&self.proposal);
        if !is_conflict(said.code()) {
            return;
        }
        let Some(existing) = cx.model[Ledger].proposals.get(&self.proposal) else { return };
        let before_bytes = existing.byte_len();
        let others_bytes = total_bytes(cx.model).saturating_sub(before_bytes);
        let available = PROPOSALS_BYTES_MAX.saturating_sub(others_bytes);
        let mut updated = existing.clone();
        let cleaned = Line::cleaned(&hidden(said.message()));
        if let Some(conflict) = fit_conflict(&mut updated, cleaned.as_str(), available) {
            updated.conflict = Some(conflict);
            updated.bytes.clear();
            debug_assert!(others_bytes.saturating_add(updated.byte_len()) <= PROPOSALS_BYTES_MAX);
            cx.model[Ledger].proposals.insert(self.proposal, updated);
        }
    }
}

/// Fits a cleaned conflict message into the remaining `available` JSON byte budget for this card,
/// truncating with an ellipsis if needed, or returning `None` if even a minimal marker would exceed the bound.
fn fit_conflict(card: &mut Proposal, text: &str, available: usize) -> Option<Words> {
    card.conflict = Some(Words::new(text));
    card.bytes.clear();
    if card.byte_len() <= available {
        return card.conflict.take();
    }
    // Try fitting the longest char-boundary prefix plus an ellipsis.
    let boundaries: Vec<usize> = text.char_indices().map(|(i, _)| i).collect();
    let mut lo = 0usize;
    let mut hi = boundaries.len();
    let mut best: Option<Words> = None;
    while lo < hi {
        let mid = lo + (hi - lo) / 2;
        let prefix = &text[..boundaries[mid]];
        let candidate = Words::new(&format!("{prefix}…"));
        card.conflict = Some(candidate.clone());
        card.bytes.clear();
        if card.byte_len() <= available {
            best = Some(candidate);
            lo = mid + 1;
        } else {
            hi = mid;
        }
    }
    card.conflict = None;
    card.bytes.clear();
    best
}

impl Handle<Ledger> for ProposalDismiss {
    fn run(self, cx: &mut Cx<'_>) -> Outcome<ProposalReply> {
        let card = match cx.model[Ledger].proposals.find(&self.proposal) {
            None => return Err(Refusal::new(ErrorCode::NotFound, format!("There is no proposal {}.", self.proposal))),
            Some(Err(_)) => return Err(Refusal::new(ErrorCode::CoreOutdated, "A newer Deckhand wrote this proposal, so this one can't be dismissed here.")),
            Some(Ok(card)) => card.clone(),
        };
        if cx.waiting::<Approving>().any(|step| step.proposal == self.proposal) {
            return Err(Refusal::new(ErrorCode::Busy, format!("Proposal {} is being approved right now.", self.proposal)));
        }
        cx.model[Ledger].proposals.remove(&self.proposal);
        let rejection = (self.remember == Some(true)).then(|| rejected::record(cx, &card, self.reason.as_ref()));
        cx.lasts();
        let reason = self.reason.map(|line| Line::cleaned(&hidden(line.as_str())));
        cx.tell(News::Decided {
            proposal: self.proposal.clone(),
            command: card.command.0.name(),
            proposed_by: card.proposed_by,
            by: cx.caller.clone(),
            decision: ProposalDecision::Dismissed { rejection: rejection.clone(), reason },
        });
        Ok(ProposalReply { proposal: self.proposal, change: None, rejection, warning: None }.into())
    }
}

fn is_conflict(code: ErrorCode) -> bool {
    matches!(code, ErrorCode::Stale | ErrorCode::Conflict | ErrorCode::AlreadyExists | ErrorCode::NotFound | ErrorCode::Locked)
}

/// Whether every "as it is by then" in `command` is pinned down: revision, hash, digest of files, or concrete inline payload.
/// Commands that read mutable source bytes without carrying a digest (`AgentProfileAdopt`, `AgentProfileClone`, `AgentProfilePurge`,
/// native `SkillRemove`, template-backed `AgentProfileCreate`, `from`-backed `LibraryPromptCreate`, existing-template `LibraryTemplateSave`,
/// and `overwrite: true` `LibraryAdoptionRestore`) are refused.
pub(super) fn is_pinned(command: &Command) -> bool {
    match command {
        Command::SkillWrite(it) => match it.op {
            SkillOp::Add => it.scope.is_some(),
            SkillOp::Update | SkillOp::Archive | SkillOp::Unarchive => it.version.is_some() || it.hash.is_some(),
        },
        Command::SkillScope(it) => it.version.is_some() || it.hash.is_some(),
        Command::SkillTrust(it) => it.files.is_some(),
        Command::SkillAdopt(it) => it.digest.is_some() && it.except.as_ref().is_none_or(|list| list.windows(2).all(|w| w[0] < w[1])),
        Command::SkillGraduate(it) => it.version.is_some() || it.hash.is_some(),
        Command::SkillRemove(it) => it.version.is_some() && it.native.is_none(),
        Command::SkillPurge(it) => it.version.is_some(),
        Command::AgentProfileSet(it) => it.hash.is_some(),
        Command::AgentProfileCreate(it) => it.template.is_none(),
        Command::AgentProfileRemove(it) => it.hash.is_some(),
        Command::AgentProfileArchive(it) => it.hash.is_some(),
        Command::LibraryInstructionsSet(it) => it.hash.is_some(),
        Command::LibraryInstructionsAdopt(it) => it.digest.is_some(),
        Command::LibraryToolActivate(_) => true,
        Command::LibraryPromptCreate(it) => it.from.is_none(),
        Command::LibraryTemplateSave(it) => it.template.is_none(),
        Command::LibraryTemplateUnlink(_) => true,
        Command::LibraryAdoptionRestore(it) => it.overwrite != Some(true),
        Command::LibraryAdoptionPurge(_) => true,
        _ => false,
    }
}

/// The scope carried directly by `command`, if any. When present, the card's displayed `scope` is bound to match it.
fn command_scope(command: &Command) -> Option<OrAll<ToolScope>> {
    match command {
        Command::SkillWrite(it) => it.scope.clone(),
        Command::SkillScope(it) => it.scope.clone(),
        Command::SkillAdopt(it) => Some(it.scope.clone()),
        Command::AgentProfileSet(it) => Some(profile_tool_scope(&it.scope)),
        Command::AgentProfileCreate(it) => Some(profile_tool_scope(&it.scope)),
        Command::AgentProfileRemove(it) => Some(profile_tool_scope(&it.scope)),
        Command::AgentProfileArchive(it) => Some(profile_tool_scope(&it.scope)),
        Command::LibraryPromptCreate(it) => Some(profile_tool_scope(&it.scope)),
        Command::LibraryInstructionsSet(it) => Some(instruction_tool_scope(&it.harness)),
        Command::LibraryInstructionsAdopt(it) => Some(instruction_tool_scope(&it.harness)),
        Command::LibraryTemplateSave(it) => Some(harness_tool_scope(it.harness.clone())),
        Command::LibraryTemplateUnlink(it) => match &it.place {
            TemplatePlace::Project(project) => Some(project_tool_scope(*project)),
            TemplatePlace::Chats(_) => None,
        },
        _ => None,
    }
}

fn profile_tool_scope(scope: &ProfileScope) -> OrAll<ToolScope> {
    match scope {
        ProfileScope::Everywhere(_) => OrAll::ALL,
        ProfileScope::Project(p) => project_tool_scope(p.project),
    }
}

fn instruction_tool_scope(target: &InstructionTarget) -> OrAll<ToolScope> {
    match target {
        InstructionTarget::Everyone(_) => OrAll::ALL,
        InstructionTarget::Harness(h) => harness_tool_scope(h.harness.clone()),
    }
}

fn project_tool_scope(project: ProjectId) -> OrAll<ToolScope> {
    OrAll::This(ToolScope { projects: NonEmpty::new(vec![project]), folders: None, harnesses: None, models: None })
}

fn harness_tool_scope(harness: HarnessId) -> OrAll<ToolScope> {
    OrAll::This(ToolScope { projects: None, folders: None, harnesses: NonEmpty::new(vec![normalize_harness(harness)]), models: None })
}

fn has_remote_machine(command: &Command) -> bool {
    !matches!(machine_of(&mut command.clone()), Ok(None))
}

fn canonicalize_command(command: &mut Command) -> Result<(), Refusal> {
    match command {
        Command::SkillWrite(it) => {
            if let Some(scope) = it.scope.take() {
                it.scope = Some(canonical_scope(scope)?);
            }
        }
        Command::SkillScope(it) => {
            if let Some(scope) = it.scope.take() {
                it.scope = Some(canonical_scope(scope)?);
            }
        }
        Command::SkillAdopt(it) => {
            it.scope = canonical_scope(it.scope.clone())?;
            if let Some(except) = it.except.as_mut() {
                except.sort();
                except.dedup();
            }
        }
        Command::LibraryInstructionsSet(it) => {
            if let InstructionTarget::Harness(h) = &mut it.harness {
                h.harness = normalize_harness(h.harness.clone());
            }
        }
        Command::LibraryInstructionsAdopt(it) => {
            if let InstructionTarget::Harness(h) = &mut it.harness {
                h.harness = normalize_harness(h.harness.clone());
            }
        }
        Command::LibraryPromptCreate(it) => {
            it.harness = normalize_harness(it.harness.clone());
        }
        Command::LibraryTemplateSave(it) => {
            it.harness = normalize_harness(it.harness.clone());
        }
        Command::AgentProfileSet(it) => {
            if let Some(fields) = it.fields.as_mut()
                && let Some(OrAll::This(harnesses)) = fields.harnesses.as_mut()
            {
                harnesses.harnesses = normalize_harnesses(harnesses.harnesses.clone());
            }
        }
        Command::AgentProfileCreate(it) => {
            if let Some(fields) = it.fields.as_mut()
                && let Some(OrAll::This(harnesses)) = fields.harnesses.as_mut()
            {
                harnesses.harnesses = normalize_harnesses(harnesses.harnesses.clone());
            }
        }
        _ => {}
    }
    Ok(())
}

fn replace_scope(command: &mut Command, scope: OrAll<ToolScope>) -> Result<(), Refusal> {
    let scope = canonical_scope(scope)?;
    match command {
        Command::SkillWrite(it) => {
            it.scope = Some(scope);
            Ok(())
        }
        Command::SkillScope(it) => {
            it.scope = Some(scope);
            Ok(())
        }
        Command::SkillAdopt(it) => {
            it.scope = scope;
            Ok(())
        }
        _ => Err(Refusal::new(ErrorCode::BadArguments, "This proposal has no scope to replace.")),
    }
}

fn canonical_scope(scope: OrAll<ToolScope>) -> Result<OrAll<ToolScope>, Refusal> {
    match scope {
        OrAll::All(all) => Ok(OrAll::All(all)),
        OrAll::This(ts) => {
            if let Some(projects) = &ts.projects
                && projects.as_slice().iter().any(|project| project.machine.is_some())
            {
                return Err(Refusal::new(ErrorCode::BadArguments, "A proposal scope can only name projects on this machine."));
            }
            let folders = ts.folders.map(|items| {
                let mapped: Vec<FileArg> = items.as_slice().iter().cloned().map(normalize_folder).collect();
                sort_dedup(NonEmpty::new(mapped).expect("still non-empty"))
            });
            let harnesses = ts.harnesses.map(normalize_harnesses);
            Ok(OrAll::This(ToolScope { projects: ts.projects.map(sort_dedup), folders, harnesses, models: ts.models.map(sort_dedup) }))
        }
    }
}

fn normalize_harnesses(items: NonEmpty<HarnessId>) -> NonEmpty<HarnessId> {
    let mapped: Vec<HarnessId> = items.as_slice().iter().cloned().map(normalize_harness).collect();
    sort_dedup(NonEmpty::new(mapped).expect("still non-empty"))
}

/// Normalizes harness aliases (`agy` -> `antigravity`, matching `library/head.rs` & `library/scope.rs`).
fn normalize_harness(harness: HarnessId) -> HarnessId {
    if harness.as_str() == "agy" { HarnessId::new("antigravity").expect("known harness") } else { harness }
}

/// Lexically normalizes folder paths so equivalent spellings (`/w/a//b/` vs `/w/a/./x/../b`, `~/a//b/` vs `~/a/./b`) match.
fn normalize_folder(arg: FileArg) -> FileArg {
    match arg.kind() {
        FileKind::Whole(path) => Place::new(path).map_or(arg, |place| place.told().into()),
        FileKind::Home(inside) => {
            let norm = normalize_rel(inside);
            let s = if norm.is_empty() { "~/".into() } else { format!("~/{norm}") };
            FileArg::new(s).unwrap_or(arg)
        }
        FileKind::Relative(rel) => {
            let norm = normalize_rel(rel);
            if norm.is_empty() { arg } else { FileArg::new(norm).unwrap_or(arg) }
        }
        FileKind::Handle { checkout, inside } => {
            let norm = normalize_rel(inside);
            let hex: String = checkout.iter().map(|b| format!("{b:02x}")).collect();
            let s = if norm.is_empty() { format!("@{hex}") } else { format!("@{hex}/{norm}") };
            FileArg::new(s).unwrap_or(arg)
        }
    }
}

fn normalize_rel(path: &str) -> String {
    let mut parts: Vec<&str> = Vec::new();
    for part in path.split('/') {
        match part {
            "" | "." => {}
            ".." => {
                if parts.last().is_some_and(|last| *last != "..") {
                    parts.pop();
                } else {
                    parts.push("..");
                }
            }
            other => parts.push(other),
        }
    }
    parts.join("/")
}

/// A model without its provider and how hard it thinks: `us.openai.gpt-5.4:high` is `gpt-5.4` (matches `library/scope.rs::plain`).
fn normalize_model(model: &str) -> String {
    const HOW_HARD: [&str; 9] = ["off", "none", "minimal", "low", "medium", "high", "xhigh", "max", "0"];
    let small = model.trim().to_lowercase();
    if small == "<synthetic>" {
        return String::new();
    }
    let mut name = small.rsplit('/').next().unwrap_or_default();
    while let Some((provider, rest)) = name.split_once('.').filter(|(provider, rest)| !provider.is_empty() && !rest.is_empty())
        && provider.bytes().all(|c| c.is_ascii_lowercase() || matches!(c, b'-' | b'_'))
    {
        name = rest;
    }
    let bare = name.rsplit_once(':').filter(|(name, how)| !name.is_empty() && HOW_HARD.contains(how)).map(|(name, _)| name);
    bare.unwrap_or(name).trim().into()
}

fn sort_dedup<T: Ord>(items: NonEmpty<T>) -> NonEmpty<T> {
    let mut vec: Vec<T> = items.into();
    vec.sort();
    vec.dedup();
    NonEmpty::new(vec).expect("still non-empty")
}

fn canonical_scope_key(scope: &OrAll<ToolScope>) -> String {
    match scope {
        OrAll::All(_) => "all".into(),
        OrAll::This(ts) => {
            #[derive(Serialize)]
            struct Key<'a> {
                #[serde(skip_serializing_if = "Option::is_none")]
                projects: Option<&'a [ProjectId]>,
                #[serde(skip_serializing_if = "Option::is_none")]
                folders: Option<Vec<FileArg>>,
                #[serde(skip_serializing_if = "Option::is_none")]
                harnesses: Option<Vec<HarnessId>>,
                #[serde(skip_serializing_if = "Option::is_none")]
                models: Option<Vec<String>>,
            }
            let folders = ts.folders.as_ref().map(|items| {
                let mut v: Vec<FileArg> = items.as_slice().iter().cloned().map(normalize_folder).collect();
                v.sort();
                v.dedup();
                v
            });
            let harnesses = ts.harnesses.as_ref().map(|items| {
                let mut v: Vec<HarnessId> = items.as_slice().iter().cloned().map(normalize_harness).collect();
                v.sort();
                v.dedup();
                v
            });
            let models = ts.models.as_ref().map(|items| {
                let mut v: Vec<String> = items
                    .as_slice()
                    .iter()
                    .map(|m| {
                        let plain = normalize_model(m.as_str());
                        if plain.is_empty() { m.as_str().trim().to_lowercase() } else { plain }
                    })
                    .collect();
                v.sort();
                v.dedup();
                v
            });
            serde_json::to_string(&Key { projects: ts.projects.as_ref().map(NonEmpty::as_slice), folders, harnesses, models }).expect("ToolScope key serializes")
        }
    }
}

/// Stable hash of the pinned command without its scope, so the same change across different scopes shares a signature
/// (allowing a global `"all"` rejection to match narrower scopes while distinct scopes still get distinct cards).
fn command_signature(command: &Command) -> Sha256 {
    let mut normalized = command.clone();
    match &mut normalized {
        Command::SkillWrite(it) => it.scope = None,
        Command::SkillScope(it) => it.scope = None,
        Command::SkillAdopt(it) => it.scope = OrAll::ALL,
        _ => {}
    }
    let bytes = serde_json::to_vec(&normalized).expect("Command serializes");
    hash(&bytes)
}

fn total_bytes(model: &Model) -> usize {
    model[Ledger].proposals.iter().map(|(_, row)| row.byte_len()).sum()
}

fn clean_text(raw: &str) -> Text {
    let mut s = raw.replace('\0', "");
    if s.len() > TEXT_BYTES_MAX {
        let mut end = TEXT_BYTES_MAX;
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        s.truncate(end);
    }
    Text::new(s).expect("cleaned text")
}

/// What always holds for waiting proposals.
pub(super) fn check(model: &Model) {
    let ledger = &model[Ledger];
    assert!(ledger.proposals.len() <= PROPOSALS_MAX, "more proposals than are kept");
    assert!(total_bytes(model) <= PROPOSALS_BYTES_MAX, "proposals exceed byte limit");
    for (id, card) in ledger.proposals.iter() {
        assert!(proposes(card.command.0.name()), "{id} holds a command that cannot be proposed");
        assert!(is_pinned(&card.command.0), "{id} holds an unpinned command");
        assert!(!has_remote_machine(&card.command.0), "{id} names another machine");
        assert!(!matches!(card.proposed_by.caller, Caller::Agent { agent, .. } if agent.machine.is_some()), "{id} proposed by visiting remote agent");
        assert!(json_bytes(&card.command.0) <= PROPOSAL_COMMAND_BYTES_MAX, "{id} command exceeds byte limit");
        assert!(card.sessions >= 1, "{id} has zero sessions");
        assert!(card.seen_sessions.len() <= card.sessions as usize, "{id} has more seen_sessions than sessions");
        assert_eq!(canonical_scope(card.scope.clone()).ok().as_ref(), Some(&card.scope), "{id} scope is not canonical");
        assert_eq!(card.scope_key, canonical_scope_key(&card.scope), "{id} scope_key drifted");
        if let Some(cmd_scope) = command_scope(&card.command.0) {
            assert_eq!(canonical_scope(cmd_scope).ok().as_ref(), Some(&card.scope), "{id} displayed scope drifted from command scope");
        }
    }
    for (proposal, change) in ledger.approved.iter() {
        assert!(ledger.proposals.get(proposal).is_none(), "{proposal} was approved but its card is still waiting");
        assert!(ledger.changes.find(change).is_some(), "{proposal} points to missing change {change}");
    }
}
