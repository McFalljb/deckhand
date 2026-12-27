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
    judge::Asked,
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
    /// Every delivery ID ever issued in this run (for strict monotonicity when store doesn't roll back).
    issued: BTreeSet<u32>,
    /// Delivery IDs that have settled, and their terminal outcome.
    settled: BTreeMap<u32, PromptOutcome>,
    /// Whether the stand-in bridge currently considers a background task running.
    bg_task: bool,
    /// Conversation counter for `ConversationFact` switches.
    conv: u64,
    /// Whether `pi_agent()` has been created at least once.
    spawned: bool,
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

    fn always(&mut self, run: &mut Run) {
        self.drain_bridge_calls(run);
        let agent = pi_agent();
        if !activity::is_there(run.desk.model(), agent) {
            self.bridge = None;
            self.open_calls.clear();
            self.bg_task = false;
            return;
        }
        let st = pi::prompt_state(run.desk.model(), agent);
        if let Some((delivery, outcome)) = st.last_outcome {
            let id = delivery.get();
            match &outcome {
                PromptOutcome::Ran => run.reached("pi prompt ran"),
                PromptOutcome::Refused(_) => run.reached("pi prompt refused"),
                PromptOutcome::NeverBegan => run.reached("pi slash never began"),
            }
            if !run.judge.reached.contains_key("an older store was put back") {
                if let Some(prev) = self.settled.get(&id) {
                    assert_eq!(prev, &outcome, "delivery {id} settled differently twice");
                } else {
                    self.settled.insert(id, outcome);
                }
            }
        }
        // No already-settled delivery may re-enter an active slot (absent store rollback).
        if !run.judge.reached.contains_key("an older store was put back") {
            for active in [st.in_flight, st.awaiting_start, st.followup, st.parked].into_iter().flatten() {
                assert!(!self.settled.contains_key(&active.get()), "settled delivery {} became active again", active.get());
            }
        }
    }

    fn heals(&mut self, run: &mut Run) {
        self.drain_bridge_calls(run);
        if let Some(bridge) = self.bridge.take() {
            for (call, _) in self.open_calls.drain(..) {
                if has_link(run, bridge.link) {
                    run.desk.answers(&bridge, call, Final::from(Refusal::new(ErrorCode::NotNow, "healed")));
                }
            }
            self.bridge = Some(bridge);
        }
    }
}

fn has_link(run: &Run, link: deckhand_core::engine::LinkId) -> bool {
    run.desk.model().engine.links().any(|(id, _)| *id == link)
}

impl Pi {
    fn drain_bridge_calls(&mut self, run: &mut Run) {
        let Some(bridge) = &self.bridge else {
            return;
        };
        if !has_link(run, bridge.link) {
            self.bridge = None;
            self.open_calls.clear();
            return;
        }
        let link = bridge.link;
        for msg in run.desk.reads(link) {
            if let CoreMessage::Call(call) = msg
                && let CallWhat::Prompt(p) = call.what
            {
                self.open_calls.push((call.call, p.delivery.get()));
            }
        }
    }

    fn begins(&mut self, run: &mut Run, _: &mut Dice) -> Did {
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
        self.spawned = true;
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
        if let Some(bridge) = self.bridge.as_mut() {
            let mut heard_serial = None;
            for msg in run.desk.reads(bridge.link) {
                match msg {
                    CoreMessage::Call(call) => {
                        if let CallWhat::Prompt(p) = call.what {
                            self.open_calls.push((call.call, p.delivery.get()));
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
        self.send_report(run, AgentReport { facts: vec![Fact::Now(NowFact { turn: false, running: vec![], dialogs: vec![] })], conversation: None, began: None, takes_news: None })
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
        if !run.judge.reached.contains_key("an older store was put back") {
            assert!(self.issued.insert(id), "duplicate delivery id {id}");
        }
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
        let ok = dice.below(3) != 0;
        let answer = if ok { Final::ok::<AgentExtension>(&Done {}) } else { Final::from(Refusal::new(ErrorCode::NotNow, "busy")) };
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
        self.send_report(run, AgentReport { facts: vec![fact], conversation: None, began: None, takes_news: None })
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
        self.send_report(run, AgentReport { facts: vec![fact], conversation: None, began: None, takes_news: None })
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
                takes_news: None,
            },
        )
    }

    fn toggles_extension(&mut self, run: &mut Run, dice: &mut Dice) -> Did {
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
