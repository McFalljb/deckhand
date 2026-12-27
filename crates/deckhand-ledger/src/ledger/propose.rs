//! Proposals: an agent's *ask* about a library item that lasts in the user's Inbox until approved or dismissed.
//!
//! What is stored is the whole pinned command (revision, hash, digest of files, sorted lists). Approving runs it via
//! `on::command` as the user's own, replacing its `scope` if requested, and removes the card in the very unit in which
//! the resulting change finishes.

use std::cmp::Reverse;

use deckhand_files::secrets::hidden;
use deckhand_protocol::{
    activity::NonEmpty,
    caller::Caller,
    command::{
        Command, CommandName,
        library::{ProposalApprove, ProposalDismiss, ProposalList, ProposalReply, ProposalRow, ProposalsReply, SkillOp, ToolScope},
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ChangeId, ConversationId, PluginId, ProposalId, RejectionId, SessionId, machine_of},
    json::Typed,
    limits::TEXT_BYTES_MAX,
    text::{FileArg, Line, Sha256, Text, Wall},
    version::OrNew,
    view::AttentionView,
    which::OrAll,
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
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seen_sessions: Vec<SessionId>,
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

/// Maximum distinct session ids stored per card for deduplication counts.
const SEEN_SESSIONS_MAX: usize = 64;

/// Records a proposal in the user's Inbox, or returns the existing card if the same one already waits.
pub fn propose(cx: &mut Cx<'_>, what: Proposed) -> Result<ProposalId, Refusal> {
    if !proposes(what.command.name()) {
        return Err(Refusal::new(ErrorCode::WrongKind, "Only library changes can be proposed."));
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
    if json_bytes(&command) > PROPOSAL_COMMAND_BYTES_MAX {
        return Err(Refusal::new(ErrorCode::TooLarge, "This proposed command is too large for the Inbox."));
    }

    let scope_key = canonical_scope_key(&scope);
    let signature = what.signature.unwrap_or_else(|| command_signature(&command));
    if rejected::is_rejected(cx.model, &signature, &what.kind, &scope_key).is_some() {
        return Err(Refusal::new(ErrorCode::Declined, "The user turned this down."));
    }

    let (_, session) = cx.at();
    // Deduplicate by `(signature, kind, scope_key)`.
    let existing = cx.model[Ledger].proposals.iter().find(|(_, row)| row.signature == signature && row.kind == what.kind && row.scope_key == scope_key).map(|(id, _)| id.clone());
    if let Some(existing) = existing {
        if let Some(session) = session {
            let current_total = total_bytes(cx.model);
            let before_bytes = cx.model[Ledger].proposals.get(&existing).expect("just found").byte_len();
            let mut updated = cx.model[Ledger].proposals.get(&existing).expect("just found").clone();
            if !updated.seen_sessions.contains(&session) {
                updated.sessions = updated.sessions.saturating_add(1);
                if updated.seen_sessions.len() < SEEN_SESSIONS_MAX {
                    updated.seen_sessions.push(session);
                }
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
    if !see.is_elsewhere() {
        return scope.clone();
    }
    match scope {
        OrAll::All(all) => OrAll::All(all.clone()),
        OrAll::This(ts) => {
            let folders = ts.folders.as_ref().map(|folders| {
                let mapped: Vec<FileArg> = folders
                    .as_slice()
                    .iter()
                    .map(|arg| match Place::new(arg.as_str()) {
                        Ok(place) => see.file(&place),
                        Err(_) => FileArg::new(see.line(&Words::new(arg.as_str())).as_str()).unwrap_or_else(|_| arg.clone()),
                    })
                    .collect();
                NonEmpty::new(mapped).expect("still non-empty")
            });
            OrAll::This(ToolScope { folders, ..ts.clone() })
        }
    }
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
        if is_conflict(said.code())
            && let Some(card) = cx.model[Ledger].proposals.change(&self.proposal)
        {
            card.conflict = Some(Words::new(Line::cleaned(&hidden(said.message())).as_str()));
            card.bytes.clear();
        }
    }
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

/// Whether every "as it is by then" in `command` is pinned down: revision, hash, digest of files, or concrete target.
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
        Command::SkillRemove(it) => it.version.is_some() || it.native.is_some(),
        Command::SkillPurge(it) => it.version.is_some(),
        Command::AgentProfileSet(it) => it.hash.is_some(),
        Command::AgentProfileRemove(it) => it.hash.is_some(),
        Command::AgentProfileArchive(it) => it.hash.is_some(),
        Command::AgentProfileAdopt(it) => matches!(it.which, OrAll::This(_)),
        Command::LibraryInstructionsSet(it) => it.hash.is_some(),
        Command::LibraryInstructionsAdopt(it) => it.digest.is_some(),
        Command::AgentProfileCreate(_)
        | Command::AgentProfileClone(_)
        | Command::AgentProfilePurge(_)
        | Command::LibraryToolActivate(_)
        | Command::LibraryPromptCreate(_)
        | Command::LibraryTemplateSave(_)
        | Command::LibraryTemplateUnlink(_)
        | Command::LibraryAdoptionRestore(_)
        | Command::LibraryAdoptionPurge(_) => true,
        _ => false,
    }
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
            Ok(OrAll::This(ToolScope { projects: ts.projects.map(sort_dedup), folders: ts.folders.map(sort_dedup), harnesses: ts.harnesses.map(sort_dedup), models: ts.models.map(sort_dedup) }))
        }
    }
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
        OrAll::This(ts) => serde_json::to_string(ts).expect("ToolScope serializes"),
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
        assert!(json_bytes(&card.command.0) <= PROPOSAL_COMMAND_BYTES_MAX, "{id} command exceeds byte limit");
        assert!(card.sessions >= 1, "{id} has zero sessions");
        assert_eq!(card.scope_key, canonical_scope_key(&card.scope), "{id} scope_key drifted");
    }
    for (proposal, change) in ledger.approved.iter() {
        assert!(ledger.proposals.get(proposal).is_none(), "{proposal} was approved but its card is still waiting");
        assert!(ledger.changes.find(change).is_some(), "{proposal} points to missing change {change}");
    }
}
