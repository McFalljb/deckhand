//! Proposals: an agent's *ask* about a library item that lasts in the user's Inbox until approved or dismissed.
//!
//! What is stored is the whole pinned command (revision, hash, digest of files, sorted lists). Approving runs it via
//! `on::command` as the user's own, replacing its `scope` if requested, and removes the card in the very unit in which
//! the resulting change finishes.

use std::{cmp::Reverse, collections::BTreeSet};

use deckhand_files::secrets::{hidden, hidden_with_parts};
use deckhand_protocol::{
    activity::NonEmpty,
    caller::Caller,
    command::{
        Command, CommandName,
        library::{Inherited, InstructionTarget, ProfileFields, ProfileScope, ProposalApprove, ProposalDismiss, ProposalList, ProposalReply, ProposalRow, ProposalsReply, SkillOp, ToolScope},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ChangeId, ConversationId, PluginId, ProjectId, ProposalId, RejectionId, SessionId, machine_of},
    json::Typed,
    limits::TEXT_BYTES_MAX,
    text::{FileArg, FileKind, HarnessId, Line, Sha256, Text, Wall},
    version::OrNew,
    view::AttentionView,
    which::{OrAll, TemplatePlace, ThesePlaces, ToolPlace},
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
        review(&command).map_err(serde::de::Error::custom)?;
        Ok(Self(command))
    }
}

/// Whose native files were visible to the proposer. Approval cannot add another account or harness.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AdoptionInventory {
    All,
    Account { harness: HarnessId, folder: Option<Place> },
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    inventory: Option<AdoptionInventory>,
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
    #[serde(default)]
    inventory: Option<AdoptionInventory>,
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
        validate_reviewed(&raw.scope, raw.preview.as_ref(), &raw.command.0)?;
        if raw.scope_key != canonical_scope_key(&raw.scope) {
            return Err("stored proposal scope_key does not match scope".into());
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
            inventory: raw.inventory,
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
    adoption: Option<(AdoptionInventory, OrAll<ToolScope>)>,
}

/// Original review, retained through the last member of a batch, even after the first removes its Inbox card.
pub fn adoption_review(cx: &Cx<'_>) -> Result<Option<(AdoptionInventory, OrAll<ToolScope>)>, Refusal> {
    cx.done_for::<Approving>()
        .map(|approval| approval.adoption.clone().ok_or_else(|| Refusal::new(ErrorCode::Stale, "This adoption has no record of whose files were reviewed. Preview it again.")))
        .transpose()
}

/// Only the producer knows which inventory its preview covered. This is not input from the caller.
pub fn propose_adoption(cx: &mut Cx<'_>, what: Proposed, inventory: AdoptionInventory) -> Result<ProposalId, Refusal> {
    assert!(matches!(what.command, Command::SkillAdopt(_) | Command::AgentProfileAdopt(_)));
    record(cx, what, Some(inventory))
}

/// Records a proposal in the user's Inbox, or returns the existing card if the same one already waits.
pub fn propose(cx: &mut Cx<'_>, what: Proposed) -> Result<ProposalId, Refusal> {
    record(cx, what, None)
}
fn record(cx: &mut Cx<'_>, what: Proposed, inventory: Option<AdoptionInventory>) -> Result<ProposalId, Refusal> {
    if !library_proposes(what.command.name()) {
        return Err(Refusal::new(ErrorCode::WrongKind, "Only library changes can be proposed."));
    }
    if matches!(cx.caller, Caller::Agent { agent, .. } if agent.machine.is_some()) {
        return Err(Refusal::new(ErrorCode::BadArguments, "Only an agent on this machine can stage a proposal."));
    }
    let scope = canonicalize_scope(cx, what.scope)?;
    let mut command = what.command;
    canonicalize_command(cx, &mut command)?;
    if json_bytes(&command) > PROPOSAL_COMMAND_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "This proposed command is too large for the Inbox."));
    }
    let reviewed = review(&command).map_err(|msg| Refusal::new(ErrorCode::BadArguments, msg))?;
    let supplied_preview = what.preview.map(clean_preview);
    let preview = match (&reviewed.preview, supplied_preview) {
        (ExpectedPreview::Derived(expected), Some(supplied)) => {
            if expected.as_ref() != Some(&supplied) {
                return Err(Refusal::new(ErrorCode::BadArguments, "The proposal's preview must match its executable command."));
            }
            expected.clone()
        }
        (ExpectedPreview::Derived(expected), None) => expected.clone(),
        (ExpectedPreview::Optional, supplied) => supplied,
    };
    validate_reviewed(&scope, preview.as_ref(), &command).map_err(|msg| Refusal::new(ErrorCode::BadArguments, msg))?;

    let scope_key = canonical_scope_key(&scope);
    let signature = what.signature.unwrap_or_else(|| command_signature(&command));
    rejected::check_allowed(cx, &signature, &what.kind, &scope_key)?;

    let (_, session) = cx.at();
    // Never combine reviews of different harnesses or accounts.
    let existing =
        cx.model[Ledger].proposals.iter().find(|(_, row)| row.signature == signature && row.kind == what.kind && row.scope_key == scope_key && row.inventory == inventory).map(|(id, _)| id.clone());
    if let Some(existing) = existing {
        if let Some(session) = session {
            let current_total = total_bytes(cx.model);
            let before_bytes = cx.model[Ledger].proposals.get(&existing).expect("just found").byte_len();
            let mut updated = cx.model[Ledger].proposals.get(&existing).expect("just found").clone();
            if updated.seen_sessions.insert(session) {
                updated.sessions = updated.sessions.saturating_add(1);
                updated.bytes.clear();
                let after_bytes = updated.byte_len();
                if current_total.saturating_sub(before_bytes).saturating_add(after_bytes) > PROPOSALS_BYTES_MAX {
                    return Err(Refusal::new(ErrorCode::NoRoom, "The Inbox is full. Approve or dismiss waiting proposals first."));
                }
                cx.model[Ledger].proposals.insert(existing.clone(), updated);
                cx.lasts();
            }
        }
        return Ok(existing);
    }

    let clean_line = |words: Words| Words::new(Line::cleaned(&hidden(words.told())).as_str());
    let seen_sessions = session.into_iter().collect();
    let entry = Proposal {
        kind: what.kind,
        signature,
        scope_key,
        summary: clean_line(what.summary),
        why: what.why.map(clean_line),
        preview,
        target: what.target.map(clean_line),
        scope,
        command: LibraryCommand(command),
        inventory,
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
                let mapped: Vec<Line> = models.as_slice().iter().map(|m| sanitize_model(see, m)).collect();
                NonEmpty::new(mapped).expect("still non-empty")
            });
            OrAll::This(ToolScope { projects: ts.projects.clone(), folders, harnesses: ts.harnesses.clone(), models })
        }
    }
}

fn sanitize_model(see: &See<'_>, model: &Line) -> Line {
    let scrubbed = hidden(model.as_str());
    if see.is_elsewhere() && (scrubbed.contains('/') || scrubbed.contains('\\')) { Line::cleaned(concat!("[REDA", "CTED]")) } else { Line::cleaned(&scrubbed) }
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
            replace_scope(cx, &mut command, scope)?;
        }
        let adoption = card.inventory.map(|inventory| (inventory, card.scope));
        cx.wait(on::command(command), Approving { proposal: self.proposal, proposed_by: card.proposed_by, command: command_name, adoption })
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

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ExpectedPreview {
    /// Preview derived deterministically from the executable command's inline payload or choices;
    /// the stored preview must match this exact value.
    Derived(Option<Words>),
    /// Command carries no inline payload to derive a preview from; caller may supply a cleaned preview.
    Optional,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct Reviewed {
    pub scope: Option<OrAll<ToolScope>>,
    pub preview: ExpectedPreview,
}

impl Reviewed {
    fn unscoped() -> Self {
        Self { scope: None, preview: ExpectedPreview::Optional }
    }
    fn scoped(scope: OrAll<ToolScope>) -> Self {
        Self { scope: Some(scope), preview: ExpectedPreview::Optional }
    }
}

/// Commands that become a library proposal in the ledger (`agent.send` holds mail via `mail::admit::propose_send` instead).
pub(super) const fn library_proposes(command: CommandName) -> bool {
    proposes(command) && !matches!(command, CommandName::AgentSend)
}

/// Single fail-closed authority over an executable proposal `Command`:
/// checks that it is a local, proposable library command whose every mutable source and destructive effect is pinned,
/// and derives the required displayed `scope` and expected `preview` directly from the canonical executable command.
pub(super) fn review(command: &Command) -> Result<Reviewed, &'static str> {
    if !library_proposes(command.name()) {
        return Err("stored proposal command is not a library proposal");
    }
    if has_remote_machine(command) {
        return Err("a proposal can only change items on this machine");
    }
    match command {
        Command::SkillWrite(it) => {
            let pinned = match it.op {
                SkillOp::Add => it.scope.is_some(),
                SkillOp::Update | SkillOp::Archive | SkillOp::Unarchive => it.version.is_some() || it.hash.is_some(),
            };
            if !pinned {
                return Err("skill.write proposal must pin scope (on add) or version/hash");
            }
            Ok(Reviewed { scope: it.scope.clone(), preview: ExpectedPreview::Derived(it.body.as_ref().map(|b| clean_preview_str(b.as_str()))) })
        }
        Command::SkillScope(it) => {
            if it.version.is_none() && it.hash.is_none() {
                return Err("skill.scope proposal must pin version or hash");
            }
            Ok(Reviewed { scope: it.scope.clone(), preview: ExpectedPreview::Optional })
        }
        Command::SkillTrust(it) => {
            if it.files.is_none() {
                return Err("skill.trust proposal must pin files digest");
            }
            Ok(Reviewed::unscoped())
        }
        Command::SkillAdopt(it) => {
            if it.digest.is_none() || !it.except.as_ref().is_none_or(|list| is_strictly_sorted(list)) {
                return Err("skill.adopt proposal must pin digest and sorted except list");
            }
            Ok(Reviewed::scoped(it.scope.clone()))
        }
        Command::SkillGraduate(it) => {
            if it.version.is_none() && it.hash.is_none() {
                return Err("skill.graduate proposal must pin version or hash");
            }
            Ok(Reviewed::unscoped())
        }
        Command::SkillRemove(it) => {
            if it.version.is_none() || it.native.is_some() {
                return Err("skill.remove proposal must pin version and cannot target unpinned native files");
            }
            Ok(Reviewed::unscoped())
        }
        Command::SkillPurge(it) => {
            if it.version.is_none() {
                return Err("skill.purge proposal must pin version");
            }
            Ok(Reviewed::unscoped())
        }
        Command::AgentProfileSet(it) => {
            if it.hash.is_none() {
                return Err("agent_profile.set proposal must pin hash");
            }
            validate_profile_fields(it.fields.as_ref())?;
            Ok(Reviewed { scope: Some(profile_tool_scope(&it.scope)), preview: ExpectedPreview::Derived(it.text.as_ref().map(|t| clean_preview_str(t.as_str()))) })
        }
        Command::AgentProfileCreate(it) => {
            if it.template.is_some() {
                return Err("template-backed agent_profile.create cannot be proposed without a digest");
            }
            validate_profile_fields(it.fields.as_ref())?;
            Ok(Reviewed { scope: Some(profile_tool_scope(&it.scope)), preview: ExpectedPreview::Derived(it.body.as_ref().map(|b| clean_preview_str(b.as_str()))) })
        }
        Command::AgentProfileAdopt(it) => {
            if it.digest.is_none() {
                return Err("agent.profile.adopt proposal must pin digest");
            }
            Ok(Reviewed::scoped(profile_tool_scope(&it.scope)))
        }
        Command::AgentProfileRemove(it) => {
            if it.hash.is_none() {
                return Err("agent_profile.remove proposal must pin hash");
            }
            Ok(Reviewed::scoped(profile_tool_scope(&it.scope)))
        }
        Command::AgentProfileArchive(it) => {
            if it.hash.is_none() {
                return Err("agent_profile.archive proposal must pin hash");
            }
            Ok(Reviewed::scoped(profile_tool_scope(&it.scope)))
        }
        Command::LibraryInstructionsSet(it) => {
            if it.hash.is_none() {
                return Err("library.instructions_set proposal must pin hash");
            }
            Ok(Reviewed { scope: Some(instruction_tool_scope(&it.harness)), preview: ExpectedPreview::Derived(it.text.as_ref().map(|t| clean_preview_str(t.as_str()))) })
        }
        Command::LibraryInstructionsAdopt(it) => {
            if it.digest.is_none() {
                return Err("library.instructions_adopt proposal must pin digest");
            }
            Ok(Reviewed::scoped(instruction_tool_scope(&it.harness)))
        }
        Command::LibraryToolActivate(it) => {
            let mut projects = BTreeSet::new();
            let mut broad = false;
            let mut lines = Vec::with_capacity(it.choices.as_slice().len());
            for choice in it.choices.as_slice() {
                let place = match &choice.place {
                    ToolPlace::Default(_) => {
                        broad = true;
                        "default".to_string()
                    }
                    ToolPlace::Chats(_) => {
                        broad = true;
                        "chats".to_string()
                    }
                    ToolPlace::Project(project) => {
                        projects.insert(*project);
                        project.to_string()
                    }
                };
                let set = match choice.set {
                    Inherited::On => "on",
                    Inherited::Off => "off",
                    Inherited::Inherit => "inherit",
                };
                lines.push(format!("{place}: {} -> {set}", hidden_with_parts(choice.tool.as_str(), [])));
            }
            let scope = if broad { OrAll::ALL } else { OrAll::This(ToolScope { projects: NonEmpty::new(projects.into_iter().collect()), folders: None, harnesses: None, models: None }) };
            Ok(Reviewed { scope: Some(scope), preview: ExpectedPreview::Derived(Some(Words::new(clean_text(&lines.join("\n")).as_str()))) })
        }
        Command::LibraryPromptCreate(it) => {
            if it.from.is_some() {
                return Err("source-backed library.prompt_create cannot be proposed without a digest");
            }
            Ok(Reviewed::scoped(profile_tool_scope(&it.scope)))
        }
        Command::LibraryTemplateSave(it) => {
            if it.template.is_some() {
                return Err("template-backed library.template_save cannot be proposed without a digest");
            }
            Ok(Reviewed::scoped(harness_tool_scope(it.harness.clone())))
        }
        Command::LibraryTemplateUnlink(it) => {
            let scope = match &it.place {
                TemplatePlace::Project(project) => project_tool_scope(*project),
                TemplatePlace::Chats(_) => OrAll::ALL,
            };
            Ok(Reviewed::scoped(scope))
        }
        Command::LibraryAdoptionRestore(it) => {
            if it.overwrite == Some(true) || it.remove_copy == Some(true) {
                return Err("library.adoption_restore with overwrite or remove_copy cannot be proposed without a digest");
            }
            Ok(Reviewed::unscoped())
        }
        Command::LibraryAdoptionPurge(_) => Ok(Reviewed::unscoped()),
        _ => Err("a proposal has to name the exact revision, hash, or digest it was made from"),
    }
}

/// Shared review validation used identically at staging, deserialization (`TryFrom<RawProposal>`), and `check()`.
fn validate_reviewed(scope: &OrAll<ToolScope>, preview: Option<&Words>, command: &Command) -> Result<Reviewed, String> {
    let reviewed = review(command)?;
    validate_canonical_scope(scope)?;
    if let Some(req_scope) = &reviewed.scope {
        validate_canonical_scope(req_scope)?;
        if scope != req_scope {
            return Err("proposal scope does not match executable command scope".into());
        }
    }
    if let ExpectedPreview::Derived(expected) = &reviewed.preview
        && preview != expected.as_ref()
    {
        return Err("proposal preview does not match executable command payload".into());
    }
    Ok(reviewed)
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
    OrAll::This(ToolScope { projects: None, folders: None, harnesses: NonEmpty::new(vec![harness]), models: None })
}

fn has_remote_machine(command: &Command) -> bool {
    !matches!(machine_of(&mut command.clone()), Ok(None))
}

fn canonicalize_command(cx: &Cx<'_>, command: &mut Command) -> Result<(), Refusal> {
    match command {
        Command::SkillWrite(it) => {
            if let Some(scope) = it.scope.take() {
                it.scope = Some(canonicalize_scope(cx, scope)?);
            }
        }
        Command::SkillScope(it) => {
            if let Some(scope) = it.scope.take() {
                it.scope = Some(canonicalize_scope(cx, scope)?);
            }
        }
        Command::SkillAdopt(it) => {
            it.scope = canonicalize_scope(cx, it.scope.clone())?;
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
            if let Some(fields) = it.fields.as_mut() {
                canonicalize_profile_fields(cx, fields)?;
            }
        }
        Command::AgentProfileCreate(it) => {
            if let Some(fields) = it.fields.as_mut() {
                canonicalize_profile_fields(cx, fields)?;
            }
        }
        _ => {}
    }
    Ok(())
}

fn replace_scope(cx: &Cx<'_>, command: &mut Command, scope: OrAll<ToolScope>) -> Result<(), Refusal> {
    let scope = canonicalize_scope(cx, scope)?;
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

fn canonicalize_profile_fields(cx: &Cx<'_>, fields: &mut ProfileFields) -> Result<(), Refusal> {
    if let Some(OrAll::This(harnesses)) = fields.harnesses.as_mut() {
        harnesses.harnesses = normalize_harnesses(harnesses.harnesses.clone());
    }
    if let Some(places) = fields.projects.take() {
        fields.projects = Some(canonicalize_places(cx, places)?);
    }
    Ok(())
}

fn canonicalize_places(cx: &Cx<'_>, places: OrAll<ThesePlaces>) -> Result<OrAll<ThesePlaces>, Refusal> {
    match places {
        OrAll::All(all) => Ok(OrAll::All(all)),
        OrAll::This(tp) => {
            if let Some(projects) = &tp.projects
                && projects.as_slice().iter().any(|project| project.machine.is_some())
            {
                return Err(Refusal::new(ErrorCode::BadArguments, "A proposal can only name projects on this machine."));
            }
            let folders = match tp.folders {
                None => None,
                Some(items) => {
                    let mut mapped = Vec::with_capacity(items.as_slice().len());
                    for arg in items.as_slice() {
                        let place = cx.place(arg, None).map_err(|_| Refusal::new(ErrorCode::BadArguments, format!("Folder {arg} cannot be resolved without a base folder.")))?;
                        mapped.push(FileArg::from(place.told()));
                    }
                    Some(sort_dedup(NonEmpty::new(mapped).expect("still non-empty")))
                }
            };
            Ok(OrAll::This(ThesePlaces { projects: tp.projects.map(sort_dedup), folders }))
        }
    }
}

fn validate_profile_fields(fields: Option<&ProfileFields>) -> Result<(), &'static str> {
    let Some(fields) = fields else { return Ok(()) };
    if let Some(OrAll::This(harnesses)) = &fields.harnesses
        && (harnesses.harnesses.as_slice().iter().any(|h| h.as_str() == "agy") || !is_strictly_sorted(harnesses.harnesses.as_slice()))
    {
        return Err("profile harnesses are not canonical");
    }
    if let Some(OrAll::This(tp)) = &fields.projects {
        if let Some(projects) = &tp.projects {
            if projects.as_slice().iter().any(|p| p.machine.is_some()) {
                return Err("profile projects name another machine");
            }
            if !is_strictly_sorted(projects.as_slice()) {
                return Err("profile projects are not canonical");
            }
        }
        if let Some(folders) = &tp.folders
            && (!folders.as_slice().iter().all(is_canonical_folder) || !is_strictly_sorted(folders.as_slice()))
        {
            return Err("profile folders are not canonical");
        }
    }
    Ok(())
}

/// Resolves folders once through `Cx::place` into canonical `Place` paths (refusing unresolved relatives without a base),
/// normalizes harness aliases, rejects remote project IDs, and sorts/dedups every list.
pub fn canonicalize_scope(cx: &Cx<'_>, scope: OrAll<ToolScope>) -> Result<OrAll<ToolScope>, Refusal> {
    match scope {
        OrAll::All(all) => Ok(OrAll::All(all)),
        OrAll::This(ts) => {
            if let Some(projects) = &ts.projects
                && projects.as_slice().iter().any(|project| project.machine.is_some())
            {
                return Err(Refusal::new(ErrorCode::BadArguments, "A proposal scope can only name projects on this machine."));
            }
            let folders = match ts.folders {
                None => None,
                Some(items) => {
                    let mut mapped = Vec::with_capacity(items.as_slice().len());
                    for arg in items.as_slice() {
                        let place = cx.place(arg, None).map_err(|_| Refusal::new(ErrorCode::BadArguments, format!("Folder {arg} cannot be resolved without a base folder.")))?;
                        mapped.push(FileArg::from(place.told()));
                    }
                    Some(sort_dedup(NonEmpty::new(mapped).expect("still non-empty")))
                }
            };
            let harnesses = ts.harnesses.map(normalize_harnesses);
            Ok(OrAll::This(ToolScope { projects: ts.projects.map(sort_dedup), folders, harnesses, models: ts.models.map(sort_dedup) }))
        }
    }
}

/// Validates that a stored `scope` is already in canonical form without consulting ambient home.
fn validate_canonical_scope(scope: &OrAll<ToolScope>) -> Result<(), String> {
    let OrAll::This(ts) = scope else { return Ok(()) };
    if let Some(projects) = &ts.projects {
        if projects.as_slice().iter().any(|p| p.machine.is_some()) {
            return Err("proposal scope names another machine".into());
        }
        if !is_strictly_sorted(projects.as_slice()) {
            return Err("proposal scope projects are not canonical".into());
        }
    }
    if let Some(folders) = &ts.folders
        && (!folders.as_slice().iter().all(is_canonical_folder) || !is_strictly_sorted(folders.as_slice()))
    {
        return Err("proposal scope folders are not canonical".into());
    }
    if let Some(harnesses) = &ts.harnesses
        && (harnesses.as_slice().iter().any(|h| h.as_str() == "agy") || !is_strictly_sorted(harnesses.as_slice()))
    {
        return Err("proposal scope harnesses are not canonical".into());
    }
    if let Some(models) = &ts.models
        && !is_strictly_sorted(models.as_slice())
    {
        return Err("proposal scope models are not canonical".into());
    }
    Ok(())
}

fn is_canonical_folder(arg: &FileArg) -> bool {
    matches!(arg.kind(), FileKind::Whole(path) if Place::new(path).is_ok_and(|place| place.told().as_str() == path))
}

fn is_strictly_sorted<T: Ord>(items: &[T]) -> bool {
    items.windows(2).all(|w| w[0] < w[1])
}

fn normalize_harnesses(items: NonEmpty<HarnessId>) -> NonEmpty<HarnessId> {
    let mapped: Vec<HarnessId> = items.as_slice().iter().cloned().map(normalize_harness).collect();
    sort_dedup(NonEmpty::new(mapped).expect("still non-empty"))
}

/// Normalizes harness aliases (`agy` -> `antigravity`, matching `library/head.rs` & `library/scope.rs`).
fn normalize_harness(harness: HarnessId) -> HarnessId {
    if harness.as_str() == "agy" { HarnessId::new("antigravity").expect("known harness") } else { harness }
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

#[derive(Serialize, Deserialize)]
struct ScopeKey {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    projects: Option<Vec<ProjectId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    folders: Option<Vec<FileArg>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    harnesses: Option<Vec<HarnessId>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    models: Option<Vec<String>>,
}

/// Stable deduplication / dismissal key for an already-canonical `scope`.
fn canonical_scope_key(scope: &OrAll<ToolScope>) -> String {
    match scope {
        OrAll::All(_) => "all".into(),
        OrAll::This(ts) => {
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
            let key = ScopeKey {
                projects: ts.projects.as_ref().map(|p| p.as_slice().to_vec()),
                folders: ts.folders.as_ref().map(|f| f.as_slice().to_vec()),
                harnesses: ts.harnesses.as_ref().map(|h| h.as_slice().to_vec()),
                models,
            };
            serde_json::to_string(&key).expect("ToolScope key serializes")
        }
    }
}

/// Context-aware comparison so legacy persisted dismissal keys containing `~` / `~/...` still match resolved `Place` keys.
pub(super) fn legacy_scope_key_matches(cx: &Cx<'_>, stored: &str, current: &str) -> bool {
    if !stored.contains('~') {
        return false;
    }
    let Ok(mut key) = serde_json::from_str::<ScopeKey>(stored) else { return false };
    let Some(folders) = key.folders.as_mut() else { return false };
    let mut resolved = Vec::with_capacity(folders.len());
    for arg in folders.iter() {
        let Ok(place) = cx.place(arg, None) else { return false };
        resolved.push(FileArg::from(place.told()));
    }
    resolved.sort();
    resolved.dedup();
    *folders = resolved;
    serde_json::to_string(&key).is_ok_and(|canonical| canonical == current)
}

fn clean_preview(words: Words) -> Words {
    clean_preview_str(words.told())
}

fn clean_preview_str(raw: &str) -> Words {
    Words::new(clean_text(&hidden_with_parts(raw, [])).as_str())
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
    let s = raw.replace('\0', "");
    if let Ok(text) = Text::new(s.clone()) {
        return text;
    }
    let mut hi = s.len().min(TEXT_BYTES_MAX);
    while !s.is_char_boundary(hi) {
        hi -= 1;
    }
    if let Ok(text) = Text::new(s[..hi].to_owned()) {
        return text;
    }
    let mut lo = 0usize;
    while lo < hi {
        let mut mid = lo + (hi - lo).div_ceil(2);
        while mid < hi && !s.is_char_boundary(mid) {
            mid += 1;
        }
        if mid == hi {
            break;
        }
        if Text::new(s[..mid].to_owned()).is_ok() {
            lo = mid;
        } else {
            hi = mid;
        }
    }
    Text::new(s[..lo].to_owned()).expect("prefix within JSON limit")
}

/// What always holds for waiting proposals.
pub(super) fn check(model: &Model) {
    let ledger = &model[Ledger];
    assert!(ledger.proposals.len() <= PROPOSALS_MAX, "more proposals than are kept");
    assert!(total_bytes(model) <= PROPOSALS_BYTES_MAX, "proposals exceed byte limit");
    for (id, card) in ledger.proposals.iter() {
        validate_reviewed(&card.scope, card.preview.as_ref(), &card.command.0).unwrap_or_else(|e| panic!("{id}: {e}"));
        assert!(!matches!(card.proposed_by.caller, Caller::Agent { agent, .. } if agent.machine.is_some()), "{id} proposed by visiting remote agent");
        assert!(json_bytes(&card.command.0) <= PROPOSAL_COMMAND_BYTES_MAX, "{id} command exceeds byte limit");
        assert!(card.sessions >= 1, "{id} has zero sessions");
        assert!(card.seen_sessions.len() <= card.sessions as usize, "{id} has more seen_sessions than sessions");
        assert_eq!(card.scope_key, canonical_scope_key(&card.scope), "{id} scope_key drifted");
    }
    for (proposal, change) in ledger.approved.iter() {
        assert!(ledger.proposals.get(proposal).is_none(), "{proposal} was approved but its card is still waiting");
        assert!(ledger.changes.find(change).is_some(), "{proposal} points to missing change {change}");
    }
}
