//! Keep the original request (or autonomous start) across the three file workers.
//! The owner rechecks its intent in the final turn, before consuming the reservation.

use deckhand_protocol::{
    command::{
        Wire,
        agents::AgentStarted,
        desk::{Done, SessionReply},
    },
    error::Refusal,
};

use crate::library::{
    self, ExportPlan, GatheredGive, GiveRequest, Given, Reserved, StageReservationId, StagedGive, VerifiedDelivery, export_given, gather_for_launch, pin_delivery, resolve_given, stage_for_launch,
    verify_for_handoff,
};
use crate::{
    engine::{Cx, GivenUp, On, Outcome, Step, Unasked, on},
    harness::{self, Begun, EffectiveLaunch, LaunchInputs, McpFacts, Saw, Wish},
    launch::Owner,
};

fn request(facts: &EffectiveLaunch) -> GiveRequest {
    let mut req = GiveRequest {
        project: facts.project,
        folder: facts.folder.clone(),
        account: facts.account.clone(),
        pi_home: facts.pi_home.clone(),
        harness: facts.harness.clone(),
        model: facts.model.clone(),
        is_atlas: facts.is_atlas,
        is_chat: facts.is_chat,
        shared_profile: facts.shared_profile,
        user_args: facts.user_args.clone(),
        codex_version: facts.version,
        mcp_problem: None,
        claude_has_managed_mcp: false,
        codex_mcp_server_ids: vec![],
        copilot_mcp_server_ids: vec![],
    };
    match &facts.mcp {
        McpFacts::Unavailable(code) => req.mcp_problem = Some(*code),
        McpFacts::Claude { managed } => req.claude_has_managed_mcp = *managed,
        McpFacts::Codex(Some(ids)) => req.codex_mcp_server_ids.clone_from(ids),
        McpFacts::Copilot(Some(ids)) => req.copilot_mcp_server_ids.clone_from(ids),
        _ => {}
    }
    req
}

pub(crate) struct Prepared(Box<Export>, Box<VerifiedDelivery>);
impl Prepared {
    pub(crate) fn pin<T>(
        self,
        cx: &mut Cx<'_>,
        owner: &Owner,
        start: impl FnOnce(&mut Cx<'_>, &LaunchInputs<'_>) -> Result<(Option<deckhand_holder_wire::ChildKey>, T), Refusal>,
    ) -> Result<T, Refusal> {
        let Export { request, given, plan } = *self.0;
        pin_delivery(cx, owner, &request, given, plan, *self.1, |cx, delivery| {
            let inputs = LaunchInputs {
                stage_dir: &delivery.stage_dir,
                args: &delivery.args,
                env: &delivery.env,
                codex_skills_catalog: delivery.codex_skills_catalog.as_deref(),
                delivery_digest: delivery.delivery_digest,
            };
            start(cx, &inputs)
        })
    }
}

pub(crate) struct AgentLaunch {
    pub saw: Saw,
    delivery: Option<(EffectiveLaunch, Prepared)>,
}
impl AgentLaunch {
    /// Only a plain lookup can be retried in this turn. A refused pin must roll back.
    pub(crate) fn prepared(&self) -> bool {
        self.delivery.is_some()
    }
    pub(crate) fn start(self, cx: &mut Cx<'_>, wish: &Wish, restart: bool) -> Result<Option<Begun>, Refusal> {
        let saw = &self.saw;
        let Some((expected, prepared)) = self.delivery else {
            if restart && harness::restarts(cx, wish, saw)?.is_some() {
                return Ok(None);
            }
            let begun = harness::start(cx, wish, saw)?;
            // A plain replacement, unlike pin_delivery, has no new mount to clear the old report.
            library::forget_session(cx, wish.agent);
            return Ok(Some(begun));
        };
        prepared.pin(cx, &wish.owner, |cx, inputs| {
            if restart && harness::restarts_prepared(cx, wish, saw, &expected, inputs)?.is_some() {
                return Ok((None, None));
            }
            let begun = harness::start_prepared(cx, wish, saw, &expected, inputs)?;
            Ok((Some(begun.child), Some(begun)))
        })
    }
}

pub(crate) trait Agent: Unasked<Came = Saw, Reply: Queue> {
    fn launch(self, cx: &mut Cx<'_>, launch: AgentLaunch) -> Outcome<Self::Reply>;
    fn lookup_failed(self, _: &mut Cx<'_>, why: Refusal) -> Outcome<Self::Reply> {
        Err(why)
    }
    fn prepare(self, cx: &mut Cx<'_>, wish: &Wish, saw: Saw) -> Outcome<Self::Reply> {
        if !library::managed(cx.model, wish.project, &wish.harness) {
            return self.launch(cx, AgentLaunch { saw, delivery: None });
        }
        match harness::effective_launch(cx, wish, &saw) {
            Ok(facts) => prepare(cx, request(&facts), Ready(self, saw, facts)),
            Err(why) => self.lookup_failed(cx, why),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
struct Ready<S>(S, Saw, EffectiveLaunch);
impl<S: Agent> Step for Ready<S> {
    type Came = Option<Prepared>;
    type Reply = S::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        self.0.launch(cx, AgentLaunch { saw: self.1, delivery: came?.map(|prepared| (self.2, prepared)) })
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        self.0.given_up(cx, why, said);
    }
}
impl<S: Agent> Unasked for Ready<S> {
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.still(cx)
    }
    fn is_for(&self) -> Option<on::EndOf> {
        self.0.is_for()
    }
}

// A session command must continue to wait on its own request. Atlas, jobs and
// automatic restarts instead carry their original cancellation/authority checks.
pub(crate) trait Queue: Wire + Sized {
    fn queue<S: Unasked<Reply = Self>>(cx: &mut Cx<'_>, id: Option<StageReservationId>, on: On<S::Came>, step: S) -> Outcome<Self>;
}
impl Queue for AgentStarted {
    fn queue<S: Unasked<Reply = Self>>(cx: &mut Cx<'_>, id: Option<StageReservationId>, on: On<S::Came>, step: S) -> Outcome<Self> {
        match id {
            Some(id) => id.wait(cx, on, step),
            None => cx.wait(on, step),
        }
    }
}
impl Queue for SessionReply {
    fn queue<S: Unasked<Reply = Self>>(cx: &mut Cx<'_>, id: Option<StageReservationId>, on: On<S::Came>, step: S) -> Outcome<Self> {
        match id {
            Some(id) => id.wait(cx, on, step),
            None => cx.wait(on, step),
        }
    }
}
impl Queue for Done {
    fn queue<S: Unasked<Reply = Self>>(cx: &mut Cx<'_>, id: Option<StageReservationId>, on: On<S::Came>, step: S) -> Outcome<Self> {
        match id {
            Some(id) => id.begin(cx, on, step),
            None => cx.begin(on, step),
        }?;
        Ok(Done {}.into())
    }
}

pub(crate) fn prepare<S: Unasked<Came = Option<Prepared>, Reply: Queue>>(cx: &mut Cx<'_>, req: GiveRequest, next: S) -> Outcome<S::Reply> {
    let gather = gather_for_launch(cx.model, &req)?;
    S::Reply::queue(cx, None, on::work(gather), Preparing(next, req))
}

#[derive(Debug, Clone, PartialEq)]
struct Preparing<S, P>(S, P);
impl<S: Unasked, P> Unasked for Preparing<S, P>
where
    Self: Step,
{
    fn still(&self, cx: &Cx<'_>) -> bool {
        self.0.still(cx)
    }
    fn is_for(&self) -> Option<on::EndOf> {
        self.0.is_for()
    }
}
#[derive(Debug, Clone, PartialEq)]
struct Export {
    request: GiveRequest,
    given: Given,
    plan: ExportPlan,
}
#[derive(Debug, Clone, PartialEq)]
struct Verify(Box<Export>);

pub(super) fn drops<S: Agent>(cx: &mut Cx<'_>, why: &Refusal, which: impl Fn(&S) -> bool) {
    cx.end_with(why, |step: &Preparing<Ready<S>, GiveRequest>| which(&step.0.0));
    Reserved::end_stage_with(cx, why, |step: &Preparing<Ready<S>, Box<Export>>| which(&step.0.0));
    cx.end_with(why, |step: &Reserved<Preparing<Ready<S>, Verify>>| which(&step.step().0.0));
}

impl<S: Unasked<Came = Option<Prepared>, Reply: Queue>> Step for Preparing<S, GiveRequest> {
    type Came = GatheredGive;
    type Reply = S::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        let gathered = came?;
        // A request's authority check does not know whether this start still owns its tab.
        if !self.0.still(cx) {
            return Err(super::start::cancelled());
        }
        let given = resolve_given(cx.model, &self.1, &gathered)?;
        let defaults = given.has_default_profiles();
        // The bundled prompts and unmodified built-in profiles already belong to
        // the plain adapter. They alone must not require a plugin or a pin.
        if !given.managed_only.on
            && !given.managed_only.everywhere
            && given.skills.is_empty()
            && given.instructions.text.is_empty()
            && given.off_tool_ids.is_empty()
            && given.suppressed_bundled_prompts.is_empty()
            && defaults
            && given.prompts.iter().all(|prompt| prompt.is_bundled)
        {
            return self.0.go_on(cx, Ok(None));
        }
        let plan = export_given(&given, cx.model.engine.data(), &self.1)?;
        if defaults && plan.args.is_empty() && plan.env.is_empty() && plan.codex_skills_catalog.is_none() && plan.emitted_tools.is_empty() {
            return self.0.go_on(cx, Ok(None));
        }
        let stage = stage_for_launch(cx, &plan, cx.now().wall)?;
        S::Reply::queue(cx, Some(stage.reservation_id()), on::work(stage), Preparing(self.0, Box::new(Export { request: self.1, given, plan })))
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        self.0.given_up(cx, why, said);
    }
}
impl<S: Unasked<Came = Option<Prepared>, Reply: Queue>> Step for Preparing<S, Box<Export>> {
    type Came = StagedGive;
    type Reply = S::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        let staged = came?;
        let verify = verify_for_handoff(cx.model, &self.1.request, &staged, &self.1.plan)?;
        S::Reply::queue(cx, Some(staged.reservation_id()), on::work(verify), Preparing(self.0, Verify(self.1)))
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        self.0.given_up(cx, why, said);
    }
}
impl<S: Unasked<Came = Option<Prepared>>> Step for Preparing<S, Verify> {
    type Came = VerifiedDelivery;
    type Reply = S::Reply;
    fn go_on(self, cx: &mut Cx<'_>, came: Result<Self::Came, Refusal>) -> Outcome<Self::Reply> {
        self.0.go_on(cx, Ok(Some(Prepared(self.1.0, Box::new(came?)))))
    }
    fn given_up(self, cx: &mut Cx<'_>, why: GivenUp, said: &Refusal) {
        self.0.given_up(cx, why, said);
    }
}
