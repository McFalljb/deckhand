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
    number::Positive,
    policy::{Act, Decision, Level, PolicyAct, PolicyChange, Reach},
    text::{FileArg, Line, Sha256, Text, Wall},
    view::AttentionView,
    which::{ForOneHarness, FromSource, OneSkill, OrAll, TemplatePlace, TheseHarnesses, ToolPlace, Yes},
};

use super::*;
use crate::{
    engine::{
        Cx, Handle, Outcome, Step, Warning,
        command::{commands, proposes},
        io::files::{New, NewFile},
        testing::{Cast, Desk, Ends, Heard, Someone, always, cast, for_agent, setup},
        tokens::{Gets, Token},
    },
    ledger::{
        Change, Image, Ledger, News as LedgerNews, Part, ProposalDecision, Proposed, change, chosen, in_attention, proposals,
        propose::{self, is_pinned},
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
        let proposal = propose::propose(
            cx,
            Proposed {
                kind: Line::new("instructions").unwrap(),
                summary: Words::new("Update instructions"),
                why: None,
                preview: self.text.as_ref().map(|t| Words::new(t.as_str())),
                target: Some(Words::new("instructions.md")),
                scope: OrAll::ALL,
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
    fn run(self, _: &mut Cx<'_>) -> Outcome<deckhand_protocol::command::library::InstructionReply> {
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
    // Steps: 0 = before Prepare finishes, 1 = after Prepare (before Act 0), 2 = after Act 0 (part 1 written, before Act 1),
    // 3 = after Act 1 (is_over committed Done + card removal in same unit).
    for how in [Ends::Killed, Ends::PowerCut] {
        for stop_at in 0..=3 {
            let mut b = Bench::new();
            puts(&b.desk, "/w/tidy", "old");
            puts(&b.desk, "/w/tidy.b", "old");
            let mut cmd = write_cmd("tidy", "old>new");
            cmd.description = Some(Line::new("two files").unwrap());
            let prop = b.propose_skill(cmd).unwrap();
            assert_eq!(b.list_proposals().len(), 1);

            b.desk.asks(&mut b.user, ProposalApprove { proposal: prop.clone(), scope: None });
            match stop_at {
                0 => {
                    assert!(b.desk.is_at_work("Prepare"));
                }
                1 => {
                    b.desk.works("Prepare");
                    assert!(b.desk.is_at_work("Act("));
                }
                2 => {
                    b.desk.works("Prepare");
                    b.desk.works("Act(");
                    // File 1 already changed on disk, file 2 not yet: must still have card, then roll back on restart!
                    assert_eq!(text(&b.desk, "/w/tidy"), "new");
                    assert!(b.desk.is_at_work("Act("));
                    assert_eq!(ledger(&b.desk).proposals.len(), 1, "card stays until whole change is done");
                }
                3 => {
                    b.desk.works("Prepare");
                    b.desk.works("Act(");
                    b.desk.works("Act(");
                    assert_eq!(ledger(&b.desk).proposals.len(), 0, "card removed in the very unit change finished");
                }
                _ => unreachable!(),
            }

            b.restarts(how);
            is_at_rest(&b.desk);

            let has_card = ledger(&b.desk).proposals.get(&prop).is_some();
            let done_changes: Vec<_> = changes(&b.desk).into_iter().filter(|(_, r)| r.kind == LedgerKind::Skill).collect();
            let has_change = !done_changes.is_empty();
            // Invariant: card OR change, never both, never neither!
            assert_ne!(has_card, has_change, "{how:?} stop_at={stop_at}: card={has_card} change={has_change}");
            if stop_at < 3 {
                assert!(has_card, "{how:?} stop_at={stop_at} must keep card");
                assert_eq!((text(&b.desk, "/w/tidy"), text(&b.desk, "/w/tidy.b")), ("old".into(), "old".into()), "unfinished change rolled back");
            } else {
                assert!(has_change, "{how:?} stop_at=3 must keep change");
                assert_eq!((text(&b.desk, "/w/tidy"), text(&b.desk, "/w/tidy.b")), ("new".into(), "new".into()));
                let (cid, row) = &done_changes[0];
                assert_eq!(row.by, Some(Caller::UserHere {}));
                assert_eq!(proposed_by(b.desk.model(), *cid).unwrap().caller, Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent });
            }
        }

        // Choice approval (single-unit commit): power cut immediately after still keeps change and drops card atomically.
        let mut b = Bench::new();
        let prop = b.propose_skill(write_cmd("tidy", "choose")).unwrap();
        let reply = b.ask_user(ProposalApprove { proposal: prop.clone(), scope: None }).unwrap();
        let cid = reply.change.expect("choice change id");
        b.restarts(how);
        assert!(ledger(&b.desk).proposals.get(&prop).is_none(), "choice card gone after {how:?}");
        assert!(ledger(&b.desk).changes.get(&cid).is_some(), "choice change kept after {how:?}");
        assert_eq!(proposed_by(b.desk.model(), cid).unwrap().caller, Caller::Agent { agent: AgentId::here(1), role: AgentRole::TabAgent });
    }
}

// ---- Prove first (c): exact bytes or refused with conflict

#[test]
fn what_was_proposed_is_done_to_the_byte_or_refused_with_conflict() {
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
        AgentProfileAdopt { which: OrAll::ALL, scope: ProfileScope::Everywhere(ProfileEverywhere {}), role: None, archive_source: None }.into(),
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

    // Every CommandName with `proposes(name)` has a pinned variant accepted by `is_pinned`.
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
        AgentProfileClone {
            from: Line::new("a").unwrap(),
            from_scope: ProfileScope::Everywhere(ProfileEverywhere {}),
            role: Line::new("b").unwrap(),
            scope: ProfileScope::Everywhere(ProfileEverywhere {}),
        }
        .into(),
        AgentProfileRemove { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), hash: Some(digest) }.into(),
        AgentProfileArchive { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}), archived: true, hash: Some(digest) }.into(),
        AgentProfilePurge { role: Line::new("r").unwrap(), scope: ProfileScope::Everywhere(ProfileEverywhere {}) }.into(),
        AgentProfileAdopt { which: OrAll::This(FromSource { source: FileArg::new("/w/a.md").unwrap() }), scope: ProfileScope::Everywhere(ProfileEverywhere {}), role: None, archive_source: None }
            .into(),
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
    ];
    let covered: BTreeSet<CommandName> = pinned_samples
        .iter()
        .map(|cmd| {
            assert!(is_pinned(cmd), "pinned sample rejected: {:?}", cmd.name());
            cmd.name()
        })
        .collect();
    let expected: BTreeSet<CommandName> = CommandName::ALL.iter().copied().filter(|name| proposes(*name)).collect();
    assert_eq!(covered, expected, "every proposing command must be covered by is_pinned");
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
        hash: Some(Sha256([1; 32])),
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
