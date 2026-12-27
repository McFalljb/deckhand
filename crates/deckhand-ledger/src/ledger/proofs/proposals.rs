//! What proposals and remembered dismissals promise:
//! - Prove first (b): killing after every leaving step during approval leaves card OR change, never both, never neither.
//! - Prove first (c): what was proposed is done to the byte, or refused and recorded as `conflict` on the card.
//! - Scope replacement, user warnings, busy on concurrent approve/dismiss, dual attribution, dismiss+remember atomicity,
//!   rejection enforcement, restore, deduplication, all five limits, downgrade/unread safety, `in_attention`, `proposals()`,
//!   `News::Decided`, and secret/path redaction.

use std::time::Duration;

use deckhand_protocol::{
    activity::NonEmpty,
    authority::{Is, Target},
    caller::Caller,
    command::{
        Command, CommandArgs, CommandName,
        desk::ConfirmCancel,
        library::{
            AgentProfileAdopt, AgentProfileArchive, AgentProfileClone, AgentProfileCreate, AgentProfilePurge, AgentProfileRemove, AgentProfileSet, LedgerKind, LibraryAdoptionPurge,
            LibraryAdoptionRestore, LibraryInstructionsAdopt, LibraryInstructionsSet, LibraryPromptCreate, LibraryTemplateSave, LibraryTemplateUnlink, LibraryToolActivate, PlacedChoice,
            ProfileEverywhere, ProfileFields, ProfileScope, ProposalApprove, ProposalDismiss, ProposalList, ProposalRejected, ProposalReply, ProposalRestore, SkillAdopt, SkillGraduate, SkillOp,
            SkillPurge, SkillRemove, SkillReply, SkillScope, SkillStatus, SkillTrust, SkillVerify, SkillWrite, ToolScope,
        },
    },
    error::{ErrorCode, Refusal},
    id::{AgentId, ChangeId, ProjectId, ProposalId, RejectionId, SessionId},
    limits::TEXT_BYTES_MAX,
    number::Positive,
    policy::{Act, Decision, Level, PolicyAct, PolicyChange, Reach},
    text::{FileArg, Line, Sha256, Text, Wall},
    view::AttentionView,
    which::{ForOneHarness, FromSource, OneSkill, OrAll, TemplatePlace, TheseHarnesses, ThesePlaces, ToolPlace, Yes},
};

use super::*;
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        command::commands,
        io::files::{New, NewFile},
        testing::{Cast, Desk, Ends, Heard, Someone, always, cast, for_agent, setup},
        tokens::{Gets, Token},
    },
    ledger::{
        Change, Image, Ledger, News as LedgerNews, Part, ProposalDecision, Proposed, change, chosen, in_attention, proposals,
        propose::{self, review},
        proposed_by,
        testing::says,
    },
    limits::{PROPOSAL_COMMAND_BYTES_MAX, PROPOSALS_MAX, REJECTIONS_MAX},
    model::{
        Domain, News as AnyNews,
        place::{Place, Words},
        rows::state,
    },
    policy::{
        Policy,
        testing::{check_all, is_on},
    },
    probe::Probe,
    views::See,
};

// ---- stand-in library domain for proposal proofs

state! {
    pub struct MockLib {
        /// Last scope actually received by `SkillWrite::run` (proves `ProposalApprove.scope` replaces it).
        ran_scope: Live<(), String>,
        /// Last pinned hash received by `SkillWrite::run` or `LibraryInstructionsSet::run`.
        ran_hash: Live<(), Option<Sha256>>,
        /// Current instructions text in `MockLib`: `LibraryInstructionsSet::run` guards overwrites ONLY via `self.hash`.
        instructions: Live<(), String>,
        /// Recorded `News::Decided` summaries for assertions.
        decided: Live<u64, String>,
    }
}
#[allow(dead_code, reason = "MockLib emits no news of its own")]
pub enum News {}

impl Domain for MockLib {
    commands! { SkillWrite LibraryInstructionsSet }
    fn hear(cx: &mut Cx<'_>, news: &AnyNews) {
        if let Some(LedgerNews::Decided { proposal, command, proposed_by, by, decision }) = news.of::<LedgerNews>() {
            let n = cx.model[MockLib].decided.len() as u64;
            let what = match decision {
                ProposalDecision::Approved { change } => format!("approved:{proposal}:{command}:{:?}:{:?}:{change:?}", proposed_by.caller, by),
                ProposalDecision::Dismissed { rejection, reason } => format!("dismissed:{proposal}:{command}:{:?}:{:?}:{rejection:?}:{reason:?}", proposed_by.caller, by),
            };
            cx.model[MockLib].decided.insert(n, what);
        }
    }
}

/// Stand-in `SkillWrite`:
/// - `body`: `"was>to"` writes `/w/<skill>` (and `/w/<skill>.b` if `description == "two files"`);
///   `"choose"` writes a store choice via `ledger::chosen`;
///   `"noop"` succeeds without a ledger row.
/// - `description == "warn"` triggers a `Warning` during `run` (to prove user warning on approval).
/// - `hash`: when `Some(h)`, verifies `Image::of_new(was).hash() == h` on `run`, or if `Probe["disk_hash"]` is set, compares against that.
impl Handle<MockLib> for SkillWrite {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: false }))
    }
    fn warns(&self, cx: &Cx<'_>) -> Option<Warning> {
        if self.description.as_ref().is_some_and(|d| d.as_str() == "warn") || cx.model[Probe].row("warn_skill").is_some() {
            Some(Warning::new(&self.skill, format!("Local edits to {} would be overwritten.", self.skill)))
        } else {
            None
        }
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        let scope = self.scope.clone().unwrap_or(OrAll::ALL);
        let summary = Words::new(&format!("Update skill {} at {}", self.skill, self.why.as_ref().map_or("library", |w| w.as_str())));
        let proposal = propose::propose(
            cx,
            Proposed {
                kind: Line::new("skill").unwrap(),
                summary,
                why: self.why.as_ref().map(|w| Words::new(w.as_str())),
                preview: self.body.as_ref().map(|b| Words::new(b.as_str())),
                target: Some(Words::new(&format!("/w/{}", self.skill))),
                scope,
                command: self.clone().into(),
                signature: None,
                similar_to: None,
                room: Some(Words::new("skills")),
                locked: self.locked.unwrap_or(false),
                conversation: None,
                plugin: None,
            },
        )?;
        Ok(SkillReply { skill: self.skill, version: 1, status: SkillStatus::Active, change: None, proposal: Some(proposal) }.into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<SkillReply> {
        let scope_str = serde_json::to_string(&self.scope).unwrap();
        cx.model[MockLib].ran_scope.insert((), scope_str);
        cx.model[MockLib].ran_hash.insert((), self.hash);
        let body = self.body.as_ref().map_or("noop", |b| b.as_str());
        if body == "noop" {
            return Ok(SkillReply { skill: self.skill, version: 1, status: SkillStatus::Active, change: None, proposal: None }.into());
        }
        let action = Line::new("saved").unwrap();
        if body == "choose" {
            let what = Line::new(format!("skill:{}", self.skill)).unwrap();
            let id = chosen(cx, LedgerKind::Skill, action, what, None, |_| probe::a_script("set undo 1"));
            return Ok(SkillReply { skill: self.skill, version: 1, status: SkillStatus::Active, change: Some(id), proposal: None }.into());
        }
        let Some((was_txt, to_txt)) = body.split_once('>') else {
            return Err(Refusal::new(ErrorCode::BadArguments, "expected was>to"));
        };
        let to_new = |txt: &str| (txt != "-").then(|| New::File(NewFile { text: txt.as_bytes().into(), mode: 0o644 }));
        let was_img = to_new(was_txt).map_or(Image::Nothing, |new| Image::of_new(&new));
        // If `hash` was pinned, verify it matches what `was` says.
        if let Some(expected_hash) = self.hash
            && expected_hash != was_img.hash()
        {
            return Err(Refusal::new(ErrorCode::Stale, "The skill changed since this proposal was made."));
        }
        let mut files = vec![format!("/w/{}", self.skill)];
        if self.description.as_ref().is_some_and(|d| d.as_str() == "two files") {
            files.push(format!("/w/{}.b", self.skill));
        }
        let parts = files.iter().map(|at| Part::Whole { at: Place::new(at).unwrap(), was: was_img, to: to_new(to_txt) }).collect();
        let on = change(cx, Change { kind: LedgerKind::Skill, action, summary: Some(Words::new(&format!("Updated {}", self.skill))), why: None, parts, is_kept: true })?;
        cx.wait(on, WroteSkill(self.skill))
    }
}

#[derive(Debug, Clone, PartialEq)]
struct WroteSkill(deckhand_protocol::id::SkillId);
impl Step for WroteSkill {
    type Came = ChangeId;
    type Reply = SkillReply;
    fn go_on(self, _: &mut Cx<'_>, came: Result<ChangeId, Refusal>) -> Outcome<SkillReply> {
        let change = came?;
        Ok(SkillReply { skill: self.0, version: 1, status: SkillStatus::Active, change: Some(change), proposal: None }.into())
    }
}

impl Handle<MockLib> for LibraryInstructionsSet {
    fn about(&self, _: &Cx<'_>) -> Result<Target, Refusal> {
        Ok(Target::new(Reach::OwnSession, Is::LibraryItem { granted: false }))
    }
    fn propose(self, cx: &mut Cx<'_>) -> Outcome<deckhand_protocol::command::library::InstructionReply> {
        let scope = match &self.harness {
            deckhand_protocol::command::library::InstructionTarget::Everyone(_) => OrAll::ALL,
            deckhand_protocol::command::library::InstructionTarget::Harness(h) => {
                OrAll::This(ToolScope { projects: None, folders: None, harnesses: NonEmpty::new(vec![h.harness.clone()]), models: None })
            }
        };
        let proposal = propose::propose(
            cx,
            Proposed {
                kind: Line::new("instructions").unwrap(),
                summary: Words::new("Update instructions"),
                why: None,
                preview: self.text.as_ref().map(|t| Words::new(t.as_str())),
                target: Some(Words::new("instructions.md")),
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
        Ok(deckhand_protocol::command::library::InstructionReply {
            path: "/w/instructions.md".parse().unwrap(),
            bytes: 0.into(),
            hash: None,
            mode: None,
            change: None,
            proposal: Some(proposal),
            backup: None,
        }
        .into())
    }
    fn run(self, cx: &mut Cx<'_>) -> Outcome<deckhand_protocol::command::library::InstructionReply> {
        cx.model[MockLib].ran_hash.insert((), self.hash);
        let current = cx.model[MockLib].instructions.get(&()).map_or("", String::as_str);
        let actual_hash = crate::ledger::image::hash(current.as_bytes());
        // Guards stale overwrites strictly from `self.hash` (if `self.hash` were dropped, this would overwrite!).
        if let Some(expected) = self.hash
            && expected != actual_hash
        {
            return Err(Refusal::new(ErrorCode::Stale, "Instructions changed since this proposal was made."));
        }
        if let Some(text) = &self.text {
            cx.model[MockLib].instructions.insert((), text.as_str().to_string());
        }
        Ok(deckhand_protocol::command::library::InstructionReply {
            path: "/w/instructions.md".parse().unwrap(),
            bytes: 0.into(),
            hash: self.hash,
            mode: self.mode,
            change: None,
            proposal: None,
            backup: None,
        }
        .into())
    }
}

static CAST: Cast = Cast { is_on, says, at_the_end: check_all, ..cast!(Policy, Ledger, MockLib) };

struct Bench {
    desk: Desk,
    user: Someone,
    agent: Someone,
}
impl Bench {
    fn new() -> Self {
        let mut desk = Desk::of(setup(), &CAST);
        let user = desk.window();
        let agent = Self::agent_in(&mut desk, 1, Some(1));
        Self { desk, user, agent }
    }
    fn agent_in(desk: &mut Desk, n: u64, session: Option<u64>) -> Someone {
        let token = Token { caller: Caller::Agent { agent: AgentId::here(n), role: AgentRole::TabAgent }, gets: Gets::Nothing, tab: None, session: session.map(SessionId::here), good: always() };
        desk.does(|cx| {
            is_on(cx, AgentId::here(n), ProjectId::here(n), Level::Balanced, vec![PolicyChange::Act(PolicyAct { role: AgentRole::TabAgent, act: Act::WriteSkill, decision: Decision::Ask })])
        });
        desk.program(token)
    }
    fn ask_user<C: CommandArgs + Into<Command>>(&mut self, cmd: C) -> Result<C::Reply, ErrorCode> {
        self.desk.asks(&mut self.user, cmd);
        rests(&mut self.desk);
        answered(&mut self.desk, &mut self.user).expect("answered").map(|r| r.read::<C>().unwrap())
    }
    fn propose_skill(&mut self, cmd: SkillWrite) -> Result<ProposalId, ErrorCode> {
        self.desk.asks(&mut self.agent, cmd);
        rests(&mut self.desk);
        let reply = answered(&mut self.desk, &mut self.agent).expect("answered")?.read::<SkillWrite>().unwrap();
        Ok(reply.proposal.expect("must have proposed"))
    }
    fn list_proposals(&mut self) -> Vec<deckhand_protocol::command::library::ProposalRow> {
        self.ask_user(ProposalList { limit: None }).unwrap().proposals
    }
    fn restarts(&mut self, how: Ends) {
        self.desk.restart(how);
        rests(&mut self.desk);
        is_well(&self.desk);
        self.user = self.desk.window();
        self.agent = self.desk.program(for_agent(1));
    }
}

fn write_cmd(name: &str, body: &str) -> SkillWrite {
    SkillWrite {
        skill: name.parse().unwrap(),
        op: SkillOp::Update,
        description: None,
        body: Some(Text::new(body).unwrap()),
        version: Positive::new(1),
        hash: None,
        scope: Some(OrAll::ALL),
        locked: None,
        evidence: None,
        why: None,
    }
}

fn scope_projects(ids: &[u64]) -> OrAll<ToolScope> {
    OrAll::This(ToolScope { projects: NonEmpty::new(ids.iter().copied().map(ProjectId::here).collect()), folders: None, harnesses: None, models: None })
}

// ---- Prove first (b): kill after every leaving step during approval

#[test]
fn approval_is_card_or_change_across_every_kill_point() {
    // 1. Exhaustive kill sweep via `World::lives`: kills the core after EVERY leaving act/commit,
    // including RIGHT BETWEEN `change::is_over` and `Approving::go_on` inside the same turn!
    // Moving card removal out of `change::is_over` / `change::chooses` into a parent continuation FAILS this sweep.
    for how in [Ends::Killed, Ends::PowerCut] {
        for is_choice in [false, true] {
            let mut saw_card = false;
            let mut saw_change = false;
            for after in 0.. {
                let mut b = Bench::new();
                let prop = if is_choice {
                    b.propose_skill(write_cmd("tidy", "choose")).unwrap()
                } else {
                    puts(&b.desk, "/w/tidy", "old");
                    puts(&b.desk, "/w/tidy.b", "old");
                    let mut cmd = write_cmd("tidy", "old>new");
                    cmd.description = Some(Line::new("two files").unwrap());
                    b.propose_skill(cmd).unwrap()
                };
                b.desk.there.0.borrow_mut().lives = Some(after);
                b.desk.asks(&mut b.user, ProposalApprove { proposal: prop.clone(), scope: None });
                rests(&mut b.desk);
                let is_dead = b.desk.there.0.borrow().is_dead;
                b.restarts(how);
                is_at_rest(&b.desk);

                let has_card = ledger(&b.desk).proposals.get(&prop).is_some();
                let done_changes: Vec<_> = changes(&b.desk).into_iter().filter(|(_, r)| r.kind == LedgerKind::Skill).collect();
                let has_change = !done_changes.is_empty();
                // Invariant: card OR change, never both, never neither!
                assert_ne!(has_card, has_change, "{how:?} is_choice={is_choice} lives={after}: card={has_card} change={has_change}");
                if has_card {
                    saw_card = true;
                    if !is_choice {
                        assert_eq!((text(&b.desk, "/w/tidy"), text(&b.desk, "/w/tidy.b")), ("old".into(), "old".into()), "unfinished change rolled back");
                    }
                } else {
                    saw_change = true;
                    if !is_choice {
                        assert_eq!((text(&b.desk, "/w/tidy"), text(&b.desk, "/w/tidy.b")), ("new".into(), "new".into()));
                    }
                    let (cid, row) = &done_changes[0];
                    assert_eq!(row.by, Some(Caller::UserHere {}));
                    assert_eq!(proposed_by(b.desk.model(), *cid).unwrap().caller, Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent });
                }
                if !is_dead {
                    assert!(after > 0, "must have crossed at least one leaving commit");
                    break;
                }
            }
            assert!(saw_card && saw_change, "{how:?} is_choice={is_choice}: must observe both pre-commit (card) and post-commit (change) outcomes");
        }
    }

    // 2. Commit-by-commit store snapshot check: NO intermediate commit snapshot during file OR choice approval
    // may ever contain both the `Done` change row and the waiting proposal card (nor neither).
    for is_choice in [false, true] {
        let mut b = Bench::new();
        let prop = if is_choice {
            b.propose_skill(write_cmd("tidy", "choose")).unwrap()
        } else {
            puts(&b.desk, "/w/tidy", "old");
            puts(&b.desk, "/w/tidy.b", "old");
            let mut cmd = write_cmd("tidy", "old>new");
            cmd.description = Some(Line::new("two files").unwrap());
            b.propose_skill(cmd).unwrap()
        };
        b.desk.there.0.borrow_mut().snapshots = Some(vec![]);
        let reply = b.ask_user(ProposalApprove { proposal: prop.clone(), scope: None }).unwrap();
        let cid = reply.change.expect("change id");
        let snapshots = b.desk.there.0.borrow_mut().snapshots.take().unwrap();
        assert!(!snapshots.is_empty(), "must have recorded commits");
        let prop_key = ("proposals".into(), serde_json::to_string(&prop).unwrap());
        let change_key = ("changes".into(), serde_json::to_string(&cid).unwrap());
        for (idx, snap) in snapshots.iter().enumerate() {
            let has_card = snap.contains_key(&prop_key);
            let change_is_done = snap.get(&change_key).is_some_and(|json| json.contains(r#""stands":"done""#));
            assert!(!(has_card && change_is_done), "is_choice={is_choice} snapshot {idx}: both card and Done change committed separately!");
            if !has_card {
                assert!(change_is_done, "is_choice={is_choice} snapshot {idx}: card removed before change was Done!");
            }
        }
    }
}

// ---- Prove first (c): exact bytes or refused with conflict

#[test]
fn what_was_proposed_is_done_to_the_byte_or_refused_with_conflict() {
    // 1. Handler whose ONLY staleness guard is the command's pinned `hash` (`LibraryInstructionsSet`):
    // dropping `command.hash` during staging/storage/replay would silently overwrite edited content and FAIL this test!
    {
        let mut b = Bench::new();
        b.desk.does(|cx| _ = cx.model[MockLib].instructions.insert((), "v1".into()));
        let expected_hash = crate::ledger::image::hash(b"v1");
        let inst_cmd = LibraryInstructionsSet {
            harness: deckhand_protocol::command::library::InstructionTarget::Everyone(deckhand_protocol::command::library::ForEveryHarness {}),
            text: Some(Text::new("v2").unwrap()),
            mode: None,
            hash: Some(expected_hash),
        };
        b.desk.asks(&mut b.agent, inst_cmd);
        let inst_prop = answered(&mut b.desk, &mut b.agent).unwrap().unwrap().read::<LibraryInstructionsSet>().unwrap().proposal.unwrap();

        // Someone edits instructions before approval: approval MUST check the pinned hash from the command and refuse with Stale.
        b.desk.does(|cx| _ = cx.model[MockLib].instructions.insert((), "v1-edited-by-user".into()));
        let err = b.ask_user(ProposalApprove { proposal: inst_prop.clone(), scope: None }).unwrap_err();
        assert_eq!(err, ErrorCode::Stale, "pinned hash in stored command must catch concurrent edit");
        assert_eq!(b.desk.model()[MockLib].instructions.get(&()).map(String::as_str), Some("v1-edited-by-user"), "edited content untouched");
        let listed = b.list_proposals();
        assert_eq!(listed.len(), 1);
        assert!(listed[0].conflict.is_some(), "card must record conflict");

        // Once content matches the pinned hash again, approval writes the exact proposed bytes and clears the card.
        b.desk.does(|cx| _ = cx.model[MockLib].instructions.insert((), "v1".into()));
        b.ask_user(ProposalApprove { proposal: inst_prop, scope: None }).unwrap();
        assert_eq!(b.desk.model()[MockLib].ran_hash.get(&()), Some(&Some(expected_hash)), "stored command hash must be preserved verbatim");
        assert_eq!(b.desk.model()[MockLib].instructions.get(&()).map(String::as_str), Some("v2"));
        assert!(b.list_proposals().is_empty());
    }

    // 2. File-backed `SkillWrite` with L1 exact-byte check + pinned hash preserved to `run`.
    let mut b = Bench::new();
    puts(&b.desk, "/w/tidy", "v1");
    let expected_hash = Image::of_new(&New::File(NewFile { text: b"v1".as_slice().into(), mode: 0o644 })).hash();
    let mut cmd = write_cmd("tidy", "v1>v2");
    cmd.hash = Some(expected_hash);
    let prop = b.propose_skill(cmd).unwrap();

    // Someone edits the file on disk before the user approves.
    puts(&b.desk, "/w/tidy", "v1-edited-by-user");
    let err = b.ask_user(ProposalApprove { proposal: prop.clone(), scope: None }).unwrap_err();
    assert_eq!(err, ErrorCode::Stale);
    assert_eq!(b.desk.model()[MockLib].ran_hash.get(&()), Some(&Some(expected_hash)), "SkillWrite must receive the pinned hash");
    assert_eq!(text(&b.desk, "/w/tidy"), "v1-edited-by-user", "file untouched on mismatch");
    // Card remains and records why in `conflict`.
    let listed = b.list_proposals();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].proposal, prop);
    assert!(listed[0].conflict.is_some(), "card must explain conflict");

    // Once disk matches what was proposed again, approval succeeds to the byte.
    puts(&b.desk, "/w/tidy", "v1");
    let ok = b.ask_user(ProposalApprove { proposal: prop.clone(), scope: None }).unwrap();
    assert!(ok.change.is_some());
    assert_eq!(text(&b.desk, "/w/tidy"), "v2");
    assert!(b.list_proposals().is_empty());

    // Unpinned and non-library commands are refused at `propose`.
    let unpinned_cases: Vec<Command> = vec![
        SkillWrite { skill: "a".parse().unwrap(), op: SkillOp::Unarchive, description: None, body: None, version: None, hash: None, scope: None, locked: None, evidence: None, why: None }.into(),
        SkillScope { skill: "a".parse().unwrap(), scope: Some(OrAll::ALL), atlas_may_change: None, version: None, hash: None }.into(),
        SkillTrust { which: OrAll::ALL, files: None }.into(),
        SkillAdopt { which: OrAll::ALL, scope: OrAll::ALL, digest: None, name: None, archive_source: None, links_too: None, except: None }.into(),
        SkillRemove { skill: "a".parse().unwrap(), native: None, version: None, links_too: None }.into(),
        SkillPurge { skill: "a".parse().unwrap(), version: None }.into(),
        AgentProfileSet { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), text: None, fields: None, reset: None, hash: None }.into(),
        AgentProfileRemove { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), hash: None }.into(),
        AgentProfileArchive { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), archived: true, hash: None }.into(),
        AgentProfileAdopt { which: OrAll::ALL, scope: ProfileScope::Everywhere(ProfileEverywhere {}), role: None, archive_source: None, digest: None }.into(),
        LibraryInstructionsSet {
            harness: deckhand_protocol::command::library::InstructionTarget::Everyone(deckhand_protocol::command::library::ForEveryHarness {}),
            text: None,
            mode: None,
            hash: None,
        }
        .into(),
        LibraryInstructionsAdopt {
            source: FileArg::new("/w/a.md").unwrap(),
            harness: deckhand_protocol::command::library::InstructionTarget::Everyone(deckhand_protocol::command::library::ForEveryHarness {}),
            mode: None,
            archive_source: None,
            digest: None,
            links_too: None,
        }
        .into(),
    ];
    b.desk.does(|cx| {
        for cmd in &unpinned_cases {
            let err = propose::propose(
                cx,
                Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new("unpinned"),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.clone(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            )
            .unwrap_err();
            assert_eq!(err.code(), ErrorCode::BadArguments, "unpinned must be refused: {:?}", cmd.name());
        }
        // Non-library & skill.verify refused with WrongKind.
        for bad in [probe::a_script("set a 1"), SkillVerify { skill: "a".parse().unwrap(), project: None, run: None, checks: None }.into()] {
            let err = propose::propose(
                cx,
                Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new("bad"),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: bad.clone(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            )
            .unwrap_err();
            assert_eq!(err.code(), ErrorCode::WrongKind, "non-proposing must be refused: {:?}", bad.name());
        }
    });

    // Every CommandName with `proposes(name)` is explicitly classified as either pinnable (accepted by `review`)
    // or unpinnable-without-digest (`AgentProfileClone`, `AgentProfilePurge`, which carry no source/target hash).
    let digest = Sha256([7; 32]);
    let pinned_samples: Vec<Command> = vec![
        write_cmd("s", "a>b").into(),
        SkillScope { skill: "s".parse().unwrap(), scope: Some(OrAll::ALL), atlas_may_change: None, version: Positive::new(1), hash: None }.into(),
        SkillTrust { which: OrAll::This(OneSkill { skill: "s".parse().unwrap() }), files: Some(digest) }.into(),
        SkillAdopt { which: OrAll::ALL, scope: OrAll::ALL, digest: Some(digest), name: None, archive_source: None, links_too: None, except: Some(vec!["a".parse().unwrap(), "b".parse().unwrap()]) }
            .into(),
        SkillGraduate { skill: "s".parse().unwrap(), version: Positive::new(1), hash: None, pinned: None, why: None }.into(),
        SkillRemove { skill: "s".parse().unwrap(), native: None, version: Positive::new(1), links_too: None }.into(),
        SkillPurge { skill: "s".parse().unwrap(), version: Positive::new(1) }.into(),
        AgentProfileSet { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), text: None, fields: None, reset: None, hash: Some(digest) }.into(),
        AgentProfileCreate {
            role: Line::new("r").unwrap(),
            scope: ProfileScope::Everywhere(ProfileEverywhere {}),
            template: None,
            fields: Some(ProfileFields { harnesses: Some(OrAll::This(TheseHarnesses { harnesses: NonEmpty::new(vec!["pi".parse().unwrap()]).unwrap() })), ..Default::default() }),
            body: None,
        }
        .into(),
        AgentProfileRemove { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), hash: Some(digest) }.into(),
        AgentProfileArchive { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), archived: true, hash: Some(digest) }.into(),
        LibraryInstructionsSet {
            harness: deckhand_protocol::command::library::InstructionTarget::Everyone(deckhand_protocol::command::library::ForEveryHarness {}),
            text: None,
            mode: None,
            hash: Some(digest),
        }
        .into(),
        LibraryInstructionsAdopt {
            source: FileArg::new("/w/a.md").unwrap(),
            harness: deckhand_protocol::command::library::InstructionTarget::Everyone(deckhand_protocol::command::library::ForEveryHarness {}),
            mode: None,
            archive_source: None,
            digest: Some(digest),
            links_too: None,
        }
        .into(),
        LibraryToolActivate {
            choices: NonEmpty::new(vec![PlacedChoice { tool: Line::new("t").unwrap(), set: deckhand_protocol::command::library::Inherited::On, place: ToolPlace::Default(Yes) }]).unwrap(),
        }
        .into(),
        LibraryPromptCreate { harness: "pi".parse().unwrap(), name: Line::new("p").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), from: None }.into(),
        LibraryTemplateSave { name: Line::new("t").unwrap(), harness: "pi".parse().unwrap(), template: None, model: None, choices: None, created_from: None }.into(),
        LibraryTemplateUnlink { place: TemplatePlace::Chats(Yes) }.into(),
        LibraryAdoptionRestore { backup: "adopt_1".parse().unwrap(), remove_copy: None, overwrite: None }.into(),
        LibraryAdoptionPurge { backup: "adopt_1".parse().unwrap() }.into(),
        AgentProfileAdopt {
            which: OrAll::This(FromSource { source: FileArg::new("/w/a.md").unwrap() }),
            scope: ProfileScope::Everywhere(ProfileEverywhere {}),
            role: None,
            archive_source: None,
            digest: Some(digest),
        }
        .into(),
    ];
    let unpinnable_samples: Vec<Command> = vec![
        AgentProfileClone {
            from: Line::new("a").unwrap(),
            from_scope: ProfileScope::Everywhere(ProfileEverywhere {}),
            role: Line::new("b").unwrap(),
            scope: ProfileScope::Everywhere(ProfileEverywhere {}),
        }
        .into(),
        AgentProfilePurge { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}) }.into(),
    ];
    let mut covered: BTreeSet<CommandName> = pinned_samples
        .iter()
        .map(|cmd| {
            assert!(review(cmd).is_ok(), "pinned sample rejected by review: {:?}", cmd.name());
            cmd.name()
        })
        .collect();
    for cmd in &unpinnable_samples {
        assert!(review(cmd).is_err(), "unpinnable command without digest must be rejected by review: {:?}", cmd.name());
        assert!(covered.insert(cmd.name()), "duplicate classification: {:?}", cmd.name());
    }
    let expected: BTreeSet<CommandName> = CommandName::ALL.iter().copied().filter(|name| crate::ledger::propose::library_proposes(*name)).collect();
    assert_eq!(covered, expected, "every proposing command must be classified by review");
}

// ---- scope replacement, user warning, busy, dual attribution, news

#[test]
fn approval_replaces_scope_warns_user_keeps_busy_and_emits_news() {
    let mut b = Bench::new();
    puts(&b.desk, "/w/tidy", "old");
    let mut cmd = write_cmd("tidy", "old>new");
    cmd.description = Some(Line::new("warn").unwrap());
    let prop = b.propose_skill(cmd).unwrap();

    // Browser and agent cannot approve or dismiss (UserOnly), though browser can list.
    let mut browser = b.desk.browser();
    b.desk.asks(&mut browser, ProposalList { limit: None });
    let br_list = answered(&mut b.desk, &mut browser).unwrap().unwrap().read::<ProposalList>().unwrap();
    assert_eq!(br_list.proposals.len(), 1);
    b.desk.asks(&mut browser, ProposalApprove { proposal: prop.clone(), scope: None });
    assert_eq!(answered(&mut b.desk, &mut browser), Some(Err(ErrorCode::UserOnly)));
    b.desk.asks(&mut browser, ProposalDismiss { proposal: prop.clone(), remember: None, reason: None });
    assert_eq!(answered(&mut b.desk, &mut browser), Some(Err(ErrorCode::UserOnly)));
    b.desk.asks(&mut b.agent, ProposalApprove { proposal: prop.clone(), scope: None });
    assert_eq!(answered(&mut b.desk, &mut b.agent), Some(Err(ErrorCode::UserOnly)));

    // Remote project id in scope override is refused (engine rejects mixed machines before running).
    let remote = OrAll::This(ToolScope { projects: NonEmpty::new(vec!["prj_1@0707070707070707".parse().unwrap()]), folders: None, harnesses: None, models: None });
    assert_eq!(b.ask_user(ProposalApprove { proposal: prop.clone(), scope: Some(remote) }).unwrap_err(), ErrorCode::MixedMachines);

    // Approve with replaced scope [prj_2, prj_1] -> triggers warning question.
    b.desk.asks(&mut b.user, ProposalApprove { proposal: prop.clone(), scope: Some(scope_projects(&[2, 1])) });
    let (ask, words, token) = b.desk.question(&mut b.user).expect("user must be warned on approval");
    assert!(words.contains("Local edits to tidy"), "{words}");

    // While waiting on warning: second approve and dismiss are both Busy!
    b.desk.asks(&mut b.user, ProposalApprove { proposal: prop.clone(), scope: None });
    assert_eq!(answered(&mut b.desk, &mut b.user), Some(Err(ErrorCode::Busy)));
    b.desk.asks(&mut b.user, ProposalDismiss { proposal: prop.clone(), remember: None, reason: None });
    assert_eq!(answered(&mut b.desk, &mut b.user), Some(Err(ErrorCode::Busy)));

    // User says No to warning -> Declined, card stays, no conflict recorded.
    b.desk.asks(&mut b.user, ConfirmCancel { ask });
    rests(&mut b.desk);
    let mut got = vec![];
    while let Some(ans) = answered(&mut b.desk, &mut b.user) {
        got.push(ans);
    }
    assert!(got.contains(&Err(ErrorCode::Declined)), "{got:?}");
    let listed = b.list_proposals();
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].conflict, None, "user declining warning is not a conflict");

    // Approve again with replaced scope -> accept warning -> busy during worker -> completes!
    b.desk.asks(&mut b.user, ProposalApprove { proposal: prop.clone(), scope: Some(scope_projects(&[2, 1])) });
    let (ask2, _, token2) = b.desk.question(&mut b.user).expect("warned again");
    b.desk.asks(&mut b.user, ConfirmAccept { ask: ask2, token: token2 });
    let _ = answered(&mut b.desk, &mut b.user); // ConfirmAccept Done
    assert!(b.desk.is_at_work("Prepare"));
    // Concurrent approve & dismiss while worker is running -> Busy!
    b.desk.asks(&mut b.user, ProposalApprove { proposal: prop.clone(), scope: None });
    assert_eq!(answered(&mut b.desk, &mut b.user), Some(Err(ErrorCode::Busy)));
    b.desk.asks(&mut b.user, ProposalDismiss { proposal: prop.clone(), remember: Some(true), reason: None });
    assert_eq!(answered(&mut b.desk, &mut b.user), Some(Err(ErrorCode::Busy)));

    rests(&mut b.desk);
    let reply: ProposalReply = answered(&mut b.desk, &mut b.user).expect("approve reply").unwrap().read::<ProposalApprove>().unwrap();
    let cid = reply.change.expect("change id");
    assert!(b.list_proposals().is_empty());
    assert_eq!(text(&b.desk, "/w/tidy"), "new");
    // Verify scope was ACTUALLY replaced and canonicalized!
    let ran_scope = b.desk.model()[MockLib].ran_scope.get(&()).unwrap().as_str();
    assert_eq!(ran_scope, r#"{"projects":["prj_1","prj_2"]}"#);
    // Dual attribution on row and LedgerList.
    let lr = row(&mut b.desk, &mut b.user, cid);
    assert_eq!(lr.by, Some(Caller::UserHere {}));
    assert!(lr.summary.as_ref().unwrap().as_str().contains("(proposed by agt_1)"), "{:?}", lr.summary);
    // News::Decided emitted.
    let news: Vec<_> = b.desk.model()[MockLib].decided.iter().map(|(_, s)| s.clone()).collect();
    assert!(news.iter().any(|s| s.starts_with(&format!("approved:{prop}:skill.write:"))), "{news:?}");

    // Scope override on a command without ToolScope (LibraryInstructionsSet) is refused.
    let inst_cmd = LibraryInstructionsSet {
        harness: deckhand_protocol::command::library::InstructionTarget::Everyone(deckhand_protocol::command::library::ForEveryHarness {}),
        text: Some(Text::new("be nice").unwrap()),
        mode: None,
        hash: Some(crate::ledger::image::hash(b"")),
    };
    b.desk.asks(&mut b.agent, inst_cmd);
    let inst_prop = answered(&mut b.desk, &mut b.agent).unwrap().unwrap().read::<LibraryInstructionsSet>().unwrap().proposal.unwrap();
    assert_eq!(b.ask_user(ProposalApprove { proposal: inst_prop.clone(), scope: Some(scope_projects(&[1])) }).unwrap_err(), ErrorCode::BadArguments);
    // Approving without scope succeeds (even though MockLib::LibraryInstructionsSet writes no ledger row, Approving::go_on cleans the card!).
    let ok = b.ask_user(ProposalApprove { proposal: inst_prop.clone(), scope: None }).unwrap();
    assert_eq!(ok.change, None);
    assert!(b.list_proposals().is_empty());
    let _ = token;
}

// ---- dismiss, remember, rejection enforcement & restore

#[test]
fn dismiss_with_remember_blocks_reproposal_until_restored() {
    let mut b = Bench::new();
    let prop1 = b.propose_skill(write_cmd("tidy", "->a")).unwrap();

    // Dismiss WITHOUT remember: re-proposing succeeds.
    let rep1 = b.ask_user(ProposalDismiss { proposal: prop1.clone(), remember: Some(false), reason: Some(Line::new("not now").unwrap()) }).unwrap();
    assert_eq!(rep1.rejection, None);
    assert!(b.list_proposals().is_empty());
    let news: Vec<_> = b.desk.model()[MockLib].decided.iter().map(|(_, s)| s.clone()).collect();
    assert!(news.iter().any(|s| s.starts_with(&format!("dismissed:{prop1}:skill.write:"))), "{news:?}");

    // Re-propose and dismiss WITH remember -> single atomic commit (survives power cut).
    let prop2 = b.propose_skill(write_cmd("tidy", "->a")).unwrap();
    let rep2 = b.ask_user(ProposalDismiss { proposal: prop2.clone(), remember: Some(true), reason: Some(Line::new("too broad").unwrap()) }).unwrap();
    let rej_id = rep2.rejection.expect("rejection id");
    b.restarts(Ends::PowerCut);
    assert!(b.list_proposals().is_empty());

    // Re-proposing exact same (All) -> Declined ("The user turned this down.")!
    assert_eq!(b.propose_skill(write_cmd("tidy", "->a")), Err(ErrorCode::Declined));
    // Re-proposing same change with narrower scope -> ALSO Declined because "all" rejection covers narrower scopes!
    let mut narrow = write_cmd("tidy", "->a");
    narrow.scope = Some(scope_projects(&[1]));
    assert_eq!(b.propose_skill(narrow.clone()), Err(ErrorCode::Declined));

    // ProposalRejected lists it.
    let rejected = b.ask_user(ProposalRejected {}).unwrap().rejected;
    assert_eq!(rejected.len(), 1);
    assert_eq!(rejected[0].rejection, rej_id);
    assert_eq!(rejected[0].reason.as_ref().unwrap().as_str(), "too broad");

    // Restore lifts the block and does nothing else (no file created, no ledger change).
    b.ask_user(ProposalRestore { rejection: rej_id.clone() }).unwrap();
    assert!(b.ask_user(ProposalRejected {}).unwrap().rejected.is_empty());
    assert_eq!(text(&b.desk, "/w/tidy"), "-");
    assert!(changes(&b.desk).is_empty());
    // Restoring again -> NotFound.
    assert_eq!(b.ask_user(ProposalRestore { rejection: rej_id }).unwrap_err(), ErrorCode::NotFound);

    // Now narrow proposal succeeds; dismissing narrow with remember only blocks that narrow scope, not prj_2!
    let p_narrow = b.propose_skill(narrow.clone()).unwrap();
    b.ask_user(ProposalDismiss { proposal: p_narrow, remember: Some(true), reason: None }).unwrap();
    assert_eq!(b.propose_skill(narrow), Err(ErrorCode::Declined));
    let mut other_scope = write_cmd("tidy", "->a");
    other_scope.scope = Some(scope_projects(&[2]));
    assert!(b.propose_skill(other_scope).is_ok());
}

// ---- deduplication & canonical scope

#[test]
fn same_proposal_deduplicates_across_sessions_and_scope_order() {
    let mut b = Bench::new();
    let mut cmd1 = write_cmd("tidy", "->a");
    cmd1.scope = Some(scope_projects(&[2, 1]));
    let p1 = b.propose_skill(cmd1).unwrap();

    // Same projects in different order, same session -> same id, sessions stays 1.
    let mut cmd2 = write_cmd("tidy", "->a");
    cmd2.scope = Some(scope_projects(&[1, 2]));
    let p2 = b.propose_skill(cmd2.clone()).unwrap();
    assert_eq!(p1, p2);
    assert_eq!(b.list_proposals()[0].sessions, Some(1));

    // Different session -> same id, sessions increments to 2.
    let mut agent_s2 = Bench::agent_in(&mut b.desk, 2, Some(2));
    b.desk.asks(&mut agent_s2, cmd2);
    let p3 = answered(&mut b.desk, &mut agent_s2).unwrap().unwrap().read::<SkillWrite>().unwrap().proposal.unwrap();
    assert_eq!(p1, p3);
    assert_eq!(b.list_proposals().len(), 1);
    assert_eq!(b.list_proposals()[0].sessions, Some(2));

    // Different scope -> distinct card.
    let mut cmd3 = write_cmd("tidy", "->a");
    cmd3.scope = Some(scope_projects(&[3]));
    let p4 = b.propose_skill(cmd3).unwrap();
    assert_ne!(p1, p4);
    assert_eq!(b.list_proposals().len(), 2);
}

// ---- all five limits

#[test]
pub(super) fn proposal_and_rejection_limits_are_enforced() {
    // 1. PROPOSAL_COMMAND_BYTES_MAX (64 KiB)
    {
        let mut b = Bench::new();
        let big_body = format!("->{}", "x".repeat(PROPOSAL_COMMAND_BYTES_MAX + 64));
        assert_eq!(b.propose_skill(write_cmd("big", &big_body)), Err(ErrorCode::TooLarge));
        assert!(b.list_proposals().is_empty());
    }

    // 2. PROPOSALS_MAX (200) — full Inbox refuses (no silent eviction), dedup still works.
    {
        let mut b = Bench::new();
        let mut first_id = None;
        b.desk.does(|cx| {
            for i in 0..PROPOSALS_MAX {
                let cmd = write_cmd(&format!("s{i}"), "->a");
                let id = propose::propose(
                    cx,
                    Proposed {
                        kind: Line::new("skill").unwrap(),
                        summary: Words::new(&format!("s{i}")),
                        why: None,
                        preview: None,
                        target: None,
                        scope: OrAll::ALL,
                        command: cmd.into(),
                        signature: None,
                        similar_to: None,
                        room: None,
                        locked: false,
                        conversation: None,
                        plugin: None,
                    },
                )
                .unwrap();
                if i == 0 {
                    first_id = Some(id);
                }
            }
        });
        assert_eq!(ledger(&b.desk).proposals.len(), PROPOSALS_MAX);
        // 201st distinct proposal refused with NoRoom.
        assert_eq!(b.propose_skill(write_cmd("overflow", "->a")), Err(ErrorCode::NoRoom));
        assert_eq!(ledger(&b.desk).proposals.len(), PROPOSALS_MAX);
        assert!(ledger(&b.desk).proposals.get(first_id.as_ref().unwrap()).is_some(), "no silent eviction");
        // Deduplicating onto an existing card still returns its id.
        assert_eq!(b.propose_skill(write_cmd("s0", "->a")).unwrap(), first_id.unwrap());
    }

    // 3. PROPOSALS_BYTES_MAX (2 MiB) — refused before exceeding total bytes.
    {
        let mut b = Bench::new();
        let chunk = format!("->{}", "y".repeat(48 << 10));
        let mut added = 0;
        b.desk.does(|cx| {
            for i in 0..PROPOSALS_MAX {
                let cmd = write_cmd(&format!("big{i}"), &chunk);
                match propose::propose(
                    cx,
                    Proposed {
                        kind: Line::new("skill").unwrap(),
                        summary: Words::new(&format!("big{i}")),
                        why: None,
                        preview: None,
                        target: None,
                        scope: OrAll::ALL,
                        command: cmd.into(),
                        signature: None,
                        similar_to: None,
                        room: None,
                        locked: false,
                        conversation: None,
                        plugin: None,
                    },
                ) {
                    Ok(_) => added += 1,
                    Err(err) if err.code() == ErrorCode::NoRoom => break,
                    Err(other) => panic!("expected NoRoom, got {other:?}"),
                }
            }
        });
        assert!(added > 10 && added < PROPOSALS_MAX, "byte cap should trigger before count cap: added={added}");
        assert_eq!(b.propose_skill(write_cmd("big_overflow", &chunk)), Err(ErrorCode::NoRoom));
        assert_eq!(ledger(&b.desk).proposals.len(), added);
    }

    // 4. REJECTIONS_MAX (500) — oldest evicted so user dismiss+remember never fails.
    {
        let mut b = Bench::new();
        let mut first_rej = None;
        b.desk.does(|cx| {
            let cmd = write_cmd("r0", "->a");
            let prop = propose::propose(
                cx,
                Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new("r0"),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.into(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            )
            .unwrap();
            let rep = ProposalDismiss { proposal: prop, remember: Some(true), reason: None }.run(cx).unwrap();
            let crate::engine::command::Answer::Now(rep) = rep else { panic!() };
            first_rej = rep.rejection;
        });
        b.desk.later(Duration::from_secs(1));
        let mut last_rej = None;
        b.desk.does(|cx| {
            for i in 1..=REJECTIONS_MAX {
                let cmd = write_cmd(&format!("r{i}"), "->a");
                let prop = propose::propose(
                    cx,
                    Proposed {
                        kind: Line::new("skill").unwrap(),
                        summary: Words::new(&format!("r{i}")),
                        why: None,
                        preview: None,
                        target: None,
                        scope: OrAll::ALL,
                        command: cmd.into(),
                        signature: None,
                        similar_to: None,
                        room: None,
                        locked: false,
                        conversation: None,
                        plugin: None,
                    },
                )
                .unwrap();
                let rep = ProposalDismiss { proposal: prop, remember: Some(true), reason: None }.run(cx).unwrap();
                let crate::engine::command::Answer::Now(rep) = rep else { panic!() };
                last_rej = rep.rejection;
            }
        });
        assert_eq!(ledger(&b.desk).rejections.len(), REJECTIONS_MAX);
        assert!(ledger(&b.desk).rejections.get(first_rej.as_ref().unwrap()).is_none(), "oldest evicted");
        assert!(ledger(&b.desk).rejections.get(last_rej.as_ref().unwrap()).is_some(), "newest kept");
    }

    // 5. REJECTIONS_BYTES_MAX (1 MiB) — byte cap evicts oldest rejections.
    {
        let mut b = Bench::new();
        let big_reason = Line::new("z".repeat(480)).unwrap();
        let big_summary = "s".repeat(480);
        // Make each rejection ~3 KiB using long target + summary + reason + scope_key so ~350 entries hit 1 MiB before 500!
        let mut folders = vec![];
        for j in 0..30 {
            folders.push(FileArg::new(format!("/w/folder_{j:02}_{}", "a".repeat(60))).unwrap());
        }
        let big_scope = OrAll::This(ToolScope { projects: None, folders: NonEmpty::new(folders), harnesses: None, models: None });
        let mut evicted_before_max = false;
        b.desk.does(|cx| {
            for i in 0..REJECTIONS_MAX {
                let mut cmd = write_cmd(&format!("rb{i}"), "->a");
                cmd.scope = Some(big_scope.clone());
                let prop = propose::propose(
                    cx,
                    Proposed {
                        kind: Line::new("skill").unwrap(),
                        summary: Words::new(&big_summary),
                        why: None,
                        preview: None,
                        target: Some(Words::new(&big_summary)),
                        scope: big_scope.clone(),
                        command: cmd.into(),
                        signature: None,
                        similar_to: None,
                        room: None,
                        locked: false,
                        conversation: None,
                        plugin: None,
                    },
                )
                .unwrap();
                let _ = ProposalDismiss { proposal: prop, remember: Some(true), reason: Some(big_reason.clone()) }.run(cx).unwrap();
                if i > 10 && cx.model[Ledger].rejections.len() <= i {
                    evicted_before_max = true;
                    break;
                }
            }
        });
        assert!(evicted_before_max, "byte limit must evict oldest rejections before REJECTIONS_MAX");
    }
}

// ---- unread / tampered rows, attention count, AtlasView helper, secret & path redaction

#[test]
fn unread_rows_stay_inert_and_views_redact_secrets_and_paths() {
    let mut b = Bench::new();
    let fake_secret = concat!("sk-", "ant-", "api03-1234567890abcdef1234567890abcdef");
    let mut cmd = write_cmd("tidy", &format!("->body with {fake_secret}"));
    cmd.why = Some(Line::new(format!("uses {fake_secret} in /home/ada/secret/file.md")).unwrap());
    cmd.scope = Some(OrAll::This(ToolScope { projects: None, folders: NonEmpty::new(vec![FileArg::new("/home/ada/secret").unwrap()]), harnesses: None, models: None }));
    let prop = b.propose_skill(cmd).unwrap();

    // Check `in_attention` and `proposals(&see)` for both Window (here) and Browser (elsewhere).
    let mut attn = AttentionView { rows: vec![], proposals: 0, mail: 0 };
    let see_here = See { model: b.desk.model(), who: &Caller::UserHere {}, client: None };
    in_attention(&see_here, &mut attn);
    assert_eq!(attn.proposals, 1);

    let (rows_here, prob_here) = proposals(&see_here);
    assert_eq!((rows_here.len(), prob_here), (1, None));
    assert!(!rows_here[0].summary.as_str().contains(fake_secret), "secret scrubbed from summary");
    assert!(!rows_here[0].why.as_ref().unwrap().as_str().contains(fake_secret), "secret scrubbed from why");
    assert!(!rows_here[0].preview.as_ref().unwrap().as_str().contains(fake_secret), "secret scrubbed from preview");
    assert!(rows_here[0].why.as_ref().unwrap().as_str().contains("/home/ada/secret/file.md"), "local user sees path");

    let remote_caller = Caller::UserInBrowser { device: "dev_1".parse().unwrap() };
    let see_remote = See { model: b.desk.model(), who: &remote_caller, client: None };
    let (rows_remote, _) = proposals(&see_remote);
    assert!(!rows_remote[0].why.as_ref().unwrap().as_str().contains("/home/ada"), "remote reader never sees host path in why");
    assert!(!rows_remote[0].target.as_ref().unwrap().as_str().contains("/w/"), "remote reader never sees host path in target");
    let scope_json = serde_json::to_string(&rows_remote[0].scope).unwrap();
    assert!(!scope_json.contains("/home/ada"), "remote reader never sees host path in scope folders: {scope_json}");

    // Inject tampered / non-library / unpinned / future rows directly into the store and restart!
    let tampered = [
        (
            "prop_badcmd",
            r#"{"kind":"skill","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"bad","scope":{"all":true},"command":{"type":"terminal.send_text","tab":"tab_1","text":"echo hi"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#,
        ),
        (
            "prop_verify",
            r#"{"kind":"skill","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"verify","scope":{"all":true},"command":{"type":"skill.verify","skill":"tidy"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#,
        ),
        (
            "prop_unpin",
            r#"{"kind":"skill","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"unpinned","scope":{"all":true},"command":{"type":"skill.write","skill":"tidy","op":"unarchive"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#,
        ),
        (
            "prop_future",
            r#"{"kind":"future","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"future","scope":{"all":true},"command":{"type":"future.cmd"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#,
        ),
    ];
    for (key, row_json) in tampered {
        b.desk.there.0.borrow_mut().store.insert(("proposals".into(), serde_json::to_string(&key).unwrap()), row_json.into());
    }
    b.desk.there.0.borrow_mut().store.insert(("rejections".into(), serde_json::to_string(&"rej_future").unwrap()), r#"{"future":true}"#.into());
    b.restarts(Ends::Killed);

    // Tampered/future rows are invisible, `proposals_problem` is set, and approve/dismiss refuse with CoreOutdated without deleting them!
    let see_here = See { model: b.desk.model(), who: &Caller::UserHere {}, client: None };
    let (rows_after, problem) = proposals(&see_here);
    assert_eq!(rows_after.len(), 1, "only valid card visible");
    assert_eq!(rows_after[0].proposal, prop);
    assert!(problem.is_some(), "proposals_problem must warn about unread rows");
    let mut attn = AttentionView { rows: vec![], proposals: 0, mail: 0 };
    in_attention(&see_here, &mut attn);
    assert_eq!(attn.proposals, 1);

    for (key, _) in tampered {
        let id: ProposalId = key.parse().unwrap();
        assert_eq!(b.ask_user(ProposalApprove { proposal: id.clone(), scope: None }).unwrap_err(), ErrorCode::CoreOutdated);
        assert_eq!(b.ask_user(ProposalDismiss { proposal: id, remember: Some(true), reason: None }).unwrap_err(), ErrorCode::CoreOutdated);
    }
    assert_eq!(b.ask_user(ProposalRestore { rejection: "rej_future".parse().unwrap() }).unwrap_err(), ErrorCode::CoreOutdated);

    // After another restart, all unread rows are still preserved untouched on disk.
    b.restarts(Ends::Killed);
    for (key, _) in tampered {
        assert!(b.desk.there.0.borrow().store.contains_key(&("proposals".into(), serde_json::to_string(&key).unwrap())), "{key} must be preserved");
    }
    assert!(b.desk.there.0.borrow().store.contains_key(&("rejections".into(), serde_json::to_string(&"rej_future").unwrap())));
    let _ = Duration::ZERO;
    let _ = Wall::at(0);
    let _ = RejectionId::named("x");
    let _ = Heard::Done;
    let _ = (ForOneHarness { harness: "pi".parse().unwrap() },);
}

// ---- R1 review regression tests (Findings 1, 2, 3, 5, 6, 7, 8)

#[test]
fn unpinned_profile_adopt_clone_and_native_remove_are_refused() {
    let mut b = Bench::new();
    let cases: Vec<Command> = vec![
        AgentProfileAdopt {
            which: OrAll::This(FromSource { source: FileArg::new("/w/a.md").unwrap() }),
            scope: ProfileScope::Everywhere(ProfileEverywhere {}),
            role: None,
            archive_source: None,
            digest: None,
        }
        .into(),
        AgentProfileClone {
            from: Line::new("a").unwrap(),
            from_scope: ProfileScope::Everywhere(ProfileEverywhere {}),
            role: Line::new("b").unwrap(),
            scope: ProfileScope::Everywhere(ProfileEverywhere {}),
        }
        .into(),
        AgentProfilePurge { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}) }.into(),
        SkillRemove { skill: "s".parse().unwrap(), native: Some(FileArg::new("/w/native.md").unwrap()), version: None, links_too: None }.into(),
        SkillRemove { skill: "s".parse().unwrap(), native: Some(FileArg::new("/w/native.md").unwrap()), version: Positive::new(1), links_too: None }.into(),
        AgentProfileCreate {
            role: Line::new("r").unwrap(),
            scope: ProfileScope::Everywhere(ProfileEverywhere {}),
            template: Some(Line::new("reviewer").unwrap()),
            fields: Some(ProfileFields { harnesses: Some(OrAll::This(TheseHarnesses { harnesses: NonEmpty::new(vec!["pi".parse().unwrap()]).unwrap() })), ..Default::default() }),
            body: None,
        }
        .into(),
        LibraryPromptCreate { harness: "pi".parse().unwrap(), name: Line::new("p").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), from: Some(Line::new("other").unwrap()) }.into(),
        LibraryTemplateSave { name: Line::new("t").unwrap(), harness: "pi".parse().unwrap(), template: Some("tpl_1".parse().unwrap()), model: None, choices: None, created_from: None }.into(),
        LibraryAdoptionRestore { backup: "adopt_1".parse().unwrap(), remove_copy: None, overwrite: Some(true) }.into(),
        LibraryAdoptionRestore { backup: "adopt_1".parse().unwrap(), remove_copy: Some(true), overwrite: Some(false) }.into(),
        LibraryAdoptionRestore { backup: "adopt_1".parse().unwrap(), remove_copy: Some(true), overwrite: None }.into(),
        LibraryAdoptionRestore { backup: "adopt_1".parse().unwrap(), remove_copy: Some(true), overwrite: Some(true) }.into(),
    ];
    b.desk.does(|cx| {
        for cmd in &cases {
            assert!(review(cmd).is_err(), "unpinned command must not be accepted by review: {:?}", cmd.name());
            let err = propose::propose(
                cx,
                Proposed {
                    kind: Line::new("library").unwrap(),
                    summary: Words::new("unpinned"),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.clone(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            )
            .unwrap_err();
            assert_eq!(err.code(), ErrorCode::BadArguments, "unpinned must be refused at propose: {:?}", cmd.name());
        }
    });
}

#[test]
fn displayed_scope_is_bound_to_executable_command_at_stage_and_load() {
    let mut b = Bench::new();
    // 1. Staging a card displaying project 1 while its executable SkillWrite specifies `all` must be refused.
    b.desk.does(|cx| {
        let mut cmd = write_cmd("tidy", "->new");
        cmd.scope = Some(OrAll::ALL);
        let err = propose::propose(
            cx,
            Proposed {
                kind: Line::new("skill").unwrap(),
                summary: Words::new("scoped to project 1"),
                why: None,
                preview: None,
                target: None,
                scope: scope_projects(&[1]),
                command: cmd.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "mismatched displayed scope vs command scope must be refused");
    });

    // 2. Stored card displaying project 1 (with matching scope_key AND matching preview) while its valid SkillWrite command specifies `all`
    // must fail deserialization into `Kept::unread`, stay invisible, and refuse approval with CoreOutdated.
    let tampered_row = r#"{"kind":"skill","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"{\"projects\":[\"prj_1\"]}","summary":"only prj_1","preview":"->all","scope":{"projects":["prj_1"]},"command":{"type":"skill.write","skill":"tidy","op":"update","version":1,"scope":{"all":true},"body":"->all"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#;
    b.desk.there.0.borrow_mut().store.insert(("proposals".into(), serde_json::to_string(&"prop_mismatch").unwrap()), tampered_row.into());
    b.restarts(Ends::Killed);

    let see_here = See { model: b.desk.model(), who: &Caller::UserHere {}, client: None };
    let (rows, problem) = proposals(&see_here);
    assert!(rows.is_empty(), "mismatched stored card must be unreadable/invisible: {rows:?}");
    assert!(problem.is_some(), "proposals_problem must warn about unreadable mismatched card");
    let err = b.ask_user(ProposalApprove { proposal: "prop_mismatch".parse().unwrap(), scope: None }).unwrap_err();
    assert_eq!(err, ErrorCode::CoreOutdated, "approving mismatched stored card must never dispatch `all`");
    assert_eq!(text(&b.desk, "/w/tidy"), "-", "file must remain untouched");

    // 3. Supplied preview contradicting executable payload must be refused at staging.
    b.desk.does(|cx| {
        let mismatch_cases: Vec<(Command, OrAll<ToolScope>, &str)> = vec![
            (write_cmd("tidy", "->actual").into(), OrAll::ALL, "->claimed"),
            (
                LibraryInstructionsSet {
                    harness: deckhand_protocol::command::library::InstructionTarget::Everyone(deckhand_protocol::command::library::ForEveryHarness {}),
                    text: Some(Text::new("actual instructions").unwrap()),
                    mode: None,
                    hash: Some(Sha256([1; 32])),
                }
                .into(),
                OrAll::ALL,
                "claimed instructions",
            ),
            (
                AgentProfileSet {
                    role: Line::new("r").unwrap(),
                    scope: ProfileScope::Everywhere(ProfileEverywhere {}),
                    text: Some(Text::new("actual profile").unwrap()),
                    fields: None,
                    reset: None,
                    hash: Some(Sha256([2; 32])),
                }
                .into(),
                OrAll::ALL,
                "claimed profile",
            ),
            (
                AgentProfileCreate {
                    role: Line::new("r").unwrap(),
                    scope: ProfileScope::Everywhere(ProfileEverywhere {}),
                    template: None,
                    fields: Some(ProfileFields { harnesses: Some(OrAll::This(TheseHarnesses { harnesses: NonEmpty::new(vec!["pi".parse().unwrap()]).unwrap() })), ..Default::default() }),
                    body: Some(Text::new("actual body").unwrap()),
                }
                .into(),
                OrAll::ALL,
                "claimed body",
            ),
        ];
        for (cmd, scope, bad_preview) in mismatch_cases {
            let err = propose::propose(
                cx,
                Proposed {
                    kind: Line::new("library").unwrap(),
                    summary: Words::new("mismatch"),
                    why: None,
                    preview: Some(Words::new(bad_preview)),
                    target: None,
                    scope,
                    command: cmd.clone(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            )
            .unwrap_err();
            assert_eq!(err.code(), ErrorCode::BadArguments, "mismatched preview must be refused for {:?}", cmd.name());
        }
    });

    // 4. Stored row whose SkillWrite.body was tampered from `->reviewed` to `->different` while keeping `preview: "->reviewed"`
    // must fail deserialization into `Kept::unread`, stay invisible, and refuse approval with CoreOutdated.
    let tampered_body_row = r#"{"kind":"skill","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"Update tidy","preview":"->reviewed","scope":{"all":true},"command":{"type":"skill.write","skill":"tidy","op":"update","version":1,"scope":{"all":true},"body":"->different"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#;
    b.desk.there.0.borrow_mut().store.insert(("proposals".into(), serde_json::to_string(&"prop_tamper_body").unwrap()), tampered_body_row.into());
    b.restarts(Ends::Killed);

    let see_here = See { model: b.desk.model(), who: &Caller::UserHere {}, client: None };
    let (rows, problem) = proposals(&see_here);
    assert!(rows.is_empty(), "body-tampered stored card must be unreadable/invisible: {rows:?}");
    assert!(problem.is_some(), "proposals_problem must warn about unreadable body-tampered card");
    let err = b.ask_user(ProposalApprove { proposal: "prop_tamper_body".parse().unwrap(), scope: None }).unwrap_err();
    assert_eq!(err, ErrorCode::CoreOutdated, "approving body-tampered card must refuse with CoreOutdated");
    assert_eq!(text(&b.desk, "/w/tidy"), "-", "file must remain untouched");
}

#[test]
fn tool_activate_scope_and_preview_are_bound_to_all_choices() {
    use deckhand_protocol::command::library::Inherited;
    let mut b = Bench::new();
    let choice = |tool: &str, set: Inherited, place: ToolPlace| PlacedChoice { tool: Line::new(tool).unwrap(), set, place };
    let stage = |cx: &mut Cx<'_>, choices: Vec<PlacedChoice>, scope: OrAll<ToolScope>, preview: Option<&str>| {
        propose::propose(
            cx,
            Proposed {
                kind: Line::new("tools").unwrap(),
                summary: Words::new("Activate tools"),
                why: None,
                preview: preview.map(Words::new),
                target: None,
                scope,
                command: LibraryToolActivate { choices: NonEmpty::new(choices).unwrap() }.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )
    };

    b.desk.does(|cx| {
        // Project mismatch: choice targets prj_2 while card displays prj_1 -> refused.
        let err = stage(cx, vec![choice("bash", Inherited::On, ToolPlace::Project(ProjectId::here(2)))], scope_projects(&[1]), None).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "prj_2 choice must not stage under prj_1 scope");

        // Default target under project-only scope -> refused.
        let err = stage(cx, vec![choice("bash", Inherited::On, ToolPlace::Default(Yes))], scope_projects(&[1]), None).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "default choice must not stage under prj_1 scope");

        // Chats target under project-only scope -> refused.
        let err = stage(cx, vec![choice("bash", Inherited::Off, ToolPlace::Chats(Yes))], scope_projects(&[1]), None).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "chats choice must not stage under prj_1 scope");

        // Mixed [prj_1, default] under project-only scope -> refused.
        let err =
            stage(cx, vec![choice("bash", Inherited::On, ToolPlace::Project(ProjectId::here(1))), choice("search", Inherited::Off, ToolPlace::Default(Yes))], scope_projects(&[1]), None).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "mixed project+default choices must require broad scope");

        // Partial project set: choices target [prj_1, prj_2], card only displays [prj_1] -> refused.
        let err = stage(
            cx,
            vec![choice("bash", Inherited::On, ToolPlace::Project(ProjectId::here(1))), choice("search", Inherited::Off, ToolPlace::Project(ProjectId::here(2)))],
            scope_projects(&[1]),
            None,
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "partial project scope must be refused");

        // Complete project set [prj_2, prj_1] -> accepted and derives deterministic per-choice preview.
        let id_proj = stage(
            cx,
            vec![choice("bash", Inherited::On, ToolPlace::Project(ProjectId::here(1))), choice("search", Inherited::Off, ToolPlace::Project(ProjectId::here(2)))],
            scope_projects(&[2, 1]),
            None,
        )
        .unwrap();
        let card = cx.model[Ledger].proposals.get(&id_proj).unwrap();
        let preview = card.preview.as_ref().expect("derived preview").told();
        assert_eq!(preview, "prj_1: bash -> on\nprj_2: search -> off", "preview must preserve exact assignments");

        // Mixed [prj_1, default, chats] under broad OrAll::ALL -> accepted with explicit per-choice preview.
        let id_mixed = stage(
            cx,
            vec![
                choice("bash", Inherited::On, ToolPlace::Project(ProjectId::here(1))),
                choice("search", Inherited::Off, ToolPlace::Default(Yes)),
                choice("web", Inherited::Inherit, ToolPlace::Chats(Yes)),
            ],
            OrAll::ALL,
            None,
        )
        .unwrap();
        let mixed_preview = cx.model[Ledger].proposals.get(&id_mixed).unwrap().preview.as_ref().expect("derived preview").told().to_string();
        assert_eq!(mixed_preview, "prj_1: bash -> on\ndefault: search -> off\nchats: web -> inherit", "mixed preview must list every choice place and assignment explicitly");

        // Tool named "token" with `on` vs `off` must produce distinct previews (never redacted to the same string).
        let id_tok_on = stage(cx, vec![choice("token", Inherited::On, ToolPlace::Project(ProjectId::here(1)))], scope_projects(&[1]), None).unwrap();
        let id_tok_off = stage(cx, vec![choice("token", Inherited::Off, ToolPlace::Project(ProjectId::here(1)))], scope_projects(&[1]), None).unwrap();
        assert_eq!(cx.model[Ledger].proposals.get(&id_tok_on).unwrap().preview.as_ref().unwrap().told(), "prj_1: token -> on");
        assert_eq!(cx.model[Ledger].proposals.get(&id_tok_off).unwrap().preview.as_ref().unwrap().told(), "prj_1: token -> off");

        // LibraryTemplateUnlink targeting Chats must reject a narrow project-only card scope.
        let err = propose::propose(
            cx,
            Proposed {
                kind: Line::new("template").unwrap(),
                summary: Words::new("unlink chats template"),
                why: None,
                preview: None,
                target: None,
                scope: scope_projects(&[1]),
                command: LibraryTemplateUnlink { place: TemplatePlace::Chats(Yes) }.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "Chats template unlink must reject narrow project scope");

        // Wrong supplied preview for LibraryToolActivate -> refused.
        let err = stage(cx, vec![choice("bash", Inherited::On, ToolPlace::Default(Yes))], OrAll::ALL, Some("wrong preview")).unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "wrong supplied preview for tool activate must be refused");
    });

    // Stored tampered LibraryToolActivate displaying prj_1 while targeting default (with matching preview) must fail load into unread.
    let tampered_activate = r#"{"kind":"tools","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"{\"projects\":[\"prj_1\"]}","summary":"only prj_1","preview":"default: bash -> on","scope":{"projects":["prj_1"]},"command":{"type":"library.tool_activate","choices":[{"tool":"bash","set":"on","place":{"default":true}}]},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#;
    b.desk.there.0.borrow_mut().store.insert(("proposals".into(), serde_json::to_string(&"prop_bad_act").unwrap()), tampered_activate.into());
    b.restarts(Ends::Killed);
    assert_eq!(b.ask_user(ProposalApprove { proposal: "prop_bad_act".parse().unwrap(), scope: None }).unwrap_err(), ErrorCode::CoreOutdated);
}

#[test]
fn unreadable_remembered_dismissal_fails_closed_on_restage() {
    let mut b = Bench::new();
    let prop = b.propose_skill(write_cmd("tidy", "->a")).unwrap();
    let rep = b.ask_user(ProposalDismiss { proposal: prop, remember: Some(true), reason: None }).unwrap();
    let rej_id = rep.rejection.expect("rejection recorded");

    // Simulate downgrade: the rejection row written by a newer core cannot be deserialized by this core.
    b.desk.there.0.borrow_mut().store.insert(("rejections".into(), serde_json::to_string(&rej_id).unwrap()), r#"{"future_v2":true}"#.into());
    b.restarts(Ends::Killed);

    // Retrying the dismissed proposal must fail closed with CoreOutdated, never silently re-admit it.
    let err = b.propose_skill(write_cmd("tidy", "->a")).unwrap_err();
    assert_eq!(err, ErrorCode::CoreOutdated, "unreadable dismissal must fail closed on restage");
    assert!(b.list_proposals().is_empty(), "proposal must not be re-admitted");
    assert!(b.desk.there.0.borrow().store.contains_key(&("rejections".into(), serde_json::to_string(&rej_id).unwrap())), "unreadable rejection preserved");
}

#[test]
fn canonical_scope_normalizes_harness_aliases_models_and_folders() {
    let mut b = Bench::new();

    // 1. Harness alias: `agy` <-> `antigravity`
    let scope_h = |h: &str| OrAll::This(ToolScope { projects: None, folders: None, harnesses: NonEmpty::new(vec![h.parse().unwrap()]), models: None });
    let mut cmd_agy = write_cmd("hskill", "->a");
    cmd_agy.scope = Some(scope_h("agy"));
    let p_agy = b.propose_skill(cmd_agy.clone()).unwrap();
    let mut cmd_antigrav = write_cmd("hskill", "->a");
    cmd_antigrav.scope = Some(scope_h("antigravity"));
    assert_eq!(b.propose_skill(cmd_antigrav.clone()).unwrap(), p_agy, "agy and antigravity must deduplicate");
    b.ask_user(ProposalDismiss { proposal: p_agy, remember: Some(true), reason: None }).unwrap();
    assert_eq!(b.propose_skill(cmd_antigrav), Err(ErrorCode::Declined), "dismissal on agy must block antigravity");

    // 2. Model spellings: `openai/GPT-5.4:high` <-> `us.openai.gpt-5.4:low` <-> `gpt-5.4`
    let scope_m = |m: &str| OrAll::This(ToolScope { projects: None, folders: None, harnesses: None, models: NonEmpty::new(vec![Line::new(m).unwrap()]) });
    let mut cmd_m1 = write_cmd("mskill", "->a");
    cmd_m1.scope = Some(scope_m("openai/GPT-5.4:high"));
    let p_m1 = b.propose_skill(cmd_m1).unwrap();
    let mut cmd_m2 = write_cmd("mskill", "->a");
    cmd_m2.scope = Some(scope_m("us.openai.gpt-5.4:low"));
    assert_eq!(b.propose_skill(cmd_m2.clone()).unwrap(), p_m1, "equivalent model spellings must deduplicate");
    b.ask_user(ProposalDismiss { proposal: p_m1, remember: Some(true), reason: None }).unwrap();
    let mut cmd_m3 = write_cmd("mskill", "->a");
    cmd_m3.scope = Some(scope_m("gpt-5.4"));
    assert_eq!(b.propose_skill(cmd_m3), Err(ErrorCode::Declined), "dismissal on provider/model:effort must block plain model");

    // 3. Normalized folder paths: `/w/foo//bar/` <-> `/w/foo/./baz/../bar` and `~/foo//bar/` <-> `~/foo/./bar`
    let scope_f = |f: &str| OrAll::This(ToolScope { projects: None, folders: NonEmpty::new(vec![FileArg::new(f).unwrap()]), harnesses: None, models: None });
    let mut cmd_f1 = write_cmd("fskill", "->a");
    cmd_f1.scope = Some(scope_f("/w/foo//bar/"));
    let p_f1 = b.propose_skill(cmd_f1).unwrap();
    let mut cmd_f2 = write_cmd("fskill", "->a");
    cmd_f2.scope = Some(scope_f("/w/foo/./baz/../bar"));
    assert_eq!(b.propose_skill(cmd_f2.clone()).unwrap(), p_f1, "equivalent folder paths must deduplicate");
    b.ask_user(ProposalDismiss { proposal: p_f1, remember: Some(true), reason: None }).unwrap();
    assert_eq!(b.propose_skill(cmd_f2), Err(ErrorCode::Declined), "dismissal on unnormalized folder must block normalized path");

    let mut cmd_home1 = write_cmd("homeskill", "->a");
    cmd_home1.scope = Some(scope_f("~/foo//bar/"));
    let p_h1 = b.propose_skill(cmd_home1).unwrap();
    let mut cmd_home2 = write_cmd("homeskill", "->a");
    cmd_home2.scope = Some(scope_f("~/foo/./bar"));
    assert_eq!(b.propose_skill(cmd_home2).unwrap(), p_h1, "equivalent home folder paths must deduplicate");

    // 4. Home-relative `~/work` equals `<home>/work` (`/home/ada/work`) for deduplication and remembered dismissals.
    let mut cmd_tilde = write_cmd("homealias", "->a");
    cmd_tilde.scope = Some(scope_f("~/work"));
    let p_tilde = b.propose_skill(cmd_tilde).unwrap();
    let mut cmd_abs = write_cmd("homealias", "->a");
    cmd_abs.scope = Some(scope_f("/home/ada/work"));
    assert_eq!(b.propose_skill(cmd_abs.clone()).unwrap(), p_tilde, "~/work and /home/ada/work must deduplicate");
    b.ask_user(ProposalDismiss { proposal: p_tilde, remember: Some(true), reason: None }).unwrap();
    assert_eq!(b.propose_skill(cmd_abs), Err(ErrorCode::Declined), "dismissal on ~/work must block /home/ada/work");

    // 5. Legacy persisted dismissal with home-relative scope_key `{"folders":["~/legacy"]}` still blocks `/home/ada/legacy` and `~/legacy`.
    let legacy_cmd = {
        let mut c = write_cmd("legacyskill", "->a");
        c.scope = Some(scope_f("/home/ada/legacy"));
        c
    };
    let legacy_prop = b.propose_skill(legacy_cmd.clone()).unwrap();
    let legacy_rej = b.ask_user(ProposalDismiss { proposal: legacy_prop, remember: Some(true), reason: None }).unwrap().rejection.unwrap();
    // Overwrite stored rejection's scope_key with legacy `~/legacy` spelling and restart.
    let rej_key = ("rejections".into(), serde_json::to_string(&legacy_rej).unwrap());
    let old_json = b.desk.there.0.borrow().store.get(&rej_key).unwrap().clone();
    let legacy_json = old_json.replace("/home/ada/legacy", "~/legacy");
    assert!(legacy_json.contains("~/legacy"), "expected legacy scope_key rewrite: {legacy_json}");
    b.desk.there.0.borrow_mut().store.insert(rej_key, legacy_json);
    b.restarts(Ends::Killed);
    assert_eq!(b.propose_skill(legacy_cmd), Err(ErrorCode::Declined), "legacy ~/legacy dismissal must block /home/ada/legacy");
    let mut legacy_tilde_cmd = write_cmd("legacyskill", "->a");
    legacy_tilde_cmd.scope = Some(scope_f("~/legacy"));
    assert_eq!(b.propose_skill(legacy_tilde_cmd), Err(ErrorCode::Declined), "legacy ~/legacy dismissal must block ~/legacy");

    // 6. Unresolved relative `./~/work` must be refused and NEVER rewritten into `~/work` or `/home/ada/work`.
    let mut cmd_rel = write_cmd("relskill", "->a");
    cmd_rel.scope = Some(scope_f("./~/work"));
    assert_eq!(b.propose_skill(cmd_rel), Err(ErrorCode::BadArguments), "./~/work without a base must be refused, never turned into ~/work");

    // Approval scope override also resolves via Cx::place (refuses `./~/work`, resolves `~/override` -> `/home/ada/override`).
    let prop_ov = b.propose_skill(write_cmd("ovskill", "noop")).unwrap();
    assert_eq!(b.ask_user(ProposalApprove { proposal: prop_ov.clone(), scope: Some(scope_f("./~/work")) }).unwrap_err(), ErrorCode::BadArguments);
    b.ask_user(ProposalApprove { proposal: prop_ov, scope: Some(scope_f("~/override")) }).unwrap();
    assert_eq!(b.desk.model()[MockLib].ran_scope.get(&()).unwrap().as_str(), r#"{"folders":["/home/ada/override"]}"#);
}

#[test]
fn recording_conflict_on_full_inbox_respects_byte_bound() {
    let mut b = Bench::new();
    puts(&b.desk, "/w/stale", "v1");
    let stale_prop = b.propose_skill(write_cmd("stale", "v1>v2")).unwrap();

    // Fill Inbox right up to just below PROPOSALS_BYTES_MAX (2 MiB).
    let big_chunk = format!("->{}", "y".repeat(48 << 10));
    b.desk.does(|cx| {
        for i in 0..PROPOSALS_MAX {
            let cmd = write_cmd(&format!("pad{i}"), &big_chunk);
            let res = propose::propose(
                cx,
                Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new(&format!("pad{i}")),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.into(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            );
            if matches!(res, Err(ref e) if e.code() == ErrorCode::NoRoom) {
                break;
            }
            res.unwrap();
        }
        // Top off remaining space to within ~8 bytes of PROPOSALS_BYTES_MAX using precisely sized filler cards.
        for j in 0..10 {
            let used: usize = cx.model[Ledger].proposals.iter().map(|(_, p)| p.byte_len()).sum();
            let remaining = crate::limits::PROPOSALS_BYTES_MAX.saturating_sub(used);
            if remaining < 16 {
                break;
            }
            // Binary search body length so total_bytes lands within a few bytes of PROPOSALS_BYTES_MAX.
            let mut lo = 0usize;
            let mut hi = remaining.min(PROPOSAL_COMMAND_BYTES_MAX - 1024);
            let mut best = None;
            while lo <= hi {
                let mid = (lo + hi) / 2;
                let cmd = write_cmd(&format!("exactfill{j}"), &format!("->{}", "z".repeat(mid)));
                let probe_prop = Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new(&format!("exactfill{j}")),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.into(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                };
                match propose::propose(cx, probe_prop) {
                    Ok(id) => {
                        let now_used: usize = cx.model[Ledger].proposals.iter().map(|(_, p)| p.byte_len()).sum();
                        cx.model[Ledger].proposals.remove(&id);
                        best = Some((mid, now_used));
                        lo = mid + 1;
                    }
                    Err(e) if e.code() == ErrorCode::NoRoom => {
                        if mid == 0 {
                            break;
                        }
                        hi = mid - 1;
                    }
                    Err(other) => panic!("unexpected {other:?}"),
                }
            }
            if let Some((mid, _)) = best {
                let cmd = write_cmd(&format!("exactfill{j}"), &format!("->{}", "z".repeat(mid)));
                propose::propose(
                    cx,
                    Proposed {
                        kind: Line::new("skill").unwrap(),
                        summary: Words::new(&format!("exactfill{j}")),
                        why: None,
                        preview: None,
                        target: None,
                        scope: OrAll::ALL,
                        command: cmd.into(),
                        signature: None,
                        similar_to: None,
                        room: None,
                        locked: false,
                        conversation: None,
                        plugin: None,
                    },
                )
                .unwrap();
            } else {
                break;
            }
        }
    });

    // Mutate file on disk so approving `stale_prop` fails with Stale and triggers `given_up` conflict recording.
    puts(&b.desk, "/w/stale", "edited-on-disk");
    let err = b.ask_user(ProposalApprove { proposal: stale_prop.clone(), scope: None }).unwrap_err();
    assert_eq!(err, ErrorCode::Stale);
    is_well(&b.desk);
    let total: usize = ledger(&b.desk).proposals.iter().map(|(_, p)| p.byte_len()).sum();
    assert!(total <= crate::limits::PROPOSALS_BYTES_MAX, "total_bytes {total} exceeded limit");
    assert!(ledger(&b.desk).proposals.get(&stale_prop).is_some(), "stale card stays waiting");

    // Also verify truncation: leave ~32 bytes of headroom (16 bytes from body + 16 bytes from derived preview, less than
    // the full refusal message) and approve again; `conflict` must be recorded truncated with `…` while remaining <= PROPOSALS_BYTES_MAX.
    b.desk.does(|cx| {
        let exact = cx.model[Ledger].proposals.iter().find(|(_, p)| p.summary.told().starts_with("exactfill")).map(|(id, p)| (id.clone(), p.clone()));
        if let Some((id, card)) = exact
            && let Command::SkillWrite(sw) = &card.command.0
            && let Some(body) = sw.body.as_ref()
            && body.as_str().len() > 20
        {
            let name = card.summary.told().to_string();
            let shorter = &body.as_str()[..body.as_str().len() - 16];
            cx.model[Ledger].proposals.remove(&id);
            let cmd = write_cmd(&name, shorter);
            propose::propose(
                cx,
                Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new(&name),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.into(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            )
            .unwrap();
        }
    });
    let err2 = b.ask_user(ProposalApprove { proposal: stale_prop.clone(), scope: None }).unwrap_err();
    assert_eq!(err2, ErrorCode::Stale);
    is_well(&b.desk);
    let total2: usize = ledger(&b.desk).proposals.iter().map(|(_, p)| p.byte_len()).sum();
    assert!(total2 <= crate::limits::PROPOSALS_BYTES_MAX, "total_bytes {total2} exceeded limit after truncated conflict");
    let conflict = ledger(&b.desk).proposals.get(&stale_prop).unwrap().conflict.as_ref().expect("truncated conflict should fit in 32 bytes");
    assert!(conflict.told().ends_with('…'), "expected truncated conflict ending with ellipsis, got {:?}", conflict.told());
}

#[test]
fn scope_rendering_handles_at_folder_without_panic_and_redacts_models() {
    let mut b = Bench::new();
    let secret1 = concat!("sk-", "ant-", "api03-1234567890abcdef1234567890abcdef");
    let secret2 = concat!("AKIA", "IOSFODNN7EXAMPLE");
    let mut cmd = write_cmd("atscope", "->a");
    cmd.scope = Some(OrAll::This(ToolScope {
        projects: None,
        folders: NonEmpty::new(vec![FileArg::new("/home/ada/projects/@team").unwrap(), FileArg::new("~/work/@team").unwrap()]),
        harnesses: None,
        models: NonEmpty::new(vec![
            Line::new(secret1).unwrap(),
            Line::new(secret2).unwrap(),
            Line::new("gpt-5.4").unwrap(),
            Line::new("/Users/ada/My Very Private/team/model.gguf").unwrap(),
            Line::new(r"C:\Users\ada\My Very Private\team\model.gguf").unwrap(),
        ]),
    }));
    let _prop = b.propose_skill(cmd).unwrap();

    // Remote browser listing must NOT panic on `@team` folders and must redact secrets and multi-word Unix/Windows paths
    // on the TYPED model values (not JSON-escaped strings!).
    let remote = Caller::UserInBrowser { device: "dev_1".parse().unwrap() };
    let see_remote = See { model: b.desk.model(), who: &remote, client: None };
    let (rows_remote, _) = proposals(&see_remote);
    assert_eq!(rows_remote.len(), 1);
    let OrAll::This(remote_scope) = &rows_remote[0].scope else { panic!("expected ToolScope") };
    for folder in remote_scope.folders.as_ref().unwrap().as_slice() {
        assert!(!folder.as_str().contains("/home/ada"), "remote folder leaked host path: {folder}");
        assert!(!folder.as_str().contains("~/work"), "remote folder leaked home path: {folder}");
    }
    let remote_models = remote_scope.models.as_ref().unwrap().as_slice();
    assert!(remote_models.iter().any(|m| m.as_str() == "gpt-5.4"), "plain model should remain visible: {remote_models:?}");
    for m in remote_models {
        let s = m.as_str();
        assert!(!s.contains("Users"), "remote model leaked path user component: {s:?}");
        assert!(!s.contains("ada"), "remote model leaked username: {s:?}");
        assert!(!s.contains("My Very Private"), "remote model leaked multi-word path component: {s:?}");
        assert!(!s.contains("team"), "remote model leaked path dir: {s:?}");
        assert!(!s.contains("model.gguf"), "remote model leaked filename from path: {s:?}");
        assert!(!s.contains('/'), "remote model leaked unix separator: {s:?}");
        assert!(!s.contains('\\'), "remote model leaked windows separator: {s:?}");
        assert!(!s.contains(secret1), "remote model leaked secret1: {s:?}");
        assert!(!s.contains(secret2), "remote model leaked secret2: {s:?}");
    }

    // Local window listing must ALSO scrub secrets from typed `models` while preserving plain model names.
    let see_here = See { model: b.desk.model(), who: &Caller::UserHere {}, client: None };
    let (rows_here, _) = proposals(&see_here);
    let OrAll::This(here_scope) = &rows_here[0].scope else { panic!("expected ToolScope") };
    let here_models = here_scope.models.as_ref().unwrap().as_slice();
    assert!(here_models.iter().any(|m| m.as_str() == "gpt-5.4"), "local plain model missing: {here_models:?}");
    for m in here_models {
        let s = m.as_str();
        assert!(!s.contains(secret1), "local model leaked secret1: {s:?}");
        assert!(!s.contains(secret2), "local model leaked secret2: {s:?}");
    }
}

#[test]
fn full_inbox_refuses_new_distinct_session_with_no_room_and_retries_after_free() {
    let mut b = Bench::new();
    let target_cmd = write_cmd("target_card", "->a");
    let target_prop = b.propose_skill(target_cmd.clone()).unwrap();
    assert_eq!(b.list_proposals()[0].sessions, Some(1));

    // Fill Inbox up to within < 8 bytes of PROPOSALS_BYTES_MAX (less than one session ID needs).
    let mut filler_id = None;
    let big_chunk = format!("->{}", "y".repeat(24 << 10));
    b.desk.does(|cx| {
        for i in 0..PROPOSALS_MAX {
            let cmd = write_cmd(&format!("fpad{i}"), &big_chunk);
            match propose::propose(
                cx,
                Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new(&format!("fpad{i}")),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.into(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            ) {
                Ok(id) => {
                    if filler_id.is_none() {
                        filler_id = Some(id);
                    }
                }
                Err(e) if e.code() == ErrorCode::NoRoom => break,
                Err(other) => panic!("unexpected {other:?}"),
            }
        }
        // Top off remaining space with smaller cards until < 10 bytes remain.
        for j in 0..10 {
            let used: usize = cx.model[Ledger].proposals.iter().map(|(_, p)| p.byte_len()).sum();
            let remaining = crate::limits::PROPOSALS_BYTES_MAX.saturating_sub(used);
            if remaining < 10 {
                break;
            }
            let mut lo = 0usize;
            let mut hi = remaining.min(PROPOSAL_COMMAND_BYTES_MAX - 1024);
            let mut best = None;
            while lo <= hi {
                let mid = (lo + hi) / 2;
                let cmd = write_cmd(&format!("exact{j}"), &format!("->{}", "z".repeat(mid)));
                let trial = Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new(&format!("exact{j}")),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.into(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                };
                match propose::propose(cx, trial) {
                    Ok(id) => {
                        cx.model[Ledger].proposals.remove(&id);
                        best = Some(mid);
                        lo = mid + 1;
                    }
                    Err(e) if e.code() == ErrorCode::NoRoom => {
                        if mid == 0 {
                            break;
                        }
                        hi = mid - 1;
                    }
                    Err(other) => panic!("unexpected {other:?}"),
                }
            }
            let Some(mid) = best else { break };
            let cmd = write_cmd(&format!("exact{j}"), &format!("->{}", "z".repeat(mid)));
            propose::propose(
                cx,
                Proposed {
                    kind: Line::new("skill").unwrap(),
                    summary: Words::new(&format!("exact{j}")),
                    why: None,
                    preview: None,
                    target: None,
                    scope: OrAll::ALL,
                    command: cmd.into(),
                    signature: None,
                    similar_to: None,
                    room: None,
                    locked: false,
                    conversation: None,
                    plugin: None,
                },
            )
            .unwrap();
        }
    });

    let remaining = crate::limits::PROPOSALS_BYTES_MAX.saturating_sub(ledger(&b.desk).proposals.iter().map(|(_, p)| p.byte_len()).sum::<usize>());
    assert!(remaining < 10, "expected < 10 bytes free, got {remaining}");

    // Repeat submission from already-recorded session 1 STILL succeeds cleanly without changing count!
    assert_eq!(b.propose_skill(target_cmd.clone()), Ok(target_prop.clone()));
    assert_eq!(ledger(&b.desk).proposals.get(&target_prop).unwrap().sessions, 1);

    // New distinct session 2 cannot fit within PROPOSALS_BYTES_MAX -> MUST return NoRoom without mutating state!
    let mut agent2 = Bench::agent_in(&mut b.desk, 2, Some(2));
    b.desk.asks(&mut agent2, target_cmd.clone());
    assert_eq!(answered(&mut b.desk, &mut agent2), Some(Err(ErrorCode::NoRoom)), "distinct session overflow must fail closed with NoRoom");
    assert_eq!(ledger(&b.desk).proposals.get(&target_prop).unwrap().sessions, 1, "count must remain unchanged on NoRoom");
    assert!(!ledger(&b.desk).proposals.get(&target_prop).unwrap().seen_sessions.contains(&SessionId::here(2)), "seen_sessions must remain unchanged on NoRoom");
    is_well(&b.desk);

    // After freeing space by dismissing one filler card, session 2 succeeds and count increments to 2.
    b.ask_user(ProposalDismiss { proposal: filler_id.unwrap(), remember: Some(false), reason: None }).unwrap();
    b.desk.asks(&mut agent2, target_cmd);
    let reply = answered(&mut b.desk, &mut agent2).unwrap().unwrap().read::<SkillWrite>().unwrap();
    assert_eq!(reply.proposal, Some(target_prop.clone()));
    assert_eq!(ledger(&b.desk).proposals.get(&target_prop).unwrap().sessions, 2, "count must increment after space frees");
}

#[test]
fn distinct_session_counting_deduplicates_past_64_sessions() {
    let mut b = Bench::new();
    let cmd = write_cmd("many_sessions", "->a");
    let first_id = b.propose_skill(cmd.clone()).unwrap();

    // Sessions 2..=70 each submit the same proposal once.
    for s in 2..=70u64 {
        let mut agent = Bench::agent_in(&mut b.desk, s, Some(s));
        b.desk.asks(&mut agent, cmd.clone());
        let id = answered(&mut b.desk, &mut agent).unwrap().unwrap().read::<SkillWrite>().unwrap().proposal.unwrap();
        assert_eq!(id, first_id);
    }
    assert_eq!(b.list_proposals()[0].sessions, Some(70));

    // Sessions 65 and 70 submit the same proposal AGAIN (twice each): must NOT double-count!
    for s in [65u64, 65, 70, 70] {
        let mut agent = Bench::agent_in(&mut b.desk, s, Some(s));
        b.desk.asks(&mut agent, cmd.clone());
        let id = answered(&mut b.desk, &mut agent).unwrap().unwrap().read::<SkillWrite>().unwrap().proposal.unwrap();
        assert_eq!(id, first_id);
    }
    assert_eq!(b.list_proposals()[0].sessions, Some(70), "session 65 and 70 must not be double-counted");
}

#[test]
fn preview_derivation_never_panics_on_escaped_limit_and_rejects_cr_smuggling() {
    let mut b = Bench::new();

    // 1. A valid Text that expands past TEXT_BYTES_MAX under redaction + JSON escaping must return TooLarge, never panic.
    let huge = format!("token=x\n{}", "a".repeat(TEXT_BYTES_MAX - 9));
    let huge_text = Text::new(huge).expect("fits wire Text limit");
    let mut huge_cmd = write_cmd("oversized", "->a");
    huge_cmd.body = Some(huge_text);
    b.desk.does(|cx| {
        let err = propose::propose(
            cx,
            Proposed {
                kind: Line::new("skill").unwrap(),
                summary: Words::new("oversized skill"),
                why: None,
                preview: None,
                target: None,
                scope: OrAll::ALL,
                command: huge_cmd.into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::TooLarge, "oversized command must be refused before preview derivation");
    });

    // 2. Stored card whose SkillWrite.body smuggles extra bytes before `\r` while keeping preview `->reviewed`
    // must fail deserialization into `Kept::unread`, stay invisible, and refuse approval with CoreOutdated.
    let cr_tampered = r#"{"kind":"skill","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"cr tamper","preview":"->reviewed","scope":{"all":true},"command":{"type":"skill.write","skill":"tidy","op":"update","version":1,"scope":{"all":true},"body":"->different\r->reviewed"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#;
    b.desk.there.0.borrow_mut().store.insert(("proposals".into(), serde_json::to_string(&"prop_cr").unwrap()), cr_tampered.into());
    b.restarts(Ends::Killed);

    let see_here = See { model: b.desk.model(), who: &Caller::UserHere {}, client: None };
    let (rows, problem) = proposals(&see_here);
    assert!(rows.is_empty(), "CR-tampered stored card must stay invisible: {rows:?}");
    assert!(problem.is_some(), "proposals_problem must report unread CR-tampered card");
    assert_eq!(b.ask_user(ProposalApprove { proposal: "prop_cr".parse().unwrap(), scope: None }).unwrap_err(), ErrorCode::CoreOutdated);
}

#[test]
fn profile_usage_folders_canonicalize_and_reject_unresolved_relatives() {
    let mut b = Bench::new();
    let digest: Sha256 = "0".repeat(64).parse().unwrap();
    let make_profile_cmd = |folder: &str| AgentProfileSet {
        role: Line::new("worker").unwrap(),
        scope: ProfileScope::Everywhere(ProfileEverywhere {}),
        fields: Some(ProfileFields { projects: Some(OrAll::This(ThesePlaces { projects: None, folders: NonEmpty::new(vec![FileArg::new(folder).unwrap()]) })), ..Default::default() }),
        text: Some(Text::new("profile text").unwrap()),
        hash: Some(digest),
        reset: None,
    };

    // Stage with ~/work, dismiss with remember: true, then resubmit with /home/ada/work -> must match dismissal.
    let mut staged_id = None;
    b.desk.does(|cx| {
        let id = propose::propose(
            cx,
            Proposed {
                kind: Line::new("profile").unwrap(),
                summary: Words::new("profile tilde"),
                why: None,
                preview: None,
                target: None,
                scope: OrAll::ALL,
                command: make_profile_cmd("~/work").into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )
        .unwrap();
        staged_id = Some(id);
    });
    b.ask_user(ProposalDismiss { proposal: staged_id.unwrap(), remember: Some(true), reason: None }).unwrap();

    b.desk.does(|cx| {
        let err = propose::propose(
            cx,
            Proposed {
                kind: Line::new("profile").unwrap(),
                summary: Words::new("profile absolute"),
                why: None,
                preview: None,
                target: None,
                scope: OrAll::ALL,
                command: make_profile_cmd("/home/ada/work").into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::Declined, "canonicalized /home/ada/work must hit remembered ~/work dismissal");

        // Unresolved relative `./~/work` in profile usage folders must be refused at staging.
        let err = propose::propose(
            cx,
            Proposed {
                kind: Line::new("profile").unwrap(),
                summary: Words::new("profile bad rel"),
                why: None,
                preview: None,
                target: None,
                scope: OrAll::ALL,
                command: make_profile_cmd("./~/work").into(),
                signature: None,
                similar_to: None,
                room: None,
                locked: false,
                conversation: None,
                plugin: None,
            },
        )
        .unwrap_err();
        assert_eq!(err.code(), ErrorCode::BadArguments, "unresolved ./~/work in profile folders must be refused");
    });

    // Stored AgentProfileSet containing non-canonical `./~/work` in fields.projects.folders must fail load into unread
    // (while an otherwise identical row with canonical `/home/ada/work` loads cleanly).
    let good_stored = r#"{"kind":"profile","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"good profile folder","preview":"profile text","scope":{"all":true},"command":{"type":"agent.profile.set","role":"worker","scope":{"kind":"everywhere"},"fields":{"projects":{"folders":["/home/ada/work"]}},"text":"profile text","hash":"0000000000000000000000000000000000000000000000000000000000000000"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#;
    let bad_stored = r#"{"kind":"profile","signature":"0000000000000000000000000000000000000000000000000000000000000000","scope_key":"all","summary":"bad profile folder","preview":"profile text","scope":{"all":true},"command":{"type":"agent.profile.set","role":"worker","scope":{"kind":"everywhere"},"fields":{"projects":{"folders":["./~/work"]}},"text":"profile text","hash":"0000000000000000000000000000000000000000000000000000000000000000"},"proposed_by":{"caller":{"kind":"agent","agent":"agt_1","role":"tab_agent"},"at":0},"sessions":1}"#;
    b.desk.there.0.borrow_mut().store.insert(("proposals".into(), serde_json::to_string(&"prop_good_prof").unwrap()), good_stored.into());
    b.desk.there.0.borrow_mut().store.insert(("proposals".into(), serde_json::to_string(&"prop_bad_prof").unwrap()), bad_stored.into());
    b.restarts(Ends::Killed);
    assert!(ledger(&b.desk).proposals.get(&"prop_good_prof".parse().unwrap()).is_some(), "canonical agent.profile.set stored row must load");
    assert_eq!(b.ask_user(ProposalApprove { proposal: "prop_bad_prof".parse().unwrap(), scope: None }).unwrap_err(), ErrorCode::CoreOutdated);
}
