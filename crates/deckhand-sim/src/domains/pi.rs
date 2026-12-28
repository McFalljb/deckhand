//! `deckhand_core::pi` in the simulator: readiness (`Fact::Now`), prompt delivery, slash-command
//! parking, bridge refusals, turn lifecycle, conversation switches, and crash/restart recovery.

use std::collections::{BTreeMap, BTreeSet};

use deckhand_core::{
    activity::{self, Known, New, Title},
    engine::{
        io::Peer,
        testing::{Someone, What as Left, always, program},
        tokens::{self, Gets, Token},
    },
    harness::Harness,
    model::place::{Place, Words},
    pi::{self, PromptOutcome},
};
use deckhand_holder_wire::ChildKey;
use deckhand_protocol::{
    activity::Reporter,
    agent::{ConversationFact, Fact, Integration, IntegrationAbility, NowFact, TaskBeganFact, TaskEndedFact, TaskKind, TurnBeganFact, TurnEnd, TurnEndedFact},
    caller::{AgentRole, Caller, Placement},
    command::{
        Command,
        agents::{AgentExtension, AgentReport},
        desk::Done,
    },
    error::{ErrorCode, Refusal},
    hello::{Client as HelloClient, IntegrationHello},
    id::{AgentId, ConversationId, SessionId, TabId},
    message::{CallWhat, CoreMessage, Final, Finished, ResultMessage},
    number::Count,
    text::{HarnessId, Line, Text},
};
use serde_json::json;

use crate::{
    judge::{Asked, Rows},
    lane::{Dice, Did, Does, Lane, Step},
    run::{OTHER_AGENT, Run, WINDOW},
};

const PI_AGENT_NUM: u64 = 2;

fn pi_agent() -> AgentId {
    AgentId::here(PI_AGENT_NUM)
}

#[derive(Default)]
pub struct Pi {
    /// Stand-in integration link for `pi_agent()`.
    bridge: Option<Someone>,
    /// Open `CallWhat::Prompt` calls awaiting a bridge answer.
    open_calls: Vec<(Count, u32)>,
    /// Every delivery ID ever committed in the current timeline.
    issued: BTreeSet<u32>,
    /// Delivery IDs actually sent to the bridge (`CallWhat::Prompt`).
    delivered: BTreeSet<u32>,
    /// Delivery IDs permitted one crash-recovery retry (in-flight when core died).
    allow_retry: BTreeSet<u32>,
    /// Committed delivery IDs that have not yet settled; must never silently disappear across restarts.
    outstanding: BTreeSet<u32>,
    /// Delivery IDs that have settled, and their single terminal outcome.
    settled: BTreeMap<u32, PromptOutcome>,
    /// Last observed `AgentPrompts.outcome_seq` in the current core lifetime.
    seen_outcome_seq: u64,
    /// Number of store rollbacks already reconciled so checks stay active after rollback.
    rollback_count: u64,
    /// Whether the stand-in bridge currently considers a background task running.
    bg_task: bool,
    /// Conversation counter for `ConversationFact` switches.
    conv: u64,
    /// Whether fake bundled Pi integration files have been seeded on disk.
    seeded_integration: bool,
}

impl Lane for Pi {
    const STEPS: &[Step<Self>] = &[
        ("begins", 8, Self::begins),
        ("connects", 8, Self::connects),
        ("ready", 10, Self::ready),
        ("parks_prompt", 12, Self::parks_prompt),
        ("parks_slash", 10, Self::parks_slash),
        ("answers_call", 14, Self::answers_call),
        ("turn_event", 12, Self::turn_event),
        ("bg_task", 6, Self::bg_task),
        ("switches_conv", 4, Self::switches_conv),
        ("toggles_extension", 4, Self::toggles_extension),
    ];
    const SOMETIMES: &[&str] = &["pi prompt parked before ready", "pi prompt ran", "pi prompt refused", "pi slash never began", "pi extension toggled"];

    fn claims(&mut self, _: &Run, left: &Left) -> bool {
        matches!(left, Left::Call(CallWhat::Prompt(_)))
    }

    fn before_restart(&mut self, run: &Run, next: &Rows) {
        // A step can expire a prompt and then lose power. The outcome log dies with the core.
        // A write after the simulated cut can *appear* to succeed, so require the recovery
        // store to have issued the delivery and no longer owe it before counting settlement.
        let seen = std::mem::take(&mut self.seen_outcome_seq);
        let agent = pi_agent();
        let key = json!(agent).to_string();
        let Some(last) = next.get(&("pi_deliveries".into(), key.clone())) else { return };
        let issued = serde_json::from_str::<u32>(last).expect("delivery counter");
        let kept = next.get(&("pi_prompts".into(), key)).map(|row| serde_json::from_str::<BTreeMap<String, serde_json::Value>>(row).expect("prompt slots")).unwrap_or_default();
        for (seq, delivery, outcome) in pi::prompt_state(run.desk.model(), agent).outcomes {
            let id = delivery.get();
            if seq > seen && id <= issued && !kept.values().any(|slot| slot["delivery"] == id) {
                self.record_settlement(id, outcome);
            }
        }
    }

    fn always(&mut self, run: &mut Run) {
        self.reconcile_rollback(run);
        self.drain_bridge_calls(run);

        let agent = pi_agent();
        if !activity::is_there(run.desk.model(), agent) {
            self.bridge = None;
            self.open_calls.clear();
            self.bg_task = false;
            self.outstanding.clear();
            self.seen_outcome_seq = 0;
            return;
        }

        let st = pi::prompt_state(run.desk.model(), agent);

        if let Some(retrying) = st.retrying {
            self.allow_retry.insert(retrying.get());
        }

        // Observe EVERY settled outcome in sequence, rejecting double settlements.
        for (seq, delivery, outcome) in &st.outcomes {
            if *seq <= self.seen_outcome_seq {
                continue;
            }
            self.seen_outcome_seq = *seq;
            let id = delivery.get();
            match outcome {
                PromptOutcome::Ran => run.reached("pi prompt ran"),
                PromptOutcome::Refused(_) => run.reached("pi prompt refused"),
                PromptOutcome::NeverBegan => run.reached("pi slash never began"),
            }
            self.record_settlement(id, outcome.clone());
        }

        // Active slots snapshot.
        let active: BTreeSet<u32> = [st.in_flight, st.retrying, st.awaiting_start, st.followup, st.first, st.parked].into_iter().flatten().map(deckhand_protocol::number::Positive::get).collect();

        // 1. No already-settled delivery may re-enter any active slot.
        for &id in &active {
            assert!(!self.settled.contains_key(&id), "settled delivery {id} became active again");
        }

        // 2. No outstanding committed delivery may silently disappear (including across restarts).
        //    Only an exited agent drops kept obligations on restart.
        let exited = matches!(activity::does(run.desk.model(), agent), Some((deckhand_protocol::activity::ActivityState::Exited(_), _)));
        if exited {
            self.outstanding.clear();
        } else {
            for &id in &self.outstanding {
                assert!(active.contains(&id), "outstanding delivery {id} disappeared without settling (active: {active:?}, settled: {:?})", self.settled);
            }
        }
    }

    fn at_rest(&mut self, run: &mut Run) {
        self.always(run);
        assert!(self.outstanding.is_empty(), "unsettled prompts: {:?}", self.outstanding);
        let st = pi::prompt_state(run.desk.model(), pi_agent());
        assert!([st.in_flight, st.retrying, st.awaiting_start, st.followup, st.first, st.parked].into_iter().all(|slot| slot.is_none()));
        assert!(self.open_calls.is_empty());
        assert!(!run.rows("pi_prompts").contains_key(&json!(pi_agent()).to_string()));
    }

    fn heals(&mut self, run: &mut Run) {
        self.always(run);
        if self.outstanding.is_empty() && self.open_calls.is_empty() {
            return;
        }
        if self.bridge.is_none() {
            self.connects(run, &mut Dice(0));
        }
        self.send_report(
            run,
            AgentReport { facts: vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] })], conversation: None, began: None, delivery_digest: None, takes_news: None },
        );
        self.bg_task = false;
        // One refusal or expiry can release another parked prompt. No new obligations are issued here.
        for _ in 0..=self.outstanding.len() + self.open_calls.len() {
            self.always(run);
            if let Some((call, _)) = self.open_calls.pop() {
                let bridge = self.bridge.as_ref().expect("open call has a bridge");
                run.desk.answers(bridge, call, Final::from(Refusal::new(ErrorCode::NotNow, "healed")));
            } else if self.outstanding.is_empty() {
                break;
            } else {
                run.later(pi::BOOT_WAIT);
            }
        }
    }
}

fn has_link(run: &Run, link: deckhand_core::engine::LinkId) -> bool {
    run.desk.model().engine.links().any(|(id, _)| *id == link)
}

fn seed_fake_integration(run: &Run) {
    let data = String::from(run.desk.model().engine.data().clone());
    let roots = [run.desk.model().engine.setup().installed.as_ref().map(|ver| format!("{data}/v2/core/{ver}/pi")), Some(format!("{data}/v2/integrations/pi"))];
    let files = run.desk.there.0.borrow().files.clone();
    for root in roots.into_iter().flatten() {
        files.put(
            format!("{root}/extensions.json"),
            r#"{"extensions":[{"name":"deckhand","required":true,"default":true,"does":"Core bridge"},{"name":"voice-input","required":false,"default":false,"does":"Voice"}]}"#,
        );
        files.put(format!("{root}/extensions/deckhand/index.ts"), "export default 1;");
        files.put(format!("{root}/extensions/voice-input/index.ts"), "export default 2;");
    }
}

impl Pi {
    fn record_settlement(&mut self, id: u32, outcome: PromptOutcome) {
        assert!(self.settled.insert(id, outcome.clone()).is_none(), "delivery {id} settled twice (second outcome: {outcome:?})");
        self.outstanding.remove(&id);
        self.allow_retry.remove(&id);
    }

    /// Scopes rollback tolerance ONLY to deliveries discarded by the older store snapshot,
    /// leaving all settlement, non-duplication, and non-disappearance checks active afterward.
    fn reconcile_rollback(&mut self, run: &Run) {
        let now_rollbacks = run.judge.reached.get("an older store was put back").copied().unwrap_or(0);
        if now_rollbacks == self.rollback_count {
            return;
        }
        self.rollback_count = now_rollbacks;

        let agent = pi_agent();
        let key = json!(agent).to_string();
        let restored_max = run.rows("pi_deliveries").get(&key).and_then(serde_json::Value::as_u64).unwrap_or(0) as u32;

        // Drop only deliveries from the discarded future timeline (> restored_max).
        self.issued.retain(|&id| id <= restored_max);
        self.delivered.retain(|&id| id <= restored_max);
        self.allow_retry.retain(|&id| id <= restored_max);
        self.settled.retain(|&id, _| id <= restored_max);

        // Reconcile outstanding deliveries strictly to what the restored snapshot actually holds.
        let st = pi::prompt_state(run.desk.model(), agent);
        let restored_active: BTreeSet<u32> =
            [st.in_flight, st.retrying, st.awaiting_start, st.followup, st.first, st.parked].into_iter().flatten().map(deckhand_protocol::number::Positive::get).collect();
        self.outstanding = restored_active;
        // Deliveries that were settled in the future timeline but are active again in the restored snapshot
        // are un-settled in the restored timeline; allow retry for any restored retrying delivery.
        for &id in &self.outstanding {
            self.settled.remove(&id);
        }
        if let Some(r) = st.retrying {
            self.allow_retry.insert(r.get());
        }
        self.seen_outcome_seq = 0;
        self.open_calls.clear();
    }

    fn record_bridge_call(&mut self, call: Count, delivery: u32) {
        assert!(!self.open_calls.iter().any(|(c, d)| *c == call || *d == delivery), "duplicate open bridge prompt call: call={call:?} delivery={delivery}");
        assert!(!self.settled.contains_key(&delivery), "bridge dispatched already-settled delivery {delivery}");
        if !self.delivered.insert(delivery) {
            // Re-dispatching an already-delivered ID is legal ONLY once for a crash-recovered in-flight prompt.
            assert!(self.allow_retry.remove(&delivery), "duplicate bridge prompt call for delivery {delivery} without crash recovery");
        }
        self.open_calls.push((call, delivery));
    }

    fn drain_bridge_calls(&mut self, run: &mut Run) {
        let Some(bridge) = &self.bridge else {
            return;
        };
        if !has_link(run, bridge.link) {
            // Link went away (e.g. core restarted); any open call may legitimately be retried after reconnect.
            for (_, delivery) in self.open_calls.drain(..) {
                self.allow_retry.insert(delivery);
            }
            self.bridge = None;
            return;
        }
        let link = bridge.link;
        let msgs = run.desk.reads(link);
        for msg in msgs {
            if let CoreMessage::Call(call) = msg
                && let CallWhat::Prompt(p) = call.what
            {
                self.record_bridge_call(call.call, p.delivery.get());
            }
        }
    }

    fn ensure_integration_loaded(&mut self, run: &mut Run) {
        if !self.seeded_integration {
            seed_fake_integration(run);
            self.seeded_integration = true;
        }
        while run.desk.is_at_work("LoadPi") {
            run.desk.works("LoadPi");
        }
        if pi::PI.extensions(run.desk.model()).is_empty() {
            let data = run.desk.model().engine.data().clone();
            let os = run.desk.model().engine.setup().os.as_str().to_owned();
            let installed = run.desk.model().engine.setup().installed.as_ref().map(|v| v.as_str().to_owned());
            let bundled = run.desk.model().engine.setup().integrations.clone();
            let is_tried = run.desk.model().engine.setup().is_tried;
            let integ = {
                let mut files = run.desk.there.0.borrow().files.files();
                pi::discover_integration(&mut files, &data, &os, installed.as_deref(), bundled.as_ref(), is_tried)
            };
            run.does(|cx| pi::set_integration(cx, integ));
        }
    }

    fn begins(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        self.ensure_integration_loaded(run);
        let agent = pi_agent();
        if activity::is_there(run.desk.model(), agent) {
            return None;
        }
        run.does(|cx| {
            activity::comes(
                cx,
                agent,
                New {
                    role: AgentRole::TabAgent,
                    harness: HarnessId::new("pi").unwrap(),
                    parent: None,
                    reporter: Reporter::Link,
                    answers: false,
                    known: Known {
                        tab: Some(TabId::here(77)),
                        session: Some(SessionId::here(77)),
                        placement: Placement::Host,
                        account: None,
                        folder: Some(Place::new("/w/pi").unwrap()),
                        title: Some(Title { text: Words::new("Sim Pi"), by_user: false }),
                        result_file: None,
                    },
                },
            );
            activity::began(cx, agent, ChildKey::new(77).unwrap());
        });
        self.bridge = None;
        self.open_calls.clear();
        self.bg_task = false;
        Some(())
    }

    fn connects(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let agent = pi_agent();
        if !activity::is_there(run.desk.model(), agent) {
            return None;
        }
        if self.bridge.as_ref().is_some_and(|b| has_link(run, b.link)) {
            return None;
        }
        let mut secret = None;
        run.does(|cx| {
            secret = Some(tokens::give(
                cx,
                Token { caller: Caller::Agent { agent, role: AgentRole::TabAgent }, gets: Gets::Nothing, tab: Some(TabId::here(77)), session: Some(SessionId::here(77)), good: always() },
            ));
        });
        let hello = IntegrationHello {
            token: secret?,
            integration: Integration {
                harness: HarnessId::new("pi").unwrap(),
                version: Line::new("1.4.0").unwrap(),
                tools: vec![],
                abilities: vec![IntegrationAbility::Prompt, IntegrationAbility::Interrupt, IntegrationAbility::Reload, IntegrationAbility::Rename],
                failed: None,
            },
        };
        let bridge = run.desk.opens(Peer::Program { line: vec![program(1)], ours: None }, HelloClient::Integration(hello)).ok()?;
        run.judge.comes(bridge.run, Count::default(), None, &[]);
        self.bridge = Some(bridge);
        self.open_calls.clear();
        Some(())
    }

    fn send_report(&mut self, run: &mut Run, report: AgentReport) -> Did {
        let link = self.bridge.as_ref()?.link;
        if !has_link(run, link) {
            return None;
        }
        run.does(|_| {});
        let cmd: Command = report.clone().into();
        let id = {
            let bridge = self.bridge.as_mut()?;
            run.desk.asks(bridge, report)
        };
        let n = run.judge.asks(Asked::new(id, OTHER_AGENT, cmd, Does::nothing("pi bridge report"), None));
        run.judge.is_sent(n, run.now(), &[ErrorCode::NotNow, ErrorCode::NotFound, ErrorCode::DiskFull, ErrorCode::Cancelled]);
        run.does(|_| {});
        let mut new_calls = Vec::new();
        if let Some(bridge) = self.bridge.as_mut() {
            let mut heard_serial = None;
            for msg in run.desk.reads(bridge.link) {
                match msg {
                    CoreMessage::Call(call) => {
                        if let CallWhat::Prompt(p) = call.what {
                            new_calls.push((call.call, p.delivery.get()));
                        }
                    }
                    CoreMessage::Result(ResultMessage { serial, .. }) | CoreMessage::Finished(Finished { serial, .. }) => {
                        bridge.serial = serial;
                        heard_serial = Some(serial);
                    }
                    _ => {}
                }
            }
            if let Some(serial) = heard_serial {
                run.judge.has(bridge.run, serial);
                run.judge.book[n].is_heard = true;
            }
        }
        for (call, delivery) in new_calls {
            self.record_bridge_call(call, delivery);
        }
        Some(())
    }

    fn ready(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let link = self.bridge.as_ref()?.link;
        if !has_link(run, link) {
            return None;
        }
        if activity::link(run.desk.model(), pi_agent()) == Some(link) {
            return None;
        }
        self.send_report(
            run,
            AgentReport { facts: vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] })], conversation: None, began: None, delivery_digest: None, takes_news: None },
        )
    }

    fn park(&mut self, run: &mut Run, text: &str) -> Did {
        let agent = pi_agent();
        if !activity::is_there(run.desk.model(), agent) {
            return None;
        }
        let was_ready = activity::link(run.desk.model(), agent).is_some();
        let mut parked = None;
        run.does(|cx| {
            if let Ok((_, delivery)) = pi::park_prompt(cx, agent, Text::new(text).unwrap()) {
                parked = Some(delivery.get());
            }
        });
        let id = parked?;
        // A unit rolled back on `DiskFull` never commits `pi_deliveries` and never dispatches.
        let committed = run.rows("pi_deliveries").get(&json!(agent).to_string()).and_then(serde_json::Value::as_u64);
        if committed < Some(u64::from(id)) {
            return Some(());
        }
        if !was_ready {
            run.reached("pi prompt parked before ready");
        }
        assert!(self.issued.insert(id), "duplicate delivery id {id}");
        self.outstanding.insert(id);
        self.drain_bridge_calls(run);
        Some(())
    }

    fn parks_prompt(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        self.park(run, "sim prompt")
    }

    fn parks_slash(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        self.park(run, "/compact")
    }

    fn answers_call(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        self.drain_bridge_calls(run);
        let bridge = self.bridge.as_ref()?;
        if !has_link(run, bridge.link) || self.open_calls.is_empty() {
            return None;
        }
        let (call, _) = self.open_calls.remove(0);
        let roll = dice.below(4);
        let answer = match roll {
            0 => Final::from(Refusal::new(ErrorCode::NotNow, "busy")),
            1 => Final::from(Refusal::new(ErrorCode::AlreadyDone, "already typed")),
            _ => Final::ok::<AgentExtension>(&Done {}),
        };
        run.desk.answers(bridge, call, answer);
        self.drain_bridge_calls(run);
        Some(())
    }

    fn turn_event(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        let link = self.bridge.as_ref()?.link;
        if !has_link(run, link) || activity::link(run.desk.model(), pi_agent()) != Some(link) {
            return None;
        }
        let fact = if dice.below(2) == 0 { Fact::TurnBegan(TurnBeganFact { prompt: None }) } else { Fact::TurnEnded(TurnEndedFact { how: Some(TurnEnd::Finished), message: None, result: None }) };
        self.send_report(run, AgentReport { facts: vec![fact], conversation: None, began: None, delivery_digest: None, takes_news: None })
    }

    fn bg_task(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let link = self.bridge.as_ref()?.link;
        if !has_link(run, link) || activity::link(run.desk.model(), pi_agent()) != Some(link) {
            return None;
        }
        let fact = if !self.bg_task {
            self.bg_task = true;
            Fact::TaskBegan(TaskBeganFact {
                task: Line::new("sim_bg").unwrap(),
                kind: TaskKind::Command,
                title: Line::new("bg").unwrap(),
                command: None,
                agent_type: None,
                model: None,
                conversation: None,
                timeout_ms: None,
                schedule: None,
                recurring: None,
                elsewhere: None,
                pid: None,
            })
        } else {
            self.bg_task = false;
            Fact::TaskEnded(TaskEndedFact { task: Line::new("sim_bg").unwrap(), exit: None, failed: None, stopped: None, message: None, result: None, output: None, warnings: None, file: None })
        };
        self.send_report(run, AgentReport { facts: vec![fact], conversation: None, began: None, delivery_digest: None, takes_news: None })
    }

    fn switches_conv(&mut self, run: &mut Run, _: &mut Dice) -> Did {
        let link = self.bridge.as_ref()?.link;
        if !has_link(run, link) || activity::link(run.desk.model(), pi_agent()) != Some(link) {
            return None;
        }
        self.conv += 1;
        let cid = ConversationId::named(&format!("sim-conv-{}", self.conv)).unwrap();
        self.send_report(
            run,
            AgentReport {
                facts: vec![],
                conversation: Some(ConversationFact { conversation: cid, file: None, folder: None, resumed: None, permission_mode: None, position: None }),
                began: None,
                delivery_digest: None,
                takes_news: None,
            },
        )
    }

    fn toggles_extension(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
        self.ensure_integration_loaded(run);
        if !run.is_here(WINDOW) {
            return None;
        }
        let on = dice.below(2) == 0;
        let ext = Line::new("voice-input").unwrap();
        run.asks(WINDOW, AgentExtension { harness: HarnessId::new("pi").unwrap(), extension: ext, on }, vec![Does::shared("pi_extensions", &"voice-input", json!(on))]);
        run.reached("pi extension toggled");
        Some(())
    }
}
